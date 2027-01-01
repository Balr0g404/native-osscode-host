//! Extension host core: drives one [`RuntimeSession`] and turns what the
//! extension does into editor [`Notification`]s (docs/PLAN.md §4). This is the
//! piece that ties the M2 abstractions together:
//!
//! ```text
//! ExtensionRuntime ──launch──▶ RuntimeSession ──Transport──▶ runtime
//!                                    ▲
//!                  ExtensionHost (requests) + Notifications ──▶ EditorHost
//! ```
//!
//! The API is asynchronous and executor-agnostic: requests return plain
//! [`Future`]s (no tokio, no async runtime required), so the host fits
//! whatever executor the editor already runs — GPUI's for Zed (docs/PLAN.md §8,
//! M15). Several requests can be in flight at once; dropping a request's
//! future cancels it. The runtime is never on the editor's critical path
//! (docs/PLAN.md §3): a per-session driver thread reads the runtime, and the
//! editor pulls [`Notifications`] on its own thread.

pub mod declarative;
mod decoration;
mod features;
mod language;
mod status;
mod testing;
mod tree;
mod ui;
mod webview;
pub mod workspace;
mod workspace_contains;

pub use declarative::{ContributionError, DeclarativeExtension};

use language::Asking;

use futures::channel::{mpsc, oneshot};
use futures::executor::block_on;
use futures::future::{self, Either};
use futures::{SinkExt, Stream};
use futures_timer::Delay;
use native_osscode_api::decoration::{Decoration, DecorationStyle};
use native_osscode_api::status::{Progress, StatusItem};
use native_osscode_api::testing::{Test, TestController, TestEvent};
use native_osscode_api::tree::{TreeEvent, TreeItem, TreeReveal, TreeView};
use native_osscode_api::webview::Webview;
use native_osscode_api::workspace::language::{
    CodeAction, CompletionItem, CompletionList, Diagnostic, FormattingOptions, Hover, Location,
    ProviderKind,
};
use native_osscode_api::workspace::store::WorkspaceFolder;
use native_osscode_api::workspace::{
    DocumentEvent, Position, Range, Selection, TextDocument, TextEdit, Uri, WorkspaceEdit,
};
use native_osscode_api::{
    Answer, Ask, EditorHost, FileChange, FileOperationKind, MessageSeverity, SaveReason,
    SelectionChangeKind, TabGroup,
};
use native_osscode_languages::{LanguageConfiguration, LanguageContribution};
use native_osscode_manifest::{ActivationEvent, Manifest};
use native_osscode_platform::Platform;
use native_osscode_protocol::{
    HostMessage, RequestId, RuntimeMessage, Transport, WebviewText, WireAnswer, WireWordPattern,
};
use native_osscode_runtime::{
    ExtensionRuntime, LaunchError, RuntimeKind, RuntimeSession, DEFAULT_SHUTDOWN_GRACE,
};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::thread;
use std::time::{Duration, Instant};

/// How long a request may wait for its response before it is cancelled
/// (see [`ExtensionHost::set_request_timeout`]).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`ExtensionHost::start_debug_session`] waits: the extension may
/// build the program, or ask the person which process to debug.
pub const DEBUG_START_TIMEOUT: Duration = Duration::from_secs(600);

/// A debug session to start: see [`ExtensionHost::start_debug_session`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugStart {
    /// The type of the debugger; the configuration may not have it.
    pub kind: String,
    /// A configuration of `launch.json`. An empty one, as when there is no
    /// such file, is the extension's to fill in.
    pub configuration: serde_json::Value,
    /// The workspace folder it is of.
    pub folder: Option<String>,
    /// The id of the session this one belongs to.
    pub parent: Option<String>,
}

/// A debug session that waits for a client of the Debug Adapter Protocol at
/// `127.0.0.1:port`, of the machine the runtime is on. It takes one
/// connection, within 30 seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSession {
    /// `DebugSession.id`, which [`DebugStart::parent`] may name.
    pub id: String,
    pub port: u16,
    /// What the extension made of the configuration. The adapter is given
    /// this one, whatever the client launches with.
    pub configuration: serde_json::Value,
}

#[derive(Debug)]
pub enum HostError {
    Launch(LaunchError),
    Io(io::Error),
    /// The runtime closed its channel (exited or crashed) before answering
    /// the request for `waiting_for`, or before it was even sent.
    RuntimeExited {
        waiting_for: &'static str,
    },
    /// No response to the request arrived within `after`. The request was
    /// cancelled; the runtime stays usable.
    Timeout {
        waiting_for: &'static str,
        after: Duration,
    },
    /// The runtime reported an error for this request (activation failure,
    /// throwing command, unknown command, ...).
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

/// Something the extension did that the editor should reflect.
#[derive(Debug, Clone, PartialEq)]
pub enum Notification {
    /// `vscode.commands.registerCommand`.
    RegisterCommand {
        command: String,
    },
    /// The `setContext` command: a key of `when` clauses, or its end.
    SetContext {
        key: String,
        value: Option<serde_json::Value>,
    },
    /// `vscode.window.show*Message`.
    ShowMessage {
        severity: MessageSeverity,
        message: String,
    },
    /// A runtime error the host cannot tie to a request: the runtime could
    /// not parse a line (so it cannot know its id), the host could not
    /// parse one of the runtime's, or the connection broke. Errors the
    /// runtime *can* attribute fail their request instead.
    RuntimeError(String),
    /// `vscode.workspace.applyEdit`. The runtime waits for the outcome:
    /// [`Notification::apply`] returns the [`HostReply`] to send back
    /// ([`Notifications::dispatch_ready`] does it).
    ApplyEdit {
        edit_id: u64,
        edit: WorkspaceEdit,
    },
    /// The extension asks the person or the desktop something (a quick
    /// pick, a dialog, to show a document, to open a link). The runtime
    /// waits for the answer: [`Notification::apply`] returns it when the
    /// editor has it, otherwise the editor calls [`ExtensionHost::answer`]
    /// later.
    Ask {
        ask_id: u64,
        ask: Ask,
    },
    /// `OutputChannel` text.
    AppendOutput {
        channel: String,
        text: String,
    },
    /// `DiagnosticCollection.set` (M11).
    SetDiagnostics {
        collection: String,
        uri: Uri,
        diagnostics: Vec<Diagnostic>,
    },
    /// `DiagnosticCollection.delete` / `clear` / `dispose` (M11).
    ClearDiagnostics {
        collection: String,
        uri: Option<Uri>,
    },
    /// `window.createTextEditorDecorationType`.
    CreateDecorationType {
        key: String,
        style: Box<DecorationStyle>,
    },
    /// `TextEditorDecorationType.dispose`.
    RemoveDecorationType {
        key: String,
    },
    /// `TextEditor.setDecorations`.
    SetDecorations {
        key: String,
        uri: Uri,
        decorations: Vec<Decoration>,
    },
    /// `languages.setLanguageConfiguration`, or its end.
    SetLanguageConfiguration {
        key: String,
        language: String,
        configuration: Option<Box<LanguageConfiguration>>,
    },
    /// A webview's properties, or its end.
    SetWebview {
        key: String,
        webview: Option<Webview>,
    },
    /// A webview's document.
    SetWebviewHtml {
        key: String,
        html: String,
    },
    /// A message to a webview's document: JSON.
    PostToWebview {
        key: String,
        message: String,
    },
    RevealWebview {
        key: String,
        preserve_focus: bool,
    },
    /// A test controller (`tests.createTestController`), or its end.
    SetTestController {
        controller: String,
        state: Option<TestController>,
    },
    /// Tests that are new or changed, and the keys of those that are gone.
    ChangeTests {
        controller: String,
        tests: Vec<Test>,
        removed: Vec<String>,
    },
    TestRun {
        controller: String,
        run: String,
        event: TestEvent,
    },
    /// `TestController.invalidateTestResults`.
    OutdateTests {
        controller: String,
        tests: Option<Vec<String>>,
    },
    /// A status bar item (`window.createStatusBarItem`), or its end.
    SetStatusItem {
        key: String,
        item: Option<StatusItem>,
    },
    /// `window.withProgress`.
    Progress {
        key: String,
        progress: Progress,
    },
    /// A tree view the extension has, or its new properties.
    UpdateTreeView {
        view: String,
        state: TreeView,
    },
    /// `TreeView.dispose`.
    RemoveTreeView {
        view: String,
    },
    /// `TreeDataProvider.onDidChangeTreeData`.
    TreeChanged {
        view: String,
        items: Option<Vec<TreeItem>>,
    },
    /// `TreeView.reveal`.
    RevealTreeItem {
        view: String,
        reveal: TreeReveal,
    },
    /// What a provider answers changed (`onDidChangeCodeLenses`, ...):
    /// the editor should ask again. `uri` names a virtual document whose
    /// text changed.
    ProviderChanged {
        kind: ProviderKind,
        uri: Option<Uri>,
    },
}

/// The outcome of a [`Notification::ApplyEdit`], to hand to
/// [`ExtensionHost::reply_to_edit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditReply {
    pub edit_id: u64,
    pub applied: bool,
    /// Document changes the edit made, sent to the runtime first.
    pub events: Vec<DocumentEvent>,
}

/// The answer to a [`Notification::Ask`], to hand to
/// [`ExtensionHost::answer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskReply {
    pub ask_id: u64,
    pub answer: Answer,
}

/// What the runtime is waiting for after a notification was applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostReply {
    /// The outcome of an `applyEdit`.
    Edit(EditReply),
    /// The answer to a question.
    Answer(AskReply),
}

