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
use std::time::{Duration, Instant};

/// How long [`ExtensionHost`] waits for the response to a request before
/// giving up on it (see [`ExtensionHost::set_request_timeout`]).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum HostError {
    Launch(LaunchError),
    Io(io::Error),
    /// The runtime closed its channel (exited or crashed) while the host was
    /// waiting for `waiting_for`.
    RuntimeExited {
        waiting_for: &'static str,
    },
    /// No response to the request arrived within `after`. The request was
    /// cancelled; the runtime stays usable.
    Timeout {
        waiting_for: &'static str,
        after: Duration,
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
            HostError::Timeout { waiting_for, after } => {
                write!(f, "no {waiting_for} after {after:?}; request cancelled")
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
    request_timeout: Duration,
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
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }

    /// Maximum wait for the response to each subsequent request. On expiry
    /// the request is cancelled and fails with [`HostError::Timeout`].
    pub fn set_request_timeout(&mut self, timeout: Duration) {
        self.request_timeout = timeout;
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
    /// cancelled one) are dropped. Notifications do not extend the
    /// deadline: a chatty but stuck request still times out.
    fn wait_for_response(
        &mut self,
        id: RequestId,
        waiting_for: &'static str,
    ) -> Result<(), HostError> {
        let deadline = Instant::now() + self.request_timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let message = match self.session.recv_timeout(remaining) {
                Ok(Some(message)) => message,
                Ok(None) => return Err(HostError::RuntimeExited { waiting_for }),
                Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                    // Best effort: if the runtime is gone, the timeout is
                    // still the error worth reporting.
                    let _ = self.session.send(&HostMessage::Cancel { id });
                    return Err(HostError::Timeout {
                        waiting_for,
                        after: self.request_timeout,
                    });
                }
                Err(error) => return Err(error.into()),
            };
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
    /// Once the replies run out it either reports a closed channel or, when
    /// `silent`, behaves like a live runtime that never answers.
    struct ScriptedTransport {
        script: VecDeque<(HostMessage, Vec<RuntimeMessage>)>,
        pending: VecDeque<RuntimeMessage>,
        sent: Arc<Mutex<Vec<HostMessage>>>,
        silent: bool,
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
            assert!(!self.silent, "would block forever");
            Ok(self.pending.pop_front())
        }

        fn recv_timeout(&mut self, _timeout: Duration) -> io::Result<Option<RuntimeMessage>> {
            match self.pending.pop_front() {
                Some(message) => Ok(Some(message)),
                None if self.silent => Err(io::Error::new(io::ErrorKind::TimedOut, "silent")),
                None => Ok(None),
            }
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

    type Sent = Arc<Mutex<Vec<HostMessage>>>;

    fn host(script: Vec<(HostMessage, Vec<RuntimeMessage>)>) -> (ExtensionHost<Recorder>, Sent) {
        scripted_host(script, false)
    }

    fn silent_host(
        script: Vec<(HostMessage, Vec<RuntimeMessage>)>,
    ) -> (ExtensionHost<Recorder>, Sent) {
        scripted_host(script, true)
    }

    fn scripted_host(
        script: Vec<(HostMessage, Vec<RuntimeMessage>)>,
        silent: bool,
    ) -> (ExtensionHost<Recorder>, Sent) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let transport = ScriptedTransport {
            script: script.into(),
            pending: VecDeque::new(),
            sent: sent.clone(),
            silent,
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
    fn unanswered_request_times_out_and_is_cancelled() {
        let (mut host, sent) = silent_host(vec![(
            HostMessage::ExecuteCommand {
                id: RequestId(1),
                command: "slow".into(),
            },
            vec![],
        )]);
        host.set_request_timeout(Duration::from_millis(10));
        match host.execute_command("slow") {
            Err(HostError::Timeout {
                waiting_for: "command completion",
                after,
            }) => assert_eq!(after, Duration::from_millis(10)),
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert_eq!(
            sent.lock().unwrap().last(),
            Some(&HostMessage::Cancel { id: RequestId(1) }),
            "the runtime must be told to drop the abandoned request"
        );
    }

    #[test]
    fn notifications_still_arrive_before_a_timeout() {
        let (mut host, _) = silent_host(vec![(
            HostMessage::ExecuteCommand {
                id: RequestId(1),
                command: "slow".into(),
            },
            vec![RuntimeMessage::ShowInformationMessage {
                message: "working".into(),
            }],
        )]);
        host.set_request_timeout(Duration::from_millis(10));
        assert!(matches!(
            host.execute_command("slow"),
            Err(HostError::Timeout { .. })
        ));
        assert_eq!(
            *host.editor().messages.borrow(),
            vec![(MessageSeverity::Information, "working".to_string())]
        );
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
