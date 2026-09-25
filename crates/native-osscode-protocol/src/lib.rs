//! JSON Lines wire protocol between the editor host (Rust) and an extension
//! runtime (Node/Deno/Edge): one JSON object per line on stdin/stdout.
//!
//! Since M5 (PLAN.md §29) it is a real RPC: every host *request* carries a
//! [`RequestId`] that the runtime echoes in its *response* (or in an
//! [`RuntimeMessage::Error`]); everything else is a *notification* with no
//! id and no reply (`Shutdown`, `Cancel`, `RegisterCommand`,
//! `ShowInformationMessage`).

use serde::{Deserialize, Serialize};

/// Correlates a host request with the runtime's response. Allocated by the
/// host, unique per session; a plain number on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(pub u64);

/// Messages sent from the editor host to the extension runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    /// Request: require the extension's entry point and call its
    /// `activate()`. Answered by [`RuntimeMessage::Activated`].
    Activate { id: RequestId },
    /// Request: invoke a previously registered command. Answered by
    /// [`RuntimeMessage::CommandExecuted`].
    ExecuteCommand { id: RequestId, command: String },
    /// Notification: the host no longer waits for request `id`; the runtime
    /// must not send its response. Running JS cannot be preempted, so this
    /// is "stop caring", not "interrupt".
    Cancel { id: RequestId },
    /// Notification: ask the runtime to exit cleanly.
    Shutdown,
}

/// Messages sent from the extension runtime to the editor host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeMessage {
    /// Response to [`HostMessage::Activate`]: `activate()` returned (or
    /// resolved).
    Activated { id: RequestId },
    /// Response to [`HostMessage::ExecuteCommand`]: the callback returned
    /// (or its promise resolved).
    CommandExecuted { id: RequestId },
    /// Error response to request `id`, or — with no id — an error not tied
    /// to any request (e.g. an unparseable line).
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<RequestId>,
        message: String,
    },
    /// Notification: the extension called `vscode.commands.registerCommand`.
    RegisterCommand { command: String },
    /// Notification: the extension called
    /// `vscode.window.showInformationMessage`.
    ShowInformationMessage { message: String },
}

impl RuntimeMessage {
    /// The request this message answers, if it is a response.
    pub fn response_to(&self) -> Option<RequestId> {
        match self {
            RuntimeMessage::Activated { id } | RuntimeMessage::CommandExecuted { id } => Some(*id),
            RuntimeMessage::Error { id, .. } => *id,
            RuntimeMessage::RegisterCommand { .. }
            | RuntimeMessage::ShowInformationMessage { .. } => None,
        }
    }
}

/// Minimal newline-delimited JSON helpers shared by both ends of the
/// transport. A real `Transport` trait (Unix socket / Named Pipe) comes
/// later (see PLAN.md §21); this is the M0 stdin/stdout POC.
pub mod jsonl {
    use super::*;
    use std::io::{self, BufRead, Write};

    pub fn write_message<W: Write, T: Serialize>(mut writer: W, message: &T) -> io::Result<()> {
        let json = serde_json::to_string(message)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        writer.write_all(json.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()
    }

    /// Reads the next non-empty line and deserializes it. Returns `Ok(None)`
    /// on a clean EOF (the peer closed the stream).
    pub fn read_message<R: BufRead, T: for<'de> Deserialize<'de>>(
        reader: &mut R,
    ) -> io::Result<Option<T>> {
        loop {
            let mut line = String::new();
            let bytes_read = reader.read_line(&mut line)?;
            if bytes_read == 0 {
                return Ok(None);
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let message = serde_json::from_str(trimmed)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            return Ok(Some(message));
        }
    }
}

/// Host side of a bidirectional channel to an extension runtime (PLAN.md
/// §21). The M0 stdin/stdout JSON Lines stream is one implementation;
/// Unix sockets, Named Pipes or a remote connection can be added later
/// without touching the code that drives the runtime.
pub trait Transport: Send {
    fn send(&mut self, message: &HostMessage) -> std::io::Result<()>;

    /// Blocks until the next message arrives. `Ok(None)` means the runtime
    /// closed the channel.
    fn recv(&mut self) -> std::io::Result<Option<RuntimeMessage>>;
}

/// [`Transport`] over any pair of byte streams, one JSON object per line.
pub struct JsonLinesTransport<R, W> {
    reader: R,
    writer: W,
}

impl<R: std::io::BufRead, W: std::io::Write> JsonLinesTransport<R, W> {
    pub fn new(reader: R, writer: W) -> Self {
        Self { reader, writer }
    }
}

impl<R, W> Transport for JsonLinesTransport<R, W>
where
    R: std::io::BufRead + Send,
    W: std::io::Write + Send,
{
    fn send(&mut self, message: &HostMessage) -> std::io::Result<()> {
        jsonl::write_message(&mut self.writer, message)
    }

    fn recv(&mut self) -> std::io::Result<Option<RuntimeMessage>> {
        jsonl::read_message(&mut self.reader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    #[test]
    fn round_trips_host_messages() {
        let mut buffer = Vec::new();
        jsonl::write_message(
            &mut buffer,
            &HostMessage::ExecuteCommand {
                id: RequestId(7),
                command: "helloWorld.sayHello".to_string(),
            },
        )
        .unwrap();

        let mut reader = BufReader::new(buffer.as_slice());
        let decoded: HostMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(
            decoded,
            HostMessage::ExecuteCommand {
                id: RequestId(7),
                command: "helloWorld.sayHello".to_string()
            }
        );
    }

    #[test]
    fn request_ids_are_plain_numbers_on_the_wire() {
        let json = serde_json::to_string(&HostMessage::Activate { id: RequestId(3) }).unwrap();
        assert_eq!(json, r#"{"type":"activate","id":3}"#);
    }

    #[test]
    fn errors_may_or_may_not_carry_a_request_id() {
        let with_id: RuntimeMessage =
            serde_json::from_str(r#"{"type":"error","id":4,"message":"boom"}"#).unwrap();
        assert_eq!(
            with_id,
            RuntimeMessage::Error {
                id: Some(RequestId(4)),
                message: "boom".to_string()
            }
        );
        let without_id: RuntimeMessage =
            serde_json::from_str(r#"{"type":"error","message":"bad json"}"#).unwrap();
        assert_eq!(
            without_id,
            RuntimeMessage::Error {
                id: None,
                message: "bad json".to_string()
            }
        );
    }

    #[test]
    fn read_message_returns_none_on_eof() {
        let mut reader = BufReader::new(&b""[..]);
        let decoded: Option<HostMessage> = jsonl::read_message(&mut reader).unwrap();
        assert_eq!(decoded, None);
    }

    #[test]
    fn json_lines_transport_reads_and_writes() {
        let input = b"{\"type\":\"command_executed\",\"id\":1}\n";
        let mut transport = JsonLinesTransport::new(BufReader::new(&input[..]), Vec::new());
        transport
            .send(&HostMessage::Activate { id: RequestId(1) })
            .unwrap();
        assert_eq!(
            transport.recv().unwrap(),
            Some(RuntimeMessage::CommandExecuted { id: RequestId(1) })
        );
        assert_eq!(transport.recv().unwrap(), None);
        assert_eq!(transport.writer, b"{\"type\":\"activate\",\"id\":1}\n");
    }

    #[test]
    fn skips_blank_lines() {
        let mut reader = BufReader::new(&b"\n\n{\"type\":\"activated\",\"id\":2}\n"[..]);
        let decoded: RuntimeMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(decoded, RuntimeMessage::Activated { id: RequestId(2) });
    }
}