impl Notification {
    /// Forwards to the matching [`EditorHost`] method. A
    /// [`Notification::RuntimeError`] is shown as an error message. Returns
    /// the reply the runtime is waiting for, if any ([`Notifications::dispatch_ready`]
    /// sends it). A question the editor answers later has none yet.
    pub fn apply(&self, editor: &dyn EditorHost) -> Option<HostReply> {
        match self {
            Notification::RegisterCommand { command } => {
                editor.commands().register_command(command);
            }
            Notification::SetContext { key, value } => {
                editor.commands().set_context(key, value.as_ref());
            }
            Notification::ShowMessage { severity, message } => {
                editor.window().show_message(*severity, message);
            }
            Notification::RuntimeError(message) => {
                editor
                    .window()
                    .show_message(MessageSeverity::Error, message);
            }
            Notification::ApplyEdit { edit_id, edit } => {
                let outcome = editor.workspace().apply_edit(edit);
                return Some(HostReply::Edit(EditReply {
                    edit_id: *edit_id,
                    applied: outcome.applied,
                    events: outcome.events,
                }));
            }
            Notification::Ask { ask_id, ask } => {
                // An editor that has no buttons to offer still shows the
                // message: it would be lost otherwise.
                if let Ask::Message {
                    severity, message, ..
                } = ask
                {
                    if !editor.prompts().shows_messages() {
                        editor.window().show_message(*severity, message);
                        return Some(HostReply::Answer(AskReply {
                            ask_id: *ask_id,
                            answer: ask.dismissed(),
                        }));
                    }
                }
                return editor.prompts().ask(*ask_id, ask).map(|answer| {
                    HostReply::Answer(AskReply {
                        ask_id: *ask_id,
                        answer,
                    })
                });
            }
            Notification::AppendOutput { channel, text } => {
                editor.window().append_output(channel, text);
            }
            Notification::SetDiagnostics {
                collection,
                uri,
                diagnostics,
            } => editor
                .languages()
                .set_diagnostics(collection, uri, diagnostics),
            Notification::ClearDiagnostics { collection, uri } => {
                editor
                    .languages()
                    .clear_diagnostics(collection, uri.as_ref());
            }
            Notification::CreateDecorationType { key, style } => {
                editor.decorations().create_decoration_type(key, style);
            }
            Notification::RemoveDecorationType { key } => {
                editor.decorations().remove_decoration_type(key);
            }
            Notification::SetDecorations {
                key,
                uri,
                decorations,
            } => editor.decorations().set_decorations(key, uri, decorations),
            Notification::SetLanguageConfiguration {
                key,
                language,
                configuration,
            } => editor.languages().set_language_configuration(
                key,
                language,
                configuration.as_deref(),
            ),
            Notification::SetWebview { key, webview } => {
                editor.webviews().set_webview(key, webview.as_ref());
            }
            Notification::SetWebviewHtml { key, html } => {
                editor.webviews().set_webview_html(key, html);
            }
            Notification::PostToWebview { key, message } => {
                editor.webviews().post_to_webview(key, message);
            }
            Notification::RevealWebview {
                key,
                preserve_focus,
            } => editor.webviews().reveal_webview(key, *preserve_focus),
            Notification::SetTestController { controller, state } => {
                editor
                    .testing()
                    .set_test_controller(controller, state.as_ref());
            }
            Notification::ChangeTests {
                controller,
                tests,
                removed,
            } => editor.testing().change_tests(controller, tests, removed),
            Notification::TestRun {
                controller,
                run,
                event,
            } => editor.testing().test_run(controller, run, event),
            Notification::OutdateTests { controller, tests } => {
                editor.testing().outdate_tests(controller, tests.as_deref());
            }
            Notification::SetStatusItem { key, item } => {
                editor.status().set_status_item(key, item.as_ref());
            }
            Notification::Progress { key, progress } => {
                editor.status().progress(key, progress);
            }
            Notification::UpdateTreeView { view, state } => {
                editor.trees().update_tree_view(view, state);
            }
            Notification::RemoveTreeView { view } => editor.trees().remove_tree_view(view),
            Notification::TreeChanged { view, items } => {
                editor.trees().tree_changed(view, items.as_deref());
            }
            Notification::RevealTreeItem { view, reveal } => {
                editor.trees().reveal_tree_item(view, reveal);
            }
            Notification::ProviderChanged { kind, uri } => {
                editor.languages().provider_changed(*kind, uri.as_ref());
            }
        }
        None
    }
}

/// What a word is in the languages the extension declares (VS Code gives its
/// extension host those of every language: `$setWordDefinitions`).
fn word_patterns(manifest: &Manifest, extension_dir: &Path) -> Vec<WireWordPattern> {
    let declared = manifest.contributes.get("languages");
    declared
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| LanguageContribution::load(extension_dir, entry).ok())
        .filter_map(|language| {
            let word = language.configuration?.word_pattern?;
            Some(WireWordPattern {
                language: language.id,
                pattern: word.pattern,
                flags: word.flags,
            })
        })
        .collect()
}

/// Notifications the driver may queue before it stops reading the runtime
/// until the editor catches up (see [`Notifications`]).
pub const NOTIFICATION_QUEUE_CAPACITY: usize = 256;

/// Most notifications one [`Notifications::dispatch_ready`] call applies.
pub const DISPATCH_BATCH: usize = 64;

/// Stream of [`Notification`]s from one runtime, in the order it sent them.
/// Ends when the runtime exits or the host is shut down or dropped. Every
/// notification the runtime sent before answering a request is available
/// here by the time that request's future resolves.
///
/// Bounded ([`NOTIFICATION_QUEUE_CAPACITY`]): once it is full the host
/// stops reading the runtime — whose writes then block — until the editor
/// drains it. So an editor that keeps this stream must keep draining it:
/// meanwhile responses are not read either, and requests eventually time
/// out.
pub struct Notifications {
    receiver: mpsc::Receiver<Notification>,
    shared: Arc<Shared>,
}

impl Notifications {
    /// Applies notifications already received to `editor`, without waiting
    /// for more, and at most [`DISPATCH_BATCH`] of them so that a flooding
    /// extension cannot hold the editor's thread. Returns `true` when the
    /// batch was full: more may be ready, and the editor should call again
    /// on its next turn (not in a loop that starves everything else).
    /// Meant to be called on the editor's own thread.
    pub fn dispatch_ready(&mut self, editor: &dyn EditorHost) -> bool {
        for _ in 0..DISPATCH_BATCH {
            // Fails when nothing more is ready for now, or the stream ended.
            let Ok(notification) = self.receiver.try_recv() else {
                return false;
            };
            match notification.apply(editor) {
                Some(HostReply::Edit(reply)) => self.shared.reply_to_edit(reply),
                Some(HostReply::Answer(reply)) => self.shared.answer(reply.ask_id, reply.answer),
                None => {}
            }
        }
        true
    }
}

impl Stream for Notifications {
    type Item = Notification;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Notification>> {
        Pin::new(&mut self.receiver).poll_next(cx)
    }
}

/// Collects the answers of several providers: one failing does not hide the
/// others, so an error surfaces only when no provider answered.
struct ProviderAnswers {
    first_error: Option<HostError>,
    answered: bool,
}

impl ProviderAnswers {
    fn new() -> Self {
        Self {
            first_error: None,
            answered: false,
        }
    }

    fn record(
        &mut self,
        reply: Result<RuntimeMessage, HostError>,
        on_answer: impl FnOnce(RuntimeMessage),
    ) {
        match reply {
            Ok(reply) => {
                self.answered = true;
                on_answer(reply);
            }
            Err(error) => {
                self.first_error.get_or_insert(error);
            }
        }
    }

    fn finish<T>(self, value: T) -> Result<T, HostError> {
        match self.first_error {
            Some(error) if !self.answered => Err(error),
            _ => Ok(value),
        }
    }
}

/// Outcome the driver hands to a waiting request: `Err` carries the
/// runtime's error message.
type Reply = Result<RuntimeMessage, String>;

#[derive(Default)]
struct Requests {
    pending: HashMap<RequestId, oneshot::Sender<Reply>>,
    /// The runtime closed its channel: no response will ever arrive.
    closed: bool,
}

/// State shared between the request futures and the driver thread.
struct Shared {
    transport: Arc<dyn Transport>,
    requests: Mutex<Requests>,
    next_id: AtomicU64,
    request_timeout: Mutex<Duration>,
    providers: language::Providers,
    /// Questions the editor has not answered yet, by id: kept to read the
    /// answer against its question.
    asks: Mutex<HashMap<u64, Ask>>,
}

/// Most questions an extension may leave unanswered. Past it a question is
/// dismissed at once, so an extension cannot make the host keep an
/// unbounded number of them.
const MAX_PENDING_ASKS: usize = 64;

impl Shared {
    /// Sends the answer to question `ask_id`. Unknown ids (answered twice,
    /// or dismissed by the limit) are ignored.
    fn answer(&self, ask_id: u64, answer: Answer) {
        let question = self
            .asks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&ask_id);
        if let Some(question) = question {
            let _ = self.transport.send(&HostMessage::AskAnswer {
                ask_id,
                answer: ui::wire_answer(&question, &answer),
            });
        }
    }

    fn requests(&self) -> MutexGuard<'_, Requests> {
        // Critical sections below never panic; recover the data regardless.
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn complete(&self, id: RequestId, reply: Reply) {
        // Released before `send`, which wakes the waiting task: a waker that
        // polls inline must not find the lock taken.
        let waiter = self.requests().pending.remove(&id);
        // No entry: a late answer to a cancelled request.
        if let Some(waiter) = waiter {
            let _ = waiter.send(reply);
        }
    }

    /// Stops waiting for `id` and tells the runtime so. Returns whether the
    /// request was still pending (false: its response already arrived).
    fn cancel(&self, id: RequestId) -> bool {
        let was_pending = self.requests().pending.remove(&id).is_some();
        if was_pending {
            // Best effort: a runtime that is gone has nothing to cancel.
            let _ = self.transport.send(&HostMessage::Cancel { id });
        }
        was_pending
    }

    /// Best effort: a runtime that is gone has no edit to wait for.
    fn reply_to_edit(&self, reply: EditReply) {
        for event in &reply.events {
            let _ = self
                .transport
                .send(&workspace::document_event_message(event));
        }
        let _ = self.transport.send(&HostMessage::EditResult {
            edit_id: reply.edit_id,
            applied: reply.applied,
        });
    }

    fn close(&self) {
        let mut requests = self.requests();
        requests.closed = true;
        // Dropping the senders fails every waiter with `RuntimeExited`.
        requests.pending.clear();
    }
}

/// Cancels its request when dropped, unless disarmed because the request
/// completed. This is what makes dropping a request future cancel it.
struct CancelOnDrop<'a> {
    shared: &'a Shared,
    id: Option<RequestId>,
}

