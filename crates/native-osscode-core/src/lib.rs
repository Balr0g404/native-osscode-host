//! Extension host core: drives one [`RuntimeSession`] and routes what the
//! extension does to an [`EditorHost`] (PLAN.md §4). This is the piece that
//! ties the M2 abstractions together:
//!
//! ```text
//! ExtensionRuntime ──launch──▶ RuntimeSession ──Transport──▶ runtime
//!                                    ▲
//!                              ExtensionHost ──▶ EditorHost (IDE)
//! ```

use native_osscode_api::{EditorHost, MessageSeverity};
use native_osscode_platform::Platform;
use native_osscode_protocol::{HostMessage, RequestId, RuntimeMessage};
use native_osscode_runtime::{
    ExtensionRuntime, LaunchError, RuntimeSession, DEFAULT_SHUTDOWN_GRACE,
};
use std::fmt;
use std::io;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

#[derive(Debug)]
pub enum HostError {
    Launch(LaunchError),
    Io(io::Error),
    /// The runtime closed its channel (exited or crashed) while the host was
    /// waiting for `waiting_for`.
    RuntimeExited {
        waiting_for: &'static str,
    },
    /// The runtime reported an error (activation failure, throwing command,
    /// unknown command, ...).
    Runtime(String),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::Launch(error) => error.fmt(f),
            HostError::Io(error) => write!(f, "runtime I/O error: {error}"),
            HostError::RuntimeExited { waiting_for } => {
                write!(f, "runtime exited while waiting for {waiting_for}")
            }
            HostError::Runtime(message) => write!(f, "runtime error: {message}"),
        }
    }
}

impl std::error::Error for HostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HostError::Launch(error) => Some(error),
            HostError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<LaunchError> for HostError {
    fn from(error: LaunchError) -> Self {
        HostError::Launch(error)
    }
}

impl From<io::Error> for HostError {
    fn from(error: io::Error) -> Self {
        HostError::Io(error)
    }
}

/// One extension running in one runtime, reflected into an editor `E`.
pub struct ExtensionHost<E> {
    session: RuntimeSession,
    editor: E,
    next_id: u64,
}

impl<E: EditorHost> ExtensionHost<E> {
    /// Launches `extension_dir` in `runtime`. The extension is not activated
    /// yet; call [`ExtensionHost::activate`].
    pub fn launch(
        runtime: &dyn ExtensionRuntime,
        platform: &dyn Platform,
        extension_dir: &Path,
        editor: E,
    ) -> Result<Self, HostError> {
        let session = runtime.launch(platform, extension_dir)?;
        Ok(Self::with_session(session, editor))
    }

    pub fn with_session(session: RuntimeSession, editor: E) -> Self {
        Self {
            session,
            editor,
            next_id: 1,
        }
    }

    pub fn editor(&self) -> &E {
        &self.editor
    }

    pub fn session(&self) -> &RuntimeSession {
        &self.session
    }

    /// Runs the extension's `activate()`, forwarding what it does (command
    /// registrations, ...) to the editor.
    pub fn activate(&mut self) -> Result<(), HostError> {
        let id = self.allocate_id();
        self.session.send(&HostMessage::Activate { id })?;
        self.wait_for_response(id, "activation")
    }

    /// Runs a registered command to completion, forwarding its side effects
    /// (notifications, ...) to the editor.
    pub fn execute_command(&mut self, command: &str) -> Result<(), HostError> {
        let id = self.allocate_id();
        self.session.send(&HostMessage::ExecuteCommand {
            id,
            command: command.to_string(),
        })?;
        self.wait_for_response(id, "command completion")
    }

    /// Stops the runtime (clean exit, or killed after the default grace
    /// period) and gives the editor back.
    pub fn shutdown(self) -> Result<(Option<ExitStatus>, E), HostError> {
        self.shutdown_with_grace(DEFAULT_SHUTDOWN_GRACE)
    }

    pub fn shutdown_with_grace(
        self,
        grace: Duration,
    ) -> Result<(Option<ExitStatus>, E), HostError> {
        let status = self.session.shutdown(grace)?;
        Ok((status, self.editor))
    }

