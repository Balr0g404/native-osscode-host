//! JSON Lines wire protocol between the editor host (Rust) and an extension
//! runtime (Node/Deno/Edge). This is the M0 proof-of-concept protocol: one
//! JSON object per line on stdin/stdout, covering only what the Hello World
//! scenario needs (`commands.registerCommand`, `window.showInformationMessage`).

use serde::{Deserialize, Serialize};

/// Messages sent from the editor host to the extension runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    /// Require the extension's entry point and call its `activate()`.
    Activate,
    /// Invoke a previously registered command by id.
    ExecuteCommand { command: String },
    /// Ask the runtime to exit cleanly.
    Shutdown,
}

/// Messages sent from the extension runtime to the editor host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeMessage {
    /// `activate()` returned (or resolved) successfully.
    Activated,
    /// The extension called `vscode.commands.registerCommand`.
    RegisterCommand { command: String },
    /// The extension called `vscode.window.showInformationMessage`.
    ShowInformationMessage { message: String },
    /// An error occurred while handling a message.
    Error { message: String },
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
                command: "helloWorld.sayHello".to_string(),
            },
        )
        .unwrap();

        let mut reader = BufReader::new(buffer.as_slice());
        let decoded: HostMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(
            decoded,
            HostMessage::ExecuteCommand {
                command: "helloWorld.sayHello".to_string()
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
    fn skips_blank_lines() {
        let mut reader = BufReader::new(&b"\n\n{\"type\":\"activated\"}\n"[..]);
        let decoded: RuntimeMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(decoded, RuntimeMessage::Activated);
    }
}