impl CancelOnDrop<'_> {
    fn disarm(&mut self) {
        self.id = None;
    }

    fn cancel(&mut self) -> bool {
        self.id.take().is_some_and(|id| self.shared.cancel(id))
    }
}

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Reads everything the runtime sends until its channel closes: responses
/// complete their request, everything else becomes a notification.
fn drive(shared: Arc<Shared>, mut notifications: mpsc::Sender<Notification>) {
    let mut notify = |notification| {
        // Waits while the queue is full: the runtime is not read meanwhile,
        // which holds it back instead of buffering without limit. An error
        // means the editor dropped its `Notifications`; requests still work.
        let _ = block_on(notifications.send(notification));
    };
    let mut webview_texts = webview::Texts::default();
    let mut early_messages = testing::Early::default();
    loop {
        let message = match shared.transport.recv() {
            Ok(Some(message)) => message,
            Ok(None) => break,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                notify(Notification::RuntimeError(format!(
                    "unreadable message from the runtime: {error}"
                )));
                continue;
            }
            Err(error) => {
                notify(Notification::RuntimeError(format!(
                    "lost the connection to the runtime: {error}"
                )));
                break;
            }
        };
        match message {
            RuntimeMessage::RegisterCommand { command } => {
                notify(Notification::RegisterCommand { command });
            }
            RuntimeMessage::SetContext { key, value } => {
                notify(Notification::SetContext { key, value });
            }
            RuntimeMessage::ShowInformationMessage { message } => {
                notify(Notification::ShowMessage {
                    severity: MessageSeverity::Information,
                    message,
                });
            }
            RuntimeMessage::AppendOutput { channel, text } => {
                notify(Notification::AppendOutput { channel, text });
            }
            RuntimeMessage::ShowWarningMessage { message } => {
                notify(Notification::ShowMessage {
                    severity: MessageSeverity::Warning,
                    message,
                });
            }
            RuntimeMessage::ShowErrorMessage { message } => {
                notify(Notification::ShowMessage {
                    severity: MessageSeverity::Error,
                    message,
                });
            }
            RuntimeMessage::ApplyEdit { edit_id, edit } => match workspace::workspace_edit(&edit) {
                Ok(edit) => notify(Notification::ApplyEdit { edit_id, edit }),
                Err(error) => {
                    // The edit can never apply: answer now, without
                    // troubling the editor.
                    shared.reply_to_edit(EditReply {
                        edit_id,
                        applied: false,
                        events: Vec::new(),
                    });
                    notify(Notification::RuntimeError(format!(
                        "invalid workspace edit from the runtime: {error}"
                    )));
                }
            },
            RuntimeMessage::Ask { ask_id, ask } => match ui::ask(&ask) {
                Ok(ask) => {
                    let mut pending = shared
                        .asks
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    // A reused id would replace the first question and slip
                    // past the limit below: refuse it like an overflow.
                    if pending.len() >= MAX_PENDING_ASKS || pending.contains_key(&ask_id) {
                        drop(pending);
                        let _ = shared.transport.send(&HostMessage::AskAnswer {
                            ask_id,
                            answer: ui::wire_answer(&ask, &ask.dismissed()),
                        });
                        notify(Notification::RuntimeError(
                            "too many unanswered questions from the runtime, or a question id used twice"
                                .to_string(),
                        ));
                    } else {
                        pending.insert(ask_id, ask.clone());
                        drop(pending);
                        notify(Notification::Ask { ask_id, ask });
                    }
                }
                Err(error) => {
                    // Cannot be asked: answer "dismissed" so the extension
                    // does not wait for ever.
                    let _ = shared.transport.send(&HostMessage::AskAnswer {
                        ask_id,
                        answer: WireAnswer::Done { done: false },
                    });
                    notify(Notification::RuntimeError(format!(
                        "invalid question from the runtime: {error}"
                    )));
                }
            },
            RuntimeMessage::Error { id: None, message } => {
                notify(Notification::RuntimeError(message));
            }
            RuntimeMessage::Error {
                id: Some(id),
                message,
            } => shared.complete(id, Err(message)),
            RuntimeMessage::SetDiagnostics {
                collection,
                uri,
                diagnostics,
            } => match Uri::parse(&uri) {
                Ok(uri) => notify(Notification::SetDiagnostics {
                    collection,
                    uri,
                    diagnostics: diagnostics.iter().map(language::diagnostic).collect(),
                }),
                Err(error) => notify(Notification::RuntimeError(format!(
                    "diagnostics for an invalid URI {uri:?}: {error}"
                ))),
            },
            RuntimeMessage::ClearDiagnostics { collection, uri } => {
                let uri = match uri.as_deref().map(Uri::parse).transpose() {
                    Ok(uri) => uri,
                    Err(error) => {
                        notify(Notification::RuntimeError(format!(
                            "diagnostics cleared for an invalid URI: {error}"
                        )));
                        continue;
                    }
                };
                notify(Notification::ClearDiagnostics { collection, uri });
            }
            RuntimeMessage::CreateDecorationType { key, style } => {
                notify(Notification::CreateDecorationType {
                    key,
                    style: Box::new(decoration::style(&style)),
                });
            }
            RuntimeMessage::RemoveDecorationType { key } => {
                notify(Notification::RemoveDecorationType { key });
            }
            RuntimeMessage::SetDecorations {
                key,
                uri,
                decorations,
            } => match Uri::parse(&uri) {
                Ok(uri) => notify(Notification::SetDecorations {
                    key,
                    uri,
                    decorations: decorations.iter().map(decoration::decoration).collect(),
                }),
                Err(error) => notify(Notification::RuntimeError(format!(
                    "decorations for an invalid URI {uri:?}: {error}"
                ))),
            },
            RuntimeMessage::SetLanguageConfiguration {
                key,
                language,
                configuration,
            } => notify(Notification::SetLanguageConfiguration {
                configuration: configuration
                    .map(|value| Box::new(LanguageConfiguration::from_value(&language, &value))),
                key,
                language,
            }),
            RuntimeMessage::SetWebview { key, webview } => {
                if webview.is_none() {
                    webview_texts.forget(&key);
                }
                notify(Notification::SetWebview {
                    key,
                    webview: webview.map(webview::webview),
                });
            }
            RuntimeMessage::WebviewText {
                key,
                what,
                text,
                last,
            } => match webview_texts.add(&key, what, text, last) {
                Ok(None) => {}
                Ok(Some(text)) => notify(match what {
                    WebviewText::Html => Notification::SetWebviewHtml { key, html: text },
                    WebviewText::Message => Notification::PostToWebview { key, message: text },
                }),
                Err(error) => notify(Notification::RuntimeError(error)),
            },
            RuntimeMessage::RevealWebview {
                key,
                preserve_focus,
            } => notify(Notification::RevealWebview {
                key,
                preserve_focus,
            }),
            RuntimeMessage::SetTestController { controller, state } => {
                notify(Notification::SetTestController {
                    controller,
                    state: state.map(testing::controller),
                });
            }
            RuntimeMessage::ChangeTests {
                controller,
                tests,
                removed,
            } => notify(Notification::ChangeTests {
                controller,
                tests: testing::tests(tests),
                removed,
            }),
            RuntimeMessage::TestRun {
                controller,
                run,
                event,
            } => {
                if let Some(event) = early_messages.event(&run, event) {
                    notify(Notification::TestRun {
                        controller,
                        run,
                        event,
                    });
                }
            }
            RuntimeMessage::OutdateTests { controller, tests } => {
                notify(Notification::OutdateTests { controller, tests });
            }
            RuntimeMessage::SetStatusItem { key, item } => notify(Notification::SetStatusItem {
                key,
                item: item.map(status::item),
            }),
            RuntimeMessage::Progress { key, progress } => notify(Notification::Progress {
                key,
                progress: status::progress(progress),
            }),
            RuntimeMessage::UpdateTreeView { view, state } => {
                notify(Notification::UpdateTreeView {
                    view,
                    state: tree::view(state),
                });
            }
            RuntimeMessage::RemoveTreeView { view } => {
                notify(Notification::RemoveTreeView { view });
            }
            RuntimeMessage::TreeChanged { view, items } => {
                notify(Notification::TreeChanged {
                    view,
                    items: items.map(tree::items),
                });
            }
            RuntimeMessage::RevealTreeItem {
                view,
                path,
                select,
                focus,
                expand,
            } => notify(Notification::RevealTreeItem {
                view,
                reveal: tree::reveal(path, select, focus, expand),
            }),
            RuntimeMessage::RegisterProvider {
                provider_id,
                kind,
                selector,
                trigger_characters,
                options,
            } => {
                shared
                    .providers
                    .register(provider_id, kind, &selector, trigger_characters, options)
            }
            RuntimeMessage::UnregisterProvider { provider_id } => {
                shared.providers.unregister(provider_id);
            }
            RuntimeMessage::ProviderChanged { provider_id, uri } => {
                // A provider that is not (or no longer) registered has
                // nothing to refresh.
                if let Some(kind) = shared.providers.kind_of(provider_id) {
                    let uri = uri.as_deref().and_then(|uri| Uri::parse(uri).ok());
                    notify(Notification::ProviderChanged { kind, uri });
                }
            }
            response @ (RuntimeMessage::Activated { .. }
            | RuntimeMessage::CommandExecuted { .. }
            | RuntimeMessage::Completions { .. }
            | RuntimeMessage::CompletionResolved { .. }
            | RuntimeMessage::HoverResult { .. }
            | RuntimeMessage::Definitions { .. }
            | RuntimeMessage::CodeActions { .. }
            | RuntimeMessage::Provided { .. }
            | RuntimeMessage::WillFilesEdit { .. }
            | RuntimeMessage::WillSaveEdits { .. }
            | RuntimeMessage::TreeItems { .. }
            | RuntimeMessage::DebugSession { .. }
            | RuntimeMessage::DebugConfigurations { .. }
            | RuntimeMessage::FormattingEdits { .. }) => {
                if let Some(id) = response.response_to() {
                    shared.complete(id, Ok(response));
                }
            }
        }
    }
    shared.close();
}

/// One extension running in one runtime. Every method takes `&self` and
/// requests return futures, so several can be in flight at once; the host
/// is `Send + Sync` and can be shared (`Arc`) with spawned tasks. Dropping
/// it stops the runtime.
pub struct ExtensionHost {
    shared: Arc<Shared>,
    kind: RuntimeKind,
    /// `None` once shut down.
    session: Mutex<Option<RuntimeSession>>,
    /// What the extension asked to be activated by (`activationEvents`,
    /// plus the events VS Code derives from its contributions).
    activation_events: Mutex<Vec<ActivationEvent>>,
    activated: AtomicBool,
}

impl ExtensionHost {
    /// Launches `extension_dir` in `runtime`. The extension is not activated
    /// yet: call [`ExtensionHost::activate`], or let the editor's events do
    /// it with [`ExtensionHost::activate_on`] (the events come from the
    /// extension's `package.json`, when it can be read). What the extension
    /// does is delivered through the returned [`Notifications`].
    pub fn launch(
        runtime: &dyn ExtensionRuntime,
        platform: &dyn Platform,
        extension_dir: &Path,
    ) -> Result<(Self, Notifications), HostError> {
        let session = runtime.launch(platform, extension_dir)?;
        let (host, notifications) = Self::with_session(session);
        // An unreadable manifest only means no event will activate the
        // extension: `activate` still works.
        if let Ok(manifest) = Manifest::load(extension_dir) {
            host.set_activation_events(manifest.effective_activation_events());
            let patterns = word_patterns(&manifest, extension_dir);
            if !patterns.is_empty() {
                host.send_notification(&HostMessage::WordPatterns { patterns })?;
            }
        }
        Ok((host, notifications))
    }

