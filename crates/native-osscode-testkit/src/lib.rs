//! `TestEditor`: a minimal fake `EditorHost` used to drive an extension
//! runtime end-to-end without a real IDE. This is the M0 proof-of-concept
//! counterpart described in PLAN.md §29 (M0 — POC Node / Linux).

use native_osscode_protocol::{jsonl, HostMessage, RuntimeMessage};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};

/// A spawned extension runtime process, talking the JSON Lines protocol
/// over its stdin/stdout.
pub struct TestEditor {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    /// Commands observed via `RuntimeMessage::RegisterCommand` so far.
    pub commands: Vec<String>,
}

impl TestEditor {
    /// Spawns the Node mini-host (`runtimes/node/host.js`) against a fixture
    /// extension directory under `fixtures/<name>` in the workspace root.
    pub fn spawn_fixture(name: &str) -> io::Result<Self> {
        let root = workspace_root();
        let host_script = root.join("runtimes/node/host.js");
        let extension_dir = root.join("fixtures").join(name);
        Self::spawn("node", &host_script, &extension_dir)
    }

    /// Spawns `runtime_bin host_script extension_dir`, wiring stdin/stdout
    /// for the JSON Lines protocol. Stderr is inherited so runtime crashes
    /// are visible in the host's own output.
    pub fn spawn(runtime_bin: &str, host_script: &Path, extension_dir: &Path) -> io::Result<Self> {
        let mut child = Command::new(runtime_bin)
            .arg(host_script)
            .arg(extension_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let stdin = child.stdin.take().expect("child stdin was piped");
        let stdout = BufReader::new(child.stdout.take().expect("child stdout was piped"));

        Ok(Self {
            child,
            stdin,
            stdout,
            commands: Vec::new(),
        })
    }

    /// Sends `Activate` and reads runtime messages until the extension
    /// finishes activating, collecting any commands it registered.
    pub fn activate(&mut self) -> io::Result<()> {
        jsonl::write_message(&mut self.stdin, &HostMessage::Activate)?;
        loop {
            match jsonl::read_message::<_, RuntimeMessage>(&mut self.stdout)? {
                Some(RuntimeMessage::RegisterCommand { command }) => {
                    self.commands.push(command);
                }
                Some(RuntimeMessage::Activated) => return Ok(()),
                Some(RuntimeMessage::Error { message }) => {
                    return Err(io::Error::other(format!(
                        "extension failed to activate: {message}"
                    )));
                }
                Some(other) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unexpected message during activation: {other:?}"),
                    ));
                }
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "runtime exited before activation completed",
                    ));
                }
            }
        }
    }

    /// Invokes a registered command and returns the next message the
    /// runtime emits in response (e.g. `ShowInformationMessage`).
    pub fn execute_command(&mut self, command: &str) -> io::Result<RuntimeMessage> {
        jsonl::write_message(
            &mut self.stdin,
            &HostMessage::ExecuteCommand {
                command: command.to_string(),
            },
        )?;
        jsonl::read_message::<_, RuntimeMessage>(&mut self.stdout)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "runtime exited before responding to execute_command",
            )
        })
    }

    /// Sends `Shutdown` and waits for the runtime process to exit.
    pub fn shutdown(mut self) -> io::Result<ExitStatus> {
        jsonl::write_message(&mut self.stdin, &HostMessage::Shutdown)?;
        self.child.wait()
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/native-osscode-testkit is two levels below the workspace root")
        .to_path_buf()
}
