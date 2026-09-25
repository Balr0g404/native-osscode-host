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

    /// Like [`Transport::recv`], but fails with
    /// [`std::io::ErrorKind::TimedOut`] if nothing arrives within
    /// `timeout`.
    fn recv_timeout(
        &mut self,
        timeout: std::time::Duration,
    ) -> std::io::Result<Option<RuntimeMessage>>;
}

/// [`Transport`] over any pair of byte streams, one JSON object per line.
///
/// Reading happens on a dedicated thread feeding a channel: `std` offers no
/// portable timed read on a child process's pipe, and this keeps the
/// workspace free of an async runtime or a polling crate. The thread ends
/// when the stream reaches EOF (the runtime exited or was killed) or the
/// transport is dropped.
pub struct JsonLinesTransport<W> {
    incoming: std::sync::mpsc::Receiver<std::io::Result<RuntimeMessage>>,
    writer: W,
}

impl<W: std::io::Write> JsonLinesTransport<W> {
    pub fn new<R: std::io::BufRead + Send + 'static>(mut reader: R, writer: W) -> Self {
        let (sender, incoming) = std::sync::mpsc::channel();
        std::thread::spawn(move || loop {
            let message = match jsonl::read_message(&mut reader) {
                Ok(Some(message)) => Ok(message),
                Ok(None) => return,
                // One bad line is reported but does not end the stream.
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => Err(error),
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };
            if sender.send(message).is_err() {
                return;
            }
        });
        Self { incoming, writer }
    }
}

impl<W: std::io::Write + Send> Transport for JsonLinesTransport<W> {
    fn send(&mut self, message: &HostMessage) -> std::io::Result<()> {
        jsonl::write_message(&mut self.writer, message)
    }

    fn recv(&mut self) -> std::io::Result<Option<RuntimeMessage>> {
        match self.incoming.recv() {
            Ok(message) => message.map(Some),
            Err(std::sync::mpsc::RecvError) => Ok(None),
        }
    }

    fn recv_timeout(
        &mut self,
        timeout: std::time::Duration,
    ) -> std::io::Result<Option<RuntimeMessage>> {
        use std::sync::mpsc::RecvTimeoutError;
        match self.incoming.recv_timeout(timeout) {
            Ok(message) => message.map(Some),
            Err(RecvTimeoutError::Disconnected) => Ok(None),
            Err(RecvTimeoutError::Timeout) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("no message from the runtime within {timeout:?}"),
            )),
        }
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

    /// A byte stream that never produces data nor EOF, like a runtime
    /// that is alive but silent.
    struct Silent;

    impl std::io::Read for Silent {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(std::time::Duration::from_secs(3600));
            Ok(0)
        }
    }

    #[test]
    fn recv_timeout_gives_up_on_a_silent_runtime() {
        let mut transport = JsonLinesTransport::new(BufReader::new(Silent), Vec::new());
        let started = std::time::Instant::now();
        let error = transport
            .recv_timeout(std::time::Duration::from_millis(50))
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn recv_timeout_returns_available_messages_then_eof() {
        let input = b"{\"type\":\"activated\",\"id\":1}\n";
        let mut transport = JsonLinesTransport::new(BufReader::new(&input[..]), Vec::new());
        let timeout = std::time::Duration::from_secs(5);
        assert_eq!(
            transport.recv_timeout(timeout).unwrap(),
            Some(RuntimeMessage::Activated { id: RequestId(1) })
        );
        assert_eq!(transport.recv_timeout(timeout).unwrap(), None);
    }

    #[test]
    fn an_unparseable_line_does_not_close_the_channel() {
        let input = b"not json\n{\"type\":\"activated\",\"id\":1}\n";
        let mut transport = JsonLinesTransport::new(BufReader::new(&input[..]), Vec::new());
        assert_eq!(
            transport.recv().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(
            transport.recv().unwrap(),
            Some(RuntimeMessage::Activated { id: RequestId(1) })
        );
    }

    #[test]
    fn skips_blank_lines() {
        let mut reader = BufReader::new(&b"\n\n{\"type\":\"activated\",\"id\":2}\n"[..]);
        let decoded: RuntimeMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(decoded, RuntimeMessage::Activated { id: RequestId(2) });
    }
}