    /// Starts driving an already running session.
    pub fn with_session(session: RuntimeSession) -> (Self, Notifications) {
        let shared = Arc::new(Shared {
            transport: session.transport(),
            requests: Mutex::default(),
            next_id: AtomicU64::new(1),
            request_timeout: Mutex::new(DEFAULT_REQUEST_TIMEOUT),
            providers: language::Providers::default(),
            asks: Mutex::default(),
        });
        let (sender, receiver) = mpsc::channel(NOTIFICATION_QUEUE_CAPACITY);
        let driver = shared.clone();
        // Ends on its own when the runtime's channel closes (exit, crash,
        // or the session killing it on shutdown/drop).
        thread::spawn(move || drive(driver, sender));
        let host = Self {
            shared,
            kind: session.kind(),
            session: Mutex::new(Some(session)),
            activation_events: Mutex::new(Vec::new()),
            activated: AtomicBool::new(false),
        };
        let notifications = Notifications {
            receiver,
            shared: host.shared.clone(),
        };
        (host, notifications)
    }

    pub fn kind(&self) -> RuntimeKind {
        self.kind
    }

    /// OS process id of a local runtime that has not been shut down.
    pub fn pid(&self) -> Option<u32> {
        self.session().as_ref().and_then(RuntimeSession::pid)
    }

    fn session(&self) -> MutexGuard<'_, Option<RuntimeSession>> {
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Maximum wait for the response to each request started afterwards.
    /// On expiry the request is cancelled and fails with
    /// [`HostError::Timeout`].
    pub fn set_request_timeout(&self, timeout: Duration) {
        *self
            .shared
            .request_timeout
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = timeout;
    }

    fn request_timeout(&self) -> Duration {
        *self
            .shared
            .request_timeout
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Runs the extension's `activate()`.
    pub async fn activate(&self) -> Result<(), HostError> {
        self.request("activation", |id| HostMessage::Activate { id })
            .await?;
        self.activated.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Replaces the events that activate the extension.
    pub fn set_activation_events(&self, events: Vec<ActivationEvent>) {
        *self
            .activation_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = events;
    }

    /// Whether the extension is activated (it ran `activate()` successfully).
    pub fn is_activated(&self) -> bool {
        self.activated.load(Ordering::SeqCst)
    }

    /// The editor saw `event` (a document of a language opened, a command
    /// invoked, startup...): activates the extension if it declared that
    /// event and is not activated yet. Returns whether this call activated
    /// it. Call it *before* telling the extension about what happened — a
    /// document that opens, say — so that its listeners and providers
    /// exist. Meant to be called from one place (the editor's thread): two
    /// concurrent calls could activate twice.
    pub async fn activate_on(&self, event: &ActivationEvent) -> Result<bool, HostError> {
        let declared = self
            .activation_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(event);
        if !declared || self.is_activated() {
            return Ok(false);
        }
        self.activate().await?;
        Ok(true)
    }

    /// Whether [`activate_on`](Self::activate_on) would activate it now.
    pub fn would_activate_on(&self, event: &ActivationEvent) -> bool {
        !self.is_activated()
            && self
                .activation_events
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .contains(event)
    }

    /// Activates the extension if it declared a `workspaceContains:` event
    /// that one of `folders` satisfies. Returns whether this call activated
    /// it. The editor calls it when the workspace folders are known, and with
    /// the added ones when folders are added. Searching a folder for a glob
    /// is bounded: all the patterns together get a couple of seconds.
    pub async fn activate_for_workspace(&self, folders: &[PathBuf]) -> Result<bool, HostError> {
        self.activate_for_workspace_before(folders, Instant::now() + workspace_contains::MAX_TIME)
            .await
    }

    /// [`activate_for_workspace`](Self::activate_for_workspace) with the time
    /// limit given by the caller, who may share it among several extensions.
    pub async fn activate_for_workspace_before(
        &self,
        folders: &[PathBuf],
        deadline: Instant,
    ) -> Result<bool, HostError> {
        let patterns: Vec<String> = self
            .activation_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .filter_map(|event| match event {
                ActivationEvent::WorkspaceContains(pattern) => Some(pattern.clone()),
                _ => None,
            })
            .collect();
        for pattern in patterns {
            if workspace_contains::folders_contain_before(folders, &pattern, deadline) {
                return self
                    .activate_on(&ActivationEvent::WorkspaceContains(pattern))
                    .await;
            }
        }
        Ok(false)
    }

    /// Runs a registered command to completion.
    pub fn execute_command<'a>(
        &'a self,
        command: &str,
    ) -> impl Future<Output = Result<(), HostError>> + Send + 'a {
        self.execute_command_with(command, Vec::new())
    }