    fn allocate_id(&mut self) -> RequestId {
        let id = RequestId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Forwards notifications to the editor until the response to `id`
    /// arrives. Responses to any other request (e.g. a late answer to a
    /// cancelled one) are dropped.
    fn wait_for_response(
        &mut self,
        id: RequestId,
        waiting_for: &'static str,
    ) -> Result<(), HostError> {
        loop {
            let message = self
                .session
                .recv()?
                .ok_or(HostError::RuntimeExited { waiting_for })?;
            match message {
                RuntimeMessage::RegisterCommand { command } => {
                    self.editor.commands().register_command(&command);
                }
                RuntimeMessage::ShowInformationMessage { message } => {
                    self.editor
                        .window()
                        .show_message(MessageSeverity::Information, &message);
                }
                RuntimeMessage::Error {
                    id: None, message, ..
                } => return Err(HostError::Runtime(message)),
                RuntimeMessage::Error {
                    id: Some(answered),
                    message,
                } if answered == id => return Err(HostError::Runtime(message)),
                response if response.response_to() == Some(id) => return Ok(()),
                _stale => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_osscode_api::{CommandHost, WindowHost};
    use native_osscode_protocol::{RequestId, Transport};
    use native_osscode_runtime::RuntimeKind;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// Replies to each host message with a canned list of runtime messages.
    struct ScriptedTransport {
        script: VecDeque<(HostMessage, Vec<RuntimeMessage>)>,
        pending: VecDeque<RuntimeMessage>,
        sent: Arc<Mutex<Vec<HostMessage>>>,
    }

    impl Transport for ScriptedTransport {
        fn send(&mut self, message: &HostMessage) -> io::Result<()> {
            self.sent.lock().unwrap().push(message.clone());
            if let Some((expected, replies)) = self.script.pop_front() {
                assert_eq!(&expected, message);
                self.pending.extend(replies);
            }
            Ok(())
        }

        fn recv(&mut self) -> io::Result<Option<RuntimeMessage>> {
            Ok(self.pending.pop_front())
        }
    }

    #[derive(Default)]
    struct Recorder {
        commands: RefCell<Vec<String>>,
        messages: RefCell<Vec<(MessageSeverity, String)>>,
    }

    impl CommandHost for Recorder {
        fn register_command(&self, command: &str) {
            self.commands.borrow_mut().push(command.to_string());
        }
    }

    impl WindowHost for Recorder {
        fn show_message(&self, severity: MessageSeverity, message: &str) {
            self.messages
                .borrow_mut()
                .push((severity, message.to_string()));
        }
    }

    impl EditorHost for Recorder {
        fn commands(&self) -> &dyn CommandHost {
            self
        }
        fn window(&self) -> &dyn WindowHost {
            self
        }
    }

    fn host(
        script: Vec<(HostMessage, Vec<RuntimeMessage>)>,
    ) -> (ExtensionHost<Recorder>, Arc<Mutex<Vec<HostMessage>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let transport = ScriptedTransport {
            script: script.into(),
            pending: VecDeque::new(),
            sent: sent.clone(),
        };
        let session = RuntimeSession::from_transport(RuntimeKind::Node, Box::new(transport));
        (
            ExtensionHost::with_session(session, Recorder::default()),
            sent,
        )
    }

    #[test]
    fn routes_runtime_messages_to_the_editor() {
        let (mut host, sent) = host(vec![
            (
                HostMessage::Activate { id: RequestId(1) },
                vec![
                    RuntimeMessage::RegisterCommand {
                        command: "a.run".into(),
                    },
                    RuntimeMessage::Activated { id: RequestId(1) },
                ],
            ),
            (
                HostMessage::ExecuteCommand {
                    id: RequestId(2),
                    command: "a.run".into(),
                },
                vec![
                    RuntimeMessage::ShowInformationMessage {
                        message: "hi".into(),
                    },
                    RuntimeMessage::CommandExecuted { id: RequestId(2) },
                ],
            ),
        ]);

        host.activate().unwrap();
        assert_eq!(*host.editor().commands.borrow(), vec!["a.run".to_string()]);

        host.execute_command("a.run").unwrap();
        assert_eq!(
            *host.editor().messages.borrow(),
            vec![(MessageSeverity::Information, "hi".to_string())]
        );

        let (status, _editor) = host.shutdown().unwrap();
        assert_eq!(status, None, "no local process behind a scripted transport");
        assert_eq!(sent.lock().unwrap().last(), Some(&HostMessage::Shutdown));
    }

    #[test]
    fn runtime_error_fails_the_pending_request() {
        let (mut host, _) = host(vec![(
            HostMessage::Activate { id: RequestId(1) },
            vec![RuntimeMessage::Error {
                id: Some(RequestId(1)),
                message: "boom".into(),
            }],
        )]);
        match host.activate() {
            Err(HostError::Runtime(message)) => assert_eq!(message, "boom"),
            other => panic!("expected runtime error, got {other:?}"),
        }
    }

    #[test]
    fn error_not_tied_to_a_request_fails_the_pending_one() {
        let (mut host, _) = host(vec![(
            HostMessage::Activate { id: RequestId(1) },
            vec![RuntimeMessage::Error {
                id: None,
                message: "invalid json".into(),
            }],
        )]);
        assert!(matches!(host.activate(), Err(HostError::Runtime(_))));
    }

    #[test]
    fn responses_to_other_requests_are_ignored() {
        // A late answer to an earlier (e.g. cancelled) request must neither
        // complete nor fail the one being waited on.
        let (mut host, _) = host(vec![(
            HostMessage::ExecuteCommand {
                id: RequestId(1),
                command: "a.run".into(),
            },
            vec![
                RuntimeMessage::CommandExecuted { id: RequestId(41) },
                RuntimeMessage::Error {
                    id: Some(RequestId(42)),
                    message: "stale".into(),
                },
                RuntimeMessage::CommandExecuted { id: RequestId(1) },
            ],
        )]);
        host.execute_command("a.run").unwrap();
    }

    #[test]
    fn each_request_gets_a_fresh_id() {
        let (mut host, sent) = host(vec![
            (
                HostMessage::Activate { id: RequestId(1) },
                vec![RuntimeMessage::Activated { id: RequestId(1) }],
            ),
            (
                HostMessage::ExecuteCommand {
                    id: RequestId(2),
                    command: "a".into(),
                },
                vec![RuntimeMessage::CommandExecuted { id: RequestId(2) }],
            ),
            (
                HostMessage::ExecuteCommand {
                    id: RequestId(3),
                    command: "a".into(),
                },
                vec![RuntimeMessage::CommandExecuted { id: RequestId(3) }],
            ),
        ]);
        host.activate().unwrap();
        host.execute_command("a").unwrap();
        host.execute_command("a").unwrap();
        assert_eq!(sent.lock().unwrap().len(), 3);
    }

    #[test]
    fn closed_channel_is_reported() {
        let (mut host, _) = host(vec![(HostMessage::Activate { id: RequestId(1) }, vec![])]);
        assert!(matches!(
            host.activate(),
            Err(HostError::RuntimeExited {
                waiting_for: "activation"
            })
        ));
    }
}