    /// Runs a registered command with arguments (JSON) to completion: what
    /// an editor does with a code action's [`Command`](native_osscode_api::workspace::language::Command).
    pub fn execute_command_with<'a>(
        &'a self,
        command: &str,
        arguments: Vec<serde_json::Value>,
    ) -> impl Future<Output = Result<(), HostError>> + Send + 'a {
        let command = command.to_string();
        self.request("command completion", move |id| {
            HostMessage::ExecuteCommand {
                id,
                command,
                arguments,
            }
        })
    }

    /// Like [`ExtensionHost::execute_command_with`], and gives back what the
    /// command returned: `vscode.commands.executeCommand`'s value, when it is
    /// JSON data (not a function, not too long), else `None`.
    pub async fn execute_command_returning(
        &self,
        command: &str,
        arguments: Vec<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, HostError> {
        let command = command.to_string();
        let reply = self
            .request_message("command completion", move |id| {
                HostMessage::ExecuteCommand {
                    id,
                    command,
                    arguments,
                }
            })
            .await?;
        Ok(match reply {
            RuntimeMessage::CommandExecuted { result, .. } => result,
            _ => None,
        })
    }

    /// Makes a debug configuration ready (`debug`'s configuration providers,
    /// `${variables}`) and runs the adapter of its type, which this extension
    /// declares. `None` when the person or the extension gave up. Activate the
    /// extension on `onDebugResolve:<type>` first. Waits for
    /// [`DEBUG_START_TIMEOUT`] at most, whatever the request timeout.
    pub async fn start_debug_session(
        &self,
        start: &DebugStart,
    ) -> Result<Option<DebugSession>, HostError> {
        let start = start.clone();
        let reply = self
            .request_message_within(DEBUG_START_TIMEOUT, "a debug session", move |id| {
                HostMessage::StartDebugSession {
                    id,
                    debug_type: start.kind,
                    configuration: start.configuration,
                    folder: start.folder,
                    parent: start.parent,
                }
            })
            .await?;
        Ok(match reply {
            RuntimeMessage::DebugSession { session, .. } => session.map(|session| DebugSession {
                id: session.id,
                port: session.port,
                configuration: session.configuration,
            }),
            _ => None,
        })
    }

    /// The configurations the extension proposes for a type of debugger:
    /// those a `launch.json` begins with, or (`dynamic`) those it finds now.
    /// It may ask the person, as [`start_debug_session`] may.
    ///
    /// [`start_debug_session`]: Self::start_debug_session
    pub async fn debug_configurations(
        &self,
        kind: &str,
        folder: Option<&str>,
        dynamic: bool,
    ) -> Result<Vec<serde_json::Value>, HostError> {
        let reply = self
            .request_message_within(DEBUG_START_TIMEOUT, "debug configurations", |id| {
                HostMessage::ProvideDebugConfigurations {
                    id,
                    debug_type: kind.to_string(),
                    folder: folder.map(str::to_string),
                    dynamic,
                }
            })
            .await?;
        Ok(match reply {
            RuntimeMessage::DebugConfigurations { configurations, .. } => configurations,
            _ => Vec::new(),
        })
    }

    /// Tells the runtime about a change in the editor's documents.
    /// Delivered in order with the other messages; never waits for the
    /// runtime. Fails only when the runtime is gone.
    pub fn notify_document(&self, event: &DocumentEvent) -> Result<(), HostError> {
        self.send_notification(&workspace::document_event_message(event))
    }

    /// Tells the runtime the workspace folders (at start, and when they
    /// change).
    pub fn set_workspace_folders(&self, folders: &[WorkspaceFolder]) -> Result<(), HostError> {
        self.send_notification(&workspace::folders_message(folders))
    }

    /// Tells the runtime the editor's settings, flattened to dotted keys
    /// (`{"prettier.semi": false}`). They replace the previous ones; what an
    /// extension reads is these over its own declared defaults.
    pub fn set_configuration(&self, values: serde_json::Value) -> Result<(), HostError> {
        self.send_notification(&HostMessage::Configuration { values })
    }

    /// Tells the runtime whether the person trusts the workspace
    /// (`vscode.workspace.isTrusted`). Send it right after launch, before
    /// activating anything: until it arrives the runtime reports a trusted
    /// workspace, which is the safe choice only for folders the person
    /// opened knowingly. Extensions read it to refuse running what a
    /// cloned repository configures (a linter binary, a task). Once
    /// untrusted, trust can be granted later; it cannot be withdrawn
    /// without restarting the runtime.
    pub fn set_workspace_trusted(&self, trusted: bool) -> Result<(), HostError> {
        self.send_notification(&HostMessage::WorkspaceTrust { trusted })
    }

    /// Tells the runtime which document the active text editor shows
    /// (`None`: no editor is active).
    pub fn set_active_document(&self, uri: Option<&Uri>) -> Result<(), HostError> {
        self.send_notification(&HostMessage::ActiveEditor {
            uri: uri.map(Uri::to_string),
        })
    }

    /// Tells the runtime where the cursors are in the text editor of an open
    /// document (`TextEditor.selections`), the main one first, and what moved
    /// them when that is known. Send it after the change of text that moved
    /// them, and before [`ExtensionHost::set_active_document`] when the editor
    /// becomes active: a listener of that change then reads them as they are.
    /// An empty list changes nothing, as an editor has at least one.
    pub fn set_selections(
        &self,
        uri: &Uri,
        selections: &[Selection],
        kind: Option<SelectionChangeKind>,
    ) -> Result<(), HostError> {
        if selections.is_empty() {
            return Ok(());
        }
        self.send_notification(&ui::selections_message(uri, selections, kind))
    }

    /// Tells the runtime which documents the visible text editors show.
    pub fn set_visible_documents(&self, uris: &[Uri]) -> Result<(), HostError> {
        self.send_notification(&HostMessage::VisibleEditors {
            uris: uris.iter().map(Uri::to_string).collect(),
        })
    }

    /// The children of an item of a tree view, or its roots. Empty when the
    /// item is gone, or when the extension has not made the view: activate it
    /// on [`ActivationEvent::OnView`] first, and ask again on
    /// [`Notification::UpdateTreeView`], as it may come later.
    pub async fn tree_children(
        &self,
        view: &str,
        item: Option<&str>,
    ) -> Result<Vec<TreeItem>, HostError> {
        let (view, item) = (view.to_string(), item.map(str::to_string));
        self.request_tree_items(move |id| HostMessage::TreeChildren { id, view, item })
            .await
    }

    /// The item with what the extension computes only when the person points
    /// at it (`resolveTreeItem`: its tooltip, its command). `None` when it is
    /// gone.
    pub async fn resolve_tree_item(
        &self,
        view: &str,
        item: &str,
    ) -> Result<Option<TreeItem>, HostError> {
        let (view, item) = (view.to_string(), item.to_string());
        let items = self
            .request_tree_items(move |id| HostMessage::ResolveTreeItem { id, view, item })
            .await?;
        Ok(items.into_iter().next())
    }

    async fn request_tree_items(
        &self,
        make: impl FnOnce(RequestId) -> HostMessage,
    ) -> Result<Vec<TreeItem>, HostError> {
        Ok(match self.request_message("tree items", make).await? {
            RuntimeMessage::TreeItems { items, .. } => tree::items(items),
            _ => Vec::new(),
        })
    }

    /// The person picked an item of a tree view: runs its own command, if it
    /// has one, or `command` of its menu, which gets the item and the
    /// `selected` ones, as VS Code gives them.
    pub async fn execute_tree_item(
        &self,
        view: &str,
        item: &str,
        command: Option<&str>,
        selected: &[String],
    ) -> Result<(), HostError> {
        let (view, item) = (view.to_string(), item.to_string());
        let (command, selected) = (command.map(str::to_string), selected.to_vec());
        self.request("command completion", move |id| {
            HostMessage::ExecuteTreeItem {
                id,
                view,
                item,
                command,
                selected,
            }
        })
        .await
    }

    /// The person wants to see a view the extension draws itself: it makes
    /// the view's webview, unless it is there, and has it revealed
    /// ([`WebviewHost`](native_osscode_api::webview::WebviewHost)).
    pub async fn resolve_webview_view(&self, view: &str) -> Result<(), HostError> {
        let view = view.to_string();
        self.request("the view", move |id| HostMessage::ResolveWebviewView {
            id,
            view,
        })
        .await
    }

    /// A webview's document sent this message, as JSON.
    pub fn webview_message(&self, key: &str, message: String) -> Result<(), HostError> {
        self.send_notification(&HostMessage::WebviewMessage {
            key: key.to_string(),
            message,
        })
    }

    /// Whether the person sees a webview, and works in it.
    pub fn set_webview_state(
        &self,
        key: &str,
        visible: bool,
        active: bool,
    ) -> Result<(), HostError> {
        self.send_notification(&HostMessage::WebviewState {
            key: key.to_string(),
            visible,
            active,
        })
    }

    /// The person closed a webview. Its end is then told as when the
    /// extension closes it.
    pub fn close_webview(&self, key: &str) -> Result<(), HostError> {
        self.send_notification(&HostMessage::CloseWebview {
            key: key.to_string(),
        })
    }

    /// The person wants to see the tests under `test`, or the first ones: the
    /// extension looks for them, if it did not yet, and tells
    /// [`TestingHost`](native_osscode_api::testing::TestingHost).
    pub fn resolve_tests(&self, controller: &str, test: Option<&str>) -> Result<(), HostError> {
        self.send_notification(&HostMessage::ResolveTests {
            controller: controller.to_string(),
            test: test.map(str::to_string),
        })
    }

    /// Has a controller that `refreshes` look for its tests again.
    pub fn refresh_tests(&self, controller: &str) -> Result<(), HostError> {
        self.send_notification(&HostMessage::RefreshTests {
            controller: controller.to_string(),
        })
    }

    /// Runs the tests `include`, or all, but those in `exclude`, with a
    /// profile of their controller. `run` is a key that was not used before,
    /// beginning with something else than `e`: the editor hears of the run by
    /// it, from its beginning to its end.
    pub fn run_tests(
        &self,
        controller: &str,
        run: &str,
        profile: &str,
        include: Option<Vec<String>>,
        exclude: Vec<String>,
    ) -> Result<(), HostError> {
        self.send_notification(&HostMessage::RunTests {
            controller: controller.to_string(),
            run: run.to_string(),
            profile: profile.to_string(),
            include,
            exclude,
        })
    }

    /// Asks a run to end, and makes it the second time, or after ten seconds.
    pub fn cancel_test_run(&self, controller: &str, run: &str) -> Result<(), HostError> {
        self.send_notification(&HostMessage::CancelTestRun {
            controller: controller.to_string(),
            run: run.to_string(),
        })
    }

    /// The person picked a status bar item: runs its command, if it has one.
    pub async fn execute_status_item(&self, key: &str) -> Result<(), HostError> {
        let key = key.to_string();
        self.request("command completion", move |id| {
            HostMessage::ExecuteStatusItem { id, key }
        })
        .await
    }

    /// The person wants a task that says it is `cancellable` to end: the
    /// extension is told, and ends it when it can.
    pub fn cancel_progress(&self, key: &str) -> Result<(), HostError> {
        self.send_notification(&HostMessage::CancelProgress {
            key: key.to_string(),
        })
    }

    /// Tells the extension what the person did to a tree view.
    pub fn notify_tree(&self, view: &str, event: &TreeEvent) -> Result<(), HostError> {
        self.send_notification(&HostMessage::TreeEvent {
            view: view.to_string(),
            event: tree::wire_event(event),
        })
    }

    /// Tells the runtime the editor's tab groups (`window.tabGroups`).
    pub fn set_tab_groups(&self, groups: &[TabGroup]) -> Result<(), HostError> {
        self.send_notification(&HostMessage::Tabs {
            groups: ui::wire_tab_groups(groups),
        })
    }

    /// Tells the runtime that files were created, deleted or renamed
    /// (`workspace.onDidCreateFiles`, ...).
    pub fn notify_files_changed(
        &self,
        operation: FileOperationKind,
        files: &[FileChange],
    ) -> Result<(), HostError> {
        self.send_notification(&HostMessage::FilesChanged {
            operation: ui::wire_file_operation(operation),
            files: ui::wire_files(files),
        })
    }

    /// Tells the extension that files are about to be created, deleted or
    /// renamed (`workspace.onWillCreateFiles`, ...) and waits for its
    /// listeners. Returns the workspace edit they asked to be applied with
    /// the operation, if any.
    pub async fn will_change_files(
        &self,
        operation: FileOperationKind,
        files: &[FileChange],
    ) -> Result<Option<WorkspaceEdit>, HostError> {
        let reply = self
            .request_message("file operation listeners", |id| {
                HostMessage::WillChangeFiles {
                    id,
                    operation: ui::wire_file_operation(operation),
                    files: ui::wire_files(files),
                }
            })
            .await?;
        match reply {
            RuntimeMessage::WillFilesEdit {
                edit: Some(edit), ..
            } => workspace::workspace_edit(&edit)
                .map(Some)
                .map_err(|error| HostError::Runtime(format!("invalid workspace edit: {error}"))),
            _ => Ok(None),
        }
    }

    /// Tells the extension that `document` is about to be saved
    /// (`workspace.onWillSaveTextDocument`) and waits for its listeners.
    /// Returns the edits they asked to be applied first, against the
    /// document's current text.
    pub async fn will_save(
        &self,
        document: &TextDocument,
        reason: SaveReason,
    ) -> Result<Vec<TextEdit>, HostError> {
        let uri = document.uri().to_string();
        let reply = self
            .request_message("save listeners", |id| HostMessage::WillSave {
                id,
                uri,
                reason: reason.number(),
            })
            .await?;
        match reply {
            RuntimeMessage::WillSaveEdits { edits, .. } => {
                Ok(edits.iter().map(language::text_edit).collect())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Answers a question the editor did not answer when it was asked
    /// ([`PromptHost::ask`](native_osscode_api::PromptHost::ask) returned
    /// `None`). A second answer to the same question is ignored.
    pub fn answer(&self, ask_id: u64, answer: Answer) {
        self.shared.answer(ask_id, answer);
    }

    /// Answers a [`Notification::ApplyEdit`] handled outside
    /// [`Notification::apply`].
    pub fn reply_to_edit(&self, reply: EditReply) {
        self.shared.reply_to_edit(reply);
    }

    fn send_notification(&self, message: &HostMessage) -> Result<(), HostError> {
        self.shared.transport.send(message).map_err(|error| {
            if error.kind() == io::ErrorKind::BrokenPipe {
                HostError::RuntimeExited {
                    waiting_for: "a notification",
                }
            } else {
                error.into()
            }
        })
    }

    /// Whether the extension has registered a provider of `kind` that
    /// selects `document` (yet: language clients register some of them
    /// only once their server has said what it can do). An editor can use
    /// it to offer a feature only where it will be answered.
    pub fn has_provider(&self, kind: ProviderKind, document: &TextDocument) -> bool {
        !self.shared.providers.matching(kind, document).is_empty()
    }

    /// Characters that should trigger completion in `document`, from the
    /// completion providers registered for it.
    pub fn completion_trigger_characters(&self, document: &TextDocument) -> Vec<String> {
        self.shared.providers.trigger_characters(document)
    }

    /// `CompletionItemProvider`s: asks every registered provider selecting
    /// `document` and merges their items. A provider that fails is skipped;
    /// the call fails only when every provider did.
    pub async fn provide_completion(
        &self,
        document: &TextDocument,
        position: Position,
        trigger_character: Option<&str>,
    ) -> Result<CompletionList, HostError> {
        let uri = document.uri().to_string();
        let mut list = CompletionList::default();
        let mut outcome = ProviderAnswers::new();
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching(ProviderKind::Completion, document)
        });
        while let Some(provider_id) = asking.next() {
            let reply = self
                .request_message("completions", |id| HostMessage::ProvideCompletion {
                    id,
                    provider_id,
                    uri: uri.clone(),
                    position: language::wire_position(position),
                    trigger_character: trigger_character.map(str::to_owned),
                })
                .await;
            if matches!(&reply, Err(error) if asking.is_gone(provider_id, error)) {
                continue;
            }
            outcome.record(reply, |reply| {
                if let RuntimeMessage::Completions {
                    items,
                    is_incomplete,
                    ..
                } = reply
                {
                    list.items.extend(items.iter().map(|wire| {
                        let mut item = language::completion_item(wire);
                        item.resolve = wire.resolve_token.map(|token| (provider_id, token));
                        item
                    }));
                    list.is_incomplete |= is_incomplete;
                }
            });
        }
        outcome.finish(list)
    }

    /// `resolveCompletionItem`: what the provider that offered `item` adds
    /// to it when it is chosen or shown (documentation, details, the edits
    /// of an auto-import). `item` itself when it cannot be resolved (it
    /// carries no token, the token expired, the provider is gone or fails).
    pub async fn resolve_completion(
        &self,
        item: &CompletionItem,
    ) -> Result<CompletionItem, HostError> {
        let Some((provider_id, token)) = item.resolve else {
            return Ok(item.clone());
        };
        if self.shared.providers.kind_of(provider_id) != Some(ProviderKind::Completion) {
            return Ok(item.clone());
        }
        let reply = self
            .request_message("completion resolve", |id| HostMessage::ResolveCompletion {
                id,
                provider_id,
                token,
            })
            .await?;
        Ok(match reply {
            RuntimeMessage::CompletionResolved {
                item: Some(wire), ..
            } => {
                let mut resolved = language::completion_item(&wire);
                // What the first answer had stays unless the resolve gave
                // something better.
                resolved.text_edit = resolved.text_edit.or_else(|| item.text_edit.clone());
                resolved.insert_text = resolved.insert_text.or_else(|| item.insert_text.clone());
                resolved.insert_text_is_snippet = if wire.insert_text.is_some() {
                    wire.insert_snippet
                } else {
                    item.insert_text_is_snippet
                };
                resolved.detail = resolved.detail.or_else(|| item.detail.clone());
                resolved.documentation = resolved
                    .documentation
                    .or_else(|| item.documentation.clone());
                resolved.filter_text = resolved.filter_text.or_else(|| item.filter_text.clone());
                resolved.sort_text = resolved.sort_text.or_else(|| item.sort_text.clone());
                resolved.kind = resolved.kind.or(item.kind);
                resolved.label = item.label.clone();
                resolved.resolve = None;
                resolved
            }
            _ => item.clone(),
        })
    }

    /// `HoverProvider`s: every provider's answer, in registration order.
    pub async fn provide_hover(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<Hover>, HostError> {
        let uri = document.uri().to_string();
        let mut hovers = Vec::new();
        let mut outcome = ProviderAnswers::new();
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching(ProviderKind::Hover, document)
        });
        while let Some(provider_id) = asking.next() {
            let reply = self
                .request_message("hover", |id| HostMessage::ProvideHover {
                    id,
                    provider_id,
                    uri: uri.clone(),
                    position: language::wire_position(position),
                })
                .await;
            if matches!(&reply, Err(error) if asking.is_gone(provider_id, error)) {
                continue;
            }
            outcome.record(reply, |reply| {
                if let RuntimeMessage::HoverResult {
                    hover: Some(hover), ..
                } = reply
                {
                    hovers.push(language::hover(&hover));
                }
            });
        }
        outcome.finish(hovers)
    }

    /// `DefinitionProvider`s: every provider's locations.
    pub async fn provide_definition(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<Location>, HostError> {
        let uri = document.uri().to_string();
        let mut locations = Vec::new();
        let mut outcome = ProviderAnswers::new();
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching(ProviderKind::Definition, document)
        });
        while let Some(provider_id) = asking.next() {
            let reply = self
                .request_message("definition", |id| HostMessage::ProvideDefinition {
                    id,
                    provider_id,
                    uri: uri.clone(),
                    position: language::wire_position(position),
                })
                .await;
            if matches!(&reply, Err(error) if asking.is_gone(provider_id, error)) {
                continue;
            }
            outcome.record(reply, |reply| {
                if let RuntimeMessage::Definitions {
                    locations: found, ..
                } = reply
                {
                    locations.extend(found.iter().filter_map(language::location));
                }
            });
        }
        outcome.finish(locations)
    }

    /// `DocumentFormattingEditProvider`: the first provider registered for
    /// `document` formats it, as in VS Code (formatters do not combine).
    /// `None` when none is registered; the edits are against `document`'s
    /// current text.
    pub async fn provide_formatting(
        &self,
        document: &TextDocument,
        options: FormattingOptions,
    ) -> Result<Option<Vec<TextEdit>>, HostError> {
        let uri = document.uri().to_string();
        self.format(
            ProviderKind::Formatting,
            document,
            "formatting",
            |id, provider_id| HostMessage::ProvideFormatting {
                id,
                provider_id,
                uri: uri.clone(),
                tab_size: options.tab_size,
                insert_spaces: options.insert_spaces,
            },
        )
        .await
    }

    /// `DocumentRangeFormattingEditProvider`: like
    /// [`ExtensionHost::provide_formatting`], for `range` only.
    pub async fn provide_range_formatting(
        &self,
        document: &TextDocument,
        range: Range,
        options: FormattingOptions,
    ) -> Result<Option<Vec<TextEdit>>, HostError> {
        let uri = document.uri().to_string();
        self.format(
            ProviderKind::RangeFormatting,
            document,
            "range formatting",
            |id, provider_id| HostMessage::ProvideRangeFormatting {
                id,
                provider_id,
                uri: uri.clone(),
                range: language::wire_range(range),
                tab_size: options.tab_size,
                insert_spaces: options.insert_spaces,
            },
        )
        .await
    }

    /// The edits of the first formatter of `kind` for `document`, asked with
    /// the message `make` builds for a provider id.
    async fn format(
        &self,
        kind: ProviderKind,
        document: &TextDocument,
        waiting_for: &'static str,
        make: impl Fn(RequestId, u64) -> HostMessage,
    ) -> Result<Option<Vec<TextEdit>>, HostError> {
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching(kind, document)
        });
        while let Some(provider_id) = asking.next() {
            match self
                .request_message(waiting_for, |id| make(id, provider_id))
                .await
            {
                Ok(RuntimeMessage::FormattingEdits { edits, .. }) => {
                    return Ok(Some(edits.iter().map(language::text_edit).collect()))
                }
                Ok(_) => return Ok(Some(Vec::new())),
                Err(error) if asking.is_gone(provider_id, &error) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// `CodeActionProvider`s: every provider's actions. `only` limits them
    /// to those kinds (`["source.fixAll"]`); empty means all.
    pub async fn provide_code_actions(
        &self,
        document: &TextDocument,
        range: Range,
        only: &[&str],
    ) -> Result<Vec<CodeAction>, HostError> {
        let uri = document.uri().to_string();
        let mut actions = Vec::new();
        let mut outcome = ProviderAnswers::new();
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching(ProviderKind::CodeActions, document)
        });
        while let Some(provider_id) = asking.next() {
            let reply = self
                .request_message("code actions", |id| HostMessage::ProvideCodeActions {
                    id,
                    provider_id,
                    uri: uri.clone(),
                    range: language::wire_range(range),
                    only: only.iter().map(|kind| kind.to_string()).collect(),
                })
                .await;
            if matches!(&reply, Err(error) if asking.is_gone(provider_id, error)) {
                continue;
            }
            outcome.record(reply, |reply| {
                if let RuntimeMessage::CodeActions { actions: found, .. } = reply {
                    actions.extend(found.iter().filter_map(language::code_action));
                }
            });
        }
        outcome.finish(actions)
    }

    /// Sends the request built by `make` and waits for its response, the
    /// request timeout, or the runtime exiting — whichever comes first.
    /// Nothing is sent until the future is first polled.
    async fn request(
        &self,
        waiting_for: &'static str,
        make: impl FnOnce(RequestId) -> HostMessage,
    ) -> Result<(), HostError> {
        self.request_message(waiting_for, make).await.map(|_| ())
    }

    /// Like [`ExtensionHost::request`], keeping the response message.
    async fn request_message(
        &self,
        waiting_for: &'static str,
        make: impl FnOnce(RequestId) -> HostMessage,
    ) -> Result<RuntimeMessage, HostError> {
        self.request_message_within(self.request_timeout(), waiting_for, make)
            .await
    }

    async fn request_message_within(
        &self,
        timeout: Duration,
        waiting_for: &'static str,
        make: impl FnOnce(RequestId) -> HostMessage,
    ) -> Result<RuntimeMessage, HostError> {
        let id = RequestId(self.shared.next_id.fetch_add(1, Ordering::Relaxed));
        let (reply, response) = oneshot::channel();
        {
            let mut requests = self.shared.requests();
            if requests.closed {
                return Err(HostError::RuntimeExited { waiting_for });
            }
            requests.pending.insert(id, reply);
        }
        let mut guard = CancelOnDrop {
            shared: &self.shared,
            id: Some(id),
        };
        if let Err(error) = self.shared.transport.send(&make(id)) {
            // Never reached the runtime: nothing to cancel.
            guard.disarm();
            self.shared.requests().pending.remove(&id);
            return Err(if error.kind() == io::ErrorKind::BrokenPipe {
                HostError::RuntimeExited { waiting_for }
            } else {
                error.into()
            });
        }

        let reply = match future::select(response, Delay::new(timeout)).await {
            Either::Left((reply, _)) => reply,
            Either::Right(((), response)) => {
                if guard.cancel() {
                    return Err(HostError::Timeout {
                        waiting_for,
                        after: timeout,
                    });
                }
                // The response won the race against the timer.
                response.await
            }
        };
        guard.disarm();
        match reply {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(message)) => Err(HostError::Runtime(message)),
            Err(oneshot::Canceled) => Err(HostError::RuntimeExited { waiting_for }),
        }
    }

    /// Stops the runtime (clean exit, or killed after the default grace
    /// period). Pending and later requests fail with
    /// [`HostError::RuntimeExited`]; [`Notifications`] ends. Returns the
    /// exit status of a local runtime; `None` for a remote one or when
    /// already shut down.
    pub async fn shutdown(&self) -> Result<Option<ExitStatus>, HostError> {
        self.shutdown_with_grace(DEFAULT_SHUTDOWN_GRACE).await
    }

    /// Stops the runtime, killing it if it has not exited after `grace`.
    /// Waiting happens on a helper thread, never on the caller's executor.
    pub async fn shutdown_with_grace(
        &self,
        grace: Duration,
    ) -> Result<Option<ExitStatus>, HostError> {
        let Some(session) = self.session().take() else {
            return Ok(None);
        };
        self.shared.close();
        let (done, status) = oneshot::channel();
        thread::spawn(move || {
            let _ = done.send(session.shutdown(grace));
        });
        let status = status
            .await
            .map_err(|_| io::Error::other("runtime shutdown thread panicked"))??;
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::MAX_REPLACEMENTS;
    use futures::executor::block_on;
    use futures::future::{self, Either, FutureExt};
    use futures::StreamExt;
    use futures_timer::Delay;
    use native_osscode_api::{CommandHost, WindowHost};
    use native_osscode_protocol::{Transport, WireProviderKind, WireSelector};
    use native_osscode_runtime::RuntimeKind;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::{mpsc, Mutex};

    type Script = Vec<(HostMessage, Vec<RuntimeMessage>)>;
    type Sent = Arc<Mutex<Vec<HostMessage>>>;

    /// Replies to each scripted host message with canned runtime messages,
    /// delivered through a real blocking channel like a live runtime's.
    /// Unscripted messages (`Cancel`, `Shutdown`) are only recorded. Once
    /// the script is exhausted it either closes the channel (the runtime
    /// exits) or, when `silent`, stays open and quiet forever.
    struct ScriptedTransport {
        script: Mutex<VecDeque<(HostMessage, Vec<RuntimeMessage>)>>,
        sent: Sent,
        replies: Mutex<Option<mpsc::Sender<RuntimeMessage>>>,
        incoming: Mutex<mpsc::Receiver<RuntimeMessage>>,
        silent: bool,
        /// The runtime can no longer receive (its stdin is closed).
        refuse_sends: bool,
    }

    impl Transport for ScriptedTransport {
        fn send(&self, message: &HostMessage) -> io::Result<()> {
            if self.refuse_sends {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.sent.lock().unwrap().push(message.clone());
            let mut script = self.script.lock().unwrap();
            let is_request = matches!(
                message,
                HostMessage::Activate { .. } | HostMessage::ExecuteCommand { .. }
            );
            if is_request {
                let (expected, replies) = script.pop_front().expect("unscripted request");
                assert_eq!(&expected, message);
                let mut sender = self.replies.lock().unwrap();
                for reply in replies {
                    sender.as_ref().unwrap().send(reply).unwrap();
                }
                if script.is_empty() && !self.silent {
                    sender.take();
                }
            }
            Ok(())
        }

        fn recv(&self) -> io::Result<Option<RuntimeMessage>> {
            Ok(self.incoming.lock().unwrap().recv().ok())
        }

        fn recv_timeout(&self, timeout: Duration) -> io::Result<Option<RuntimeMessage>> {
            match self.incoming.lock().unwrap().recv_timeout(timeout) {
                Ok(message) => Ok(Some(message)),
                Err(mpsc::RecvTimeoutError::Disconnected) => Ok(None),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    Err(io::Error::new(io::ErrorKind::TimedOut, "silent"))
                }
            }
        }

        fn close(&self) {
            self.replies.lock().unwrap().take();
        }
    }

    /// Transport whose stream breaks with an I/O error.
    struct BrokenStream;

    impl Transport for BrokenStream {
        fn send(&self, _message: &HostMessage) -> io::Result<()> {
            Ok(())
        }
        fn recv(&self) -> io::Result<Option<RuntimeMessage>> {
            Err(io::ErrorKind::ConnectionReset.into())
        }
        fn recv_timeout(&self, _timeout: Duration) -> io::Result<Option<RuntimeMessage>> {
            self.recv()
        }
        fn close(&self) {}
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

    /// A runtime whose providers are replaced just before the host's request
    /// reaches them, as Prettier does when the active editor changes: a
    /// request to provider `n` finds it replaced by `n + 1`, until `last`
    /// (which answers, or fails when `last_fails`).
    struct ReplacingTransport {
        last: u64,
        last_fails: bool,
        asked: Arc<Mutex<Vec<u64>>>,
        replies: Mutex<Option<mpsc::Sender<RuntimeMessage>>>,
        incoming: Mutex<mpsc::Receiver<RuntimeMessage>>,
    }

    fn registration(provider_id: u64, kind: WireProviderKind) -> RuntimeMessage {
        RuntimeMessage::RegisterProvider {
            provider_id,
            kind,
            selector: vec![WireSelector {
                language: Some("javascript".into()),
                ..Default::default()
            }],
            trigger_characters: Vec::new(),
            options: Default::default(),
        }
    }

    impl Transport for ReplacingTransport {
        fn send(&self, message: &HostMessage) -> io::Result<()> {
            let (id, provider_id, kind) = match message {
                HostMessage::ProvideFormatting {
                    id, provider_id, ..
                } => (*id, *provider_id, WireProviderKind::Formatting),
                HostMessage::ProvideHover {
                    id, provider_id, ..
                } => (*id, *provider_id, WireProviderKind::Hover),
                _ => return Ok(()),
            };
            self.asked.lock().unwrap().push(provider_id);
            let answers = if provider_id < self.last {
                vec![
                    RuntimeMessage::UnregisterProvider { provider_id },
                    registration(provider_id + 1, kind),
                    RuntimeMessage::Error {
                        id: Some(id),
                        message: format!("unknown provider: {provider_id}"),
                    },
                ]
            } else if self.last_fails {
                vec![RuntimeMessage::Error {
                    id: Some(id),
                    message: "the formatter failed".into(),
                }]
            } else if kind == WireProviderKind::Hover {
                vec![RuntimeMessage::HoverResult { id, hover: None }]
            } else {
                vec![RuntimeMessage::FormattingEdits {
                    id,
                    edits: Vec::new(),
                }]
            };
            let sender = self.replies.lock().unwrap();
            for answer in answers {
                sender.as_ref().unwrap().send(answer).unwrap();
            }
            Ok(())
        }

        fn recv(&self) -> io::Result<Option<RuntimeMessage>> {
            Ok(self.incoming.lock().unwrap().recv().ok())
        }

        fn recv_timeout(&self, _timeout: Duration) -> io::Result<Option<RuntimeMessage>> {
            self.recv()
        }

        fn close(&self) {
            self.replies.lock().unwrap().take();
        }
    }

    /// A host whose runtime registered provider 1 of `kind`, and the ids it
    /// asks from then on.
    fn replacing_host(
        kind: WireProviderKind,
        last: u64,
        last_fails: bool,
    ) -> (ExtensionHost, Notifications, Arc<Mutex<Vec<u64>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (replies, incoming) = mpsc::channel();
        replies.send(registration(1, kind)).unwrap();
        // Delivered after the registration: once it is, provider 1 is known.
        replies
            .send(RuntimeMessage::RegisterCommand {
                command: "ready".into(),
            })
            .unwrap();
        let transport = ReplacingTransport {
            last,
            last_fails,
            asked: asked.clone(),
            replies: Mutex::new(Some(replies)),
            incoming: Mutex::new(incoming),
        };
        let session = RuntimeSession::from_transport(RuntimeKind::Node, Box::new(transport));
        let (host, mut notifications) = ExtensionHost::with_session(session);
        block_on(notifications.next()).expect("ready");
        (host, notifications, asked)
    }

    fn javascript() -> TextDocument {
        TextDocument::new(
            Uri::parse("file:///a.js").unwrap(),
            "javascript",
            1,
            "x".into(),
        )
    }

    #[test]
    fn a_formatter_replaced_while_it_is_asked_gives_way_to_the_new_one() {
        let (host, _notifications, asked) = replacing_host(WireProviderKind::Formatting, 2, false);
        let edits =
            block_on(host.provide_formatting(&javascript(), FormattingOptions::default())).unwrap();
        assert_eq!(edits, Some(Vec::new()));
        assert_eq!(*asked.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn a_registered_formatter_that_fails_is_an_error() {
        let (host, _notifications, asked) = replacing_host(WireProviderKind::Formatting, 1, true);
        let error = block_on(host.provide_formatting(&javascript(), FormattingOptions::default()))
            .unwrap_err();
        assert!(matches!(error, HostError::Runtime(_)), "{error}");
        assert_eq!(*asked.lock().unwrap(), [1]);
    }

    #[test]
    fn a_hover_provider_replaced_while_it_is_asked_is_not_an_error() {
        let (host, _notifications, asked) = replacing_host(WireProviderKind::Hover, 2, false);
        let hovers = block_on(host.provide_hover(&javascript(), Position::new(0, 0))).unwrap();
        assert!(hovers.is_empty());
        assert_eq!(*asked.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn providers_replaced_for_ever_do_not_hold_a_request_for_ever() {
        let (host, _notifications, asked) =
            replacing_host(WireProviderKind::Formatting, u64::MAX, false);
        let edits =
            block_on(host.provide_formatting(&javascript(), FormattingOptions::default())).unwrap();
        assert_eq!(edits, None);
        assert_eq!(asked.lock().unwrap().len(), 1 + MAX_REPLACEMENTS);
    }

    fn scripted_host(script: Script, silent: bool) -> (ExtensionHost, Notifications, Sent) {
        scripted_host_with(script, silent, false)
    }

    fn scripted_host_with(
        script: Script,
        silent: bool,
        refuse_sends: bool,
    ) -> (ExtensionHost, Notifications, Sent) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (replies, incoming) = mpsc::channel();
        let transport = ScriptedTransport {
            script: Mutex::new(script.into()),
            sent: sent.clone(),
            replies: Mutex::new(Some(replies)),
            incoming: Mutex::new(incoming),
            silent,
            refuse_sends,
        };
        let session = RuntimeSession::from_transport(RuntimeKind::Node, Box::new(transport));
        let (host, notifications) = ExtensionHost::with_session(session);
        (host, notifications, sent)
    }

    /// Runtime that answers the script, then exits.
    fn host(script: Script) -> (ExtensionHost, Notifications, Sent) {
        scripted_host(script, false)
    }

    /// Runtime that answers the script, then stays alive but never answers.
    fn silent_host(script: Script) -> (ExtensionHost, Notifications, Sent) {
        scripted_host(script, true)
    }

    /// Next item of the stream (`None` once it ended), failing the test
    /// instead of hanging if nothing comes.
    fn next_within(notifications: &mut Notifications) -> Option<Notification> {
        use futures::StreamExt;
        match block_on(future::select(
            notifications.next(),
            Delay::new(Duration::from_secs(5)),
        )) {
            Either::Left((next, _)) => next,
            Either::Right(_) => panic!("no notification and no end of stream within 5s"),
        }
    }

    fn execute(id: u64, command: &str) -> HostMessage {
        HostMessage::ExecuteCommand {
            id: RequestId(id),
            command: command.into(),
            arguments: Vec::new(),
        }
    }

    #[test]
    fn notifications_sent_before_a_response_are_ready_when_it_resolves() {
        let (host, mut notifications, sent) = host(vec![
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
                execute(2, "a.run"),
                vec![
                    RuntimeMessage::ShowInformationMessage {
                        message: "hi".into(),
                    },
                    RuntimeMessage::CommandExecuted {
                        id: RequestId(2),
                        result: None,
                    },
                ],
            ),
        ]);
        let editor = Recorder::default();

        block_on(host.activate()).unwrap();
        notifications.dispatch_ready(&editor);
        assert_eq!(*editor.commands.borrow(), vec!["a.run".to_string()]);

        block_on(host.execute_command("a.run")).unwrap();
        notifications.dispatch_ready(&editor);
        assert_eq!(
            *editor.messages.borrow(),
            vec![(MessageSeverity::Information, "hi".to_string())]
        );

        let status = block_on(host.shutdown()).unwrap();
        assert_eq!(status, None, "no local process behind a scripted transport");
        assert_eq!(sent.lock().unwrap().last(), Some(&HostMessage::Shutdown));
    }

    fn flood(count: usize) -> Vec<RuntimeMessage> {
        (0..count)
            .map(|i| RuntimeMessage::RegisterCommand {
                command: format!("c{i}"),
            })
            .collect()
    }

    #[test]
    fn dispatch_ready_applies_a_bounded_batch() {
        let mut replies = flood(DISPATCH_BATCH * 2 + 1);
        replies.push(RuntimeMessage::Activated { id: RequestId(1) });
        let (host, mut notifications, _) =
            host(vec![(HostMessage::Activate { id: RequestId(1) }, replies)]);
        let editor = Recorder::default();
        block_on(host.activate()).unwrap();

        assert!(notifications.dispatch_ready(&editor), "more are ready");
        assert_eq!(editor.commands.borrow().len(), DISPATCH_BATCH);
        assert!(notifications.dispatch_ready(&editor));
        assert!(!notifications.dispatch_ready(&editor), "all applied");
        assert_eq!(editor.commands.borrow().len(), DISPATCH_BATCH * 2 + 1);
        assert_eq!(
            *editor.commands.borrow().last().unwrap(),
            format!("c{}", DISPATCH_BATCH * 2)
        );
    }

    #[test]
    fn a_flood_of_notifications_holds_the_runtime_back() {
        let count = NOTIFICATION_QUEUE_CAPACITY * 2;
        let mut replies = flood(count);
        replies.push(RuntimeMessage::Activated { id: RequestId(1) });
        let (host, mut notifications, _) =
            host(vec![(HostMessage::Activate { id: RequestId(1) }, replies)]);
        host.set_request_timeout(Duration::from_millis(200));
        // Nobody drains the queue: once it is full the driver stops reading
        // the runtime, so the response behind the flood is not seen.
        assert!(matches!(
            block_on(host.activate()),
            Err(HostError::Timeout { .. })
        ));
        // Nothing was lost meanwhile, and the order is kept.
        for i in 0..count {
            assert_eq!(
                next_within(&mut notifications),
                Some(Notification::RegisterCommand {
                    command: format!("c{i}")
                })
            );
        }
    }

    #[test]
    fn runtime_error_fails_its_request() {
        let (host, _, _) = host(vec![(
            HostMessage::Activate { id: RequestId(1) },
            vec![RuntimeMessage::Error {
                id: Some(RequestId(1)),
                message: "boom".into(),
            }],
        )]);
        match block_on(host.activate()) {
            Err(HostError::Runtime(message)) => assert_eq!(message, "boom"),
            other => panic!("expected runtime error, got {other:?}"),
        }
    }

    #[test]
    fn error_not_tied_to_a_request_is_a_notification() {
        // With several requests in flight there is no way to know which one
        // an id-less error belongs to, so none of them is failed by it.
        let (host, mut notifications, _) = host(vec![(
            HostMessage::Activate { id: RequestId(1) },
            vec![
                RuntimeMessage::Error {
                    id: None,
                    message: "invalid json".into(),
                },
                RuntimeMessage::Activated { id: RequestId(1) },
            ],
        )]);
        let editor = Recorder::default();
        block_on(host.activate()).unwrap();
        notifications.dispatch_ready(&editor);
        assert_eq!(
            *editor.messages.borrow(),
            vec![(MessageSeverity::Error, "invalid json".to_string())]
        );
    }

    #[test]
    fn responses_to_other_requests_are_ignored() {
        let (host, _, _) = host(vec![(
            execute(1, "a.run"),
            vec![
                RuntimeMessage::CommandExecuted {
                    id: RequestId(41),
                    result: None,
                },
                RuntimeMessage::Error {
                    id: Some(RequestId(42)),
                    message: "stale".into(),
                },
                RuntimeMessage::CommandExecuted {
                    id: RequestId(1),
                    result: None,
                },
            ],
        )]);
        block_on(host.execute_command("a.run")).unwrap();
    }

    #[test]
    fn each_request_gets_a_fresh_id() {
        let (host, _, sent) = host(vec![
            (
                HostMessage::Activate { id: RequestId(1) },
                vec![RuntimeMessage::Activated { id: RequestId(1) }],
            ),
            (
                execute(2, "a"),
                vec![RuntimeMessage::CommandExecuted {
                    id: RequestId(2),
                    result: None,
                }],
            ),
            (
                execute(3, "a"),
                vec![RuntimeMessage::CommandExecuted {
                    id: RequestId(3),
                    result: None,
                }],
            ),
        ]);
        block_on(host.activate()).unwrap();
        block_on(host.execute_command("a")).unwrap();
        block_on(host.execute_command("a")).unwrap();
        assert_eq!(sent.lock().unwrap().len(), 3);
    }

    #[test]
    fn concurrent_requests_complete_independently() {
        // "slow" never answers; "fast", sent after it, must not wait for it.
        let (host, _, sent) = silent_host(vec![
            (execute(1, "slow"), vec![]),
            (
                execute(2, "fast"),
                vec![RuntimeMessage::CommandExecuted {
                    id: RequestId(2),
                    result: None,
                }],
            ),
        ]);
        let slow = host.execute_command("slow");
        let fast = host.execute_command("fast");
        match block_on(future::select(Box::pin(slow), Box::pin(fast))) {
            Either::Right((result, slow)) => {
                result.unwrap();
                drop(slow);
            }
            Either::Left((result, _)) => panic!("slow finished first: {result:?}"),
        }
        assert_eq!(
            sent.lock().unwrap().last(),
            Some(&HostMessage::Cancel { id: RequestId(1) }),
            "the abandoned slow request must be cancelled"
        );
    }

    #[test]
    fn dropping_a_request_cancels_it() {
        let (host, _, sent) = silent_host(vec![(execute(1, "slow"), vec![])]);
        assert!(host.execute_command("slow").now_or_never().is_none());
        assert_eq!(
            sent.lock().unwrap().last(),
            Some(&HostMessage::Cancel { id: RequestId(1) })
        );
    }

    #[test]
    fn a_completed_request_is_not_cancelled() {
        let (host, _, sent) = host(vec![(
            execute(1, "a"),
            vec![RuntimeMessage::CommandExecuted {
                id: RequestId(1),
                result: None,
            }],
        )]);
        block_on(host.execute_command("a")).unwrap();
        assert_eq!(*sent.lock().unwrap(), vec![execute(1, "a")]);
    }

    #[test]
    fn unanswered_request_times_out_and_is_cancelled() {
        let (host, _, sent) = silent_host(vec![(execute(1, "slow"), vec![])]);
        host.set_request_timeout(Duration::from_millis(10));
        match block_on(host.execute_command("slow")) {
            Err(HostError::Timeout {
                waiting_for: "command completion",
                after,
            }) => assert_eq!(after, Duration::from_millis(10)),
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert_eq!(
            sent.lock().unwrap().last(),
            Some(&HostMessage::Cancel { id: RequestId(1) })
        );
    }

    #[test]
    fn notifications_still_arrive_before_a_timeout() {
        let (host, mut notifications, _) = silent_host(vec![(
            execute(1, "slow"),
            vec![RuntimeMessage::ShowInformationMessage {
                message: "working".into(),
            }],
        )]);
        host.set_request_timeout(Duration::from_millis(50));
        assert!(matches!(
            block_on(host.execute_command("slow")),
            Err(HostError::Timeout { .. })
        ));
        // Only responses order notifications; after a timeout, wait for it.
        assert_eq!(
            next_within(&mut notifications),
            Some(Notification::ShowMessage {
                severity: MessageSeverity::Information,
                message: "working".into()
            })
        );
    }

    #[test]
    fn runtime_exit_fails_pending_and_later_requests() {
        let (host, _, _) = host(vec![(HostMessage::Activate { id: RequestId(1) }, vec![])]);
        assert!(matches!(
            block_on(host.activate()),
            Err(HostError::RuntimeExited {
                waiting_for: "activation"
            })
        ));
        assert!(matches!(
            block_on(host.execute_command("a")),
            Err(HostError::RuntimeExited { .. })
        ));
    }

    #[test]
    fn host_and_request_futures_can_move_across_threads() {
        fn send_sync<T: Send + Sync>() {}
        fn send<T: Send>(_: &T) {}
        send_sync::<ExtensionHost>();
        let (host, notifications, _) = silent_host(vec![]);
        send(&host.execute_command("a"));
        send(&notifications);
    }

    #[test]
    fn a_runtime_that_cannot_receive_is_reported_as_exited() {
        let (host, _, sent) = scripted_host_with(vec![], true, true);
        assert!(matches!(
            block_on(host.execute_command("a")),
            Err(HostError::RuntimeExited {
                waiting_for: "command completion"
            })
        ));
        assert!(sent.lock().unwrap().is_empty(), "nothing to cancel");
    }

    #[test]
    fn a_broken_stream_is_reported_before_notifications_end() {
        let session = RuntimeSession::from_transport(RuntimeKind::Node, Box::new(BrokenStream));
        let (host, mut notifications) = ExtensionHost::with_session(session);
        match next_within(&mut notifications) {
            Some(Notification::RuntimeError(message)) => {
                assert!(message.contains("connection reset"), "{message}")
            }
            other => panic!("expected a runtime error, got {other:?}"),
        }
        assert_eq!(next_within(&mut notifications), None);
        assert!(matches!(
            block_on(host.activate()),
            Err(HostError::RuntimeExited { .. })
        ));
    }

    #[test]
    fn shutdown_ends_notifications_even_if_the_runtime_never_closes() {
        // A remote runtime does not close the channel for us.
        let (host, mut notifications, sent) = silent_host(vec![]);
        assert_eq!(block_on(host.shutdown()).unwrap(), None);
        assert_eq!(next_within(&mut notifications), None);
        assert_eq!(*sent.lock().unwrap(), vec![HostMessage::Shutdown]);
    }

    #[test]
    fn dropping_the_host_ends_notifications_even_if_the_runtime_never_closes() {
        let (host, mut notifications, _) = silent_host(vec![]);
        drop(host);
        assert_eq!(next_within(&mut notifications), None);
    }

    #[test]
    fn a_shared_host_can_be_shut_down_and_then_refuses_requests() {
        let (host, _, _) = silent_host(vec![]);
        let host = Arc::new(host);
        block_on(host.shutdown()).unwrap();
        assert!(matches!(
            block_on(host.execute_command("a")),
            Err(HostError::RuntimeExited { .. })
        ));
        assert!(matches!(block_on(host.shutdown()), Ok(None)), "idempotent");
        assert_eq!(host.pid(), None);
    }
}
