//! The server: LSP messages in, extension host calls out.

use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::executor::block_on;
use futures::StreamExt as _;
use native_osscode_api::decoration::{Decoration, DecorationHost, DecorationStyle};
use native_osscode_api::languages::LanguageConfiguration;
use native_osscode_api::status::{Progress, StatusHost, StatusItem};
use native_osscode_api::testing::{Test, TestController, TestEvent, TestingHost};
use native_osscode_api::tree::{TreeEvent, TreeHost, TreeItem, TreeReveal, TreeView};
use native_osscode_api::webview::{Webview, WebviewHost};
use native_osscode_api::workspace::language::{
    CompletionItem, Diagnostic, FormattingOptions, ProviderKind,
};
use native_osscode_api::workspace::store::{ContentChange, WorkspaceFolder};
use native_osscode_api::workspace::{
    DocumentEvent, DocumentStore, TextDocument, Uri, WorkspaceEdit,
};
use native_osscode_api::{
    Answer, Ask, CommandHost, EditOutcome, EditorHost, LanguageHost, MessageSeverity, PromptHost,
    SelectionChangeKind, WindowHost, WorkspaceHost,
};
use native_osscode_core::{ExtensionHost, HostError, HostReply};
use native_osscode_manifest::{ActivationEvent, Manifest};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::{
    DenoRuntime, ExtensionRuntime, NodeRuntime, Permissions, RuntimeKind, Storage,
};
use serde_json::{json, Value};

use crate::convert;
use crate::debug;
use crate::framing::read_message;
use crate::hub::{lock, Hosted, Hub, Output, SessionHandle};
use crate::permissions::{may_apply, PermissionRules};
use crate::status;
use crate::testing;
use crate::trees::{self, TreeMenu};

/// Requests answered at the same time; more are told the server is busy.
const MAX_IN_FLIGHT: usize = 16;
/// Messages waiting for the worker.
const MAX_QUEUED: usize = 4096;

/// JSON-RPC error codes.
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const SERVER_BUSY: i64 = -32001;
const SERVER_NOT_INITIALIZED: i64 = -32002;
const CONTENT_MODIFIED: i64 = -32801;
const REQUEST_FAILED: i64 = -32803;

type Failure = (i64, String);

pub struct ServerConfig {
    /// What runs the extensions: Node, or Deno.
    pub runtime: RuntimeKind,
    /// The script of that runtime (`runtimes/node/host.js` or
    /// `runtimes/deno/host.js` of the host).
    pub runtime_script: PathBuf,
    /// Extension folders (each with its `package.json`). Those without code
    /// have no language features to offer and are skipped.
    pub extensions: Vec<PathBuf>,
    /// Whether the person trusts the workspace (`vscode.workspace.isTrusted`).
    /// Say `false` for a folder they did not create or vet, such as a freshly
    /// cloned repository: extensions then refuse to run what it configures.
    pub workspace_trusted: bool,
    /// Where the extensions keep their state and files.
    pub storage: Storage,
    /// What each extension may do: everything, by default. One whose limits
    /// the runtime cannot enforce is not started.
    pub permissions: PermissionRules,
}

/// What one extension's runtime does in the editor, as a standalone server
/// says it: into the hub.
struct HubEditor {
    extension: String,
    hub: Arc<Hub>,
    /// Where a question's answer goes, once the person gave it.
    host: std::sync::Weak<ExtensionHost>,
    /// What it may do; `None` for everything.
    permissions: Option<Permissions>,
}

impl PromptHost for HubEditor {
    /// The person is asked through the client (`osscode/ask`), on a thread of
    /// its own: the extension goes on running while they decide, and the
    /// answer is handed over when it comes.
    fn ask(&self, ask_id: u64, ask: &Ask) -> Option<Answer> {
        // A message without buttons is only a notification: it asks nothing.
        if let Ask::Message {
            severity,
            message,
            items,
            ..
        } = ask
        {
            if items.is_empty() {
                self.show_message(*severity, message);
                return Some(ask.dismissed());
            }
        }
        if *ask == Ask::Commands {
            return Some(Answer::Commands(self.hub.commands()));
        }
        if let Ask::StartDebugging {
            configuration,
            folder,
            parent,
            no_debug,
        } = ask
        {
            let (hub, extension, host) =
                (self.hub.clone(), self.extension.clone(), self.host.clone());
            let (configuration, folder) = (configuration.clone(), folder.clone());
            let (parent, no_debug) = (parent.clone(), *no_debug);
            std::thread::spawn(move || {
                let done = hub.ask_to_debug(
                    &extension,
                    &configuration,
                    folder.as_ref(),
                    parent.as_deref(),
                    no_debug,
                );
                if let Some(host) = host.upgrade() {
                    host.answer(ask_id, Answer::Done(done));
                }
            });
            return None;
        }
        // Another extension's command needs no client.
        let runs_command = matches!(ask, Ask::ExecuteCommand { .. });
        if !runs_command && !self.hub.can_ask() {
            return Some(ask.dismissed());
        }
        let (hub, extension, host, ask) = (
            self.hub.clone(),
            self.extension.clone(),
            self.host.clone(),
            ask.clone(),
        );
        std::thread::spawn(move || {
            if let Ask::ExecuteCommand { command, arguments } = &ask {
                let result = block_on(hub.execute_command(Some(&extension), command, arguments));
                let answer = match result {
                    // Not an extension's: the client's, if it has it.
                    Ok(None) => None,
                    Ok(Some(value)) => Some(Answer::Text(Some(value.to_string()))),
                    Err(HostError::Runtime(message)) => Some(Answer::Failed(message)),
                    Err(error) => Some(Answer::Failed(error.to_string())),
                };
                if let Some(answer) = answer {
                    if let Some(host) = host.upgrade() {
                        host.answer(ask_id, answer);
                    }
                    return;
                }
            }
            let answer = hub.ask(&extension, &ask).unwrap_or_else(|| {
                // Could not be put to the person: a message is still shown.
                if let Ask::Message {
                    severity, message, ..
                } = &ask
                {
                    hub.broadcast(
                        "window/showMessage",
                        &message_json(&extension, *severity, message),
                    );
                }
                ask.dismissed()
            });
            if let Some(host) = host.upgrade() {
                host.answer(ask_id, answer);
            }
        });
        None
    }

    fn shows_messages(&self) -> bool {
        self.hub.can_ask()
    }
}

impl CommandHost for HubEditor {
    fn register_command(&self, command: &str) {
        self.hub.register_command(&self.extension, command);
    }

    fn set_context(&self, key: &str, value: Option<&Value>) {
        self.hub.set_context(&self.extension, key, value);
    }
}

/// `window/showMessage`'s params for a message of `extension`.
fn message_json(extension: &str, severity: MessageSeverity, message: &str) -> Value {
    let kind = match severity {
        MessageSeverity::Error => 1,
        MessageSeverity::Warning => 2,
        MessageSeverity::Information => 3,
    };
    json!({ "type": kind, "message": format!("{extension}: {message}") })
}

impl WindowHost for HubEditor {
    fn show_message(&self, severity: MessageSeverity, message: &str) {
        self.hub.broadcast(
            "window/showMessage",
            &message_json(&self.extension, severity, message),
        );
    }

    fn append_output(&self, channel: &str, text: &str) {
        self.hub.broadcast(
            "window/logMessage",
            &json!({ "type": 4, "message": format!("[{} / {channel}] {text}", self.extension) }),
        );
    }
}

impl LanguageHost for HubEditor {
    fn set_diagnostics(&self, collection: &str, uri: &Uri, diagnostics: &[Diagnostic]) {
        self.hub
            .set_diagnostics(&self.extension, collection, uri, diagnostics);
    }

    fn clear_diagnostics(&self, collection: &str, uri: Option<&Uri>) {
        self.hub.clear_diagnostics(&self.extension, collection, uri);
    }

    fn set_language_configuration(
        &self,
        key: &str,
        language: &str,
        configuration: Option<&LanguageConfiguration>,
    ) {
        self.hub
            .set_language_configuration(&self.extension, key, language, configuration);
    }
}

impl DecorationHost for HubEditor {
    fn create_decoration_type(&self, key: &str, style: &DecorationStyle) {
        self.hub.create_decoration_type(&self.extension, key, style);
    }

    fn remove_decoration_type(&self, key: &str) {
        self.hub.remove_decoration_type(&self.extension, key);
    }

    fn set_decorations(&self, key: &str, uri: &Uri, decorations: &[Decoration]) {
        self.hub
            .set_decorations(&self.extension, key, uri, decorations);
    }
}

impl WebviewHost for HubEditor {
    fn set_webview(&self, key: &str, webview: Option<&Webview>) {
        self.hub.set_webview(&self.extension, key, webview);
    }

    fn set_webview_html(&self, key: &str, html: &str) {
        self.hub.set_webview_html(&self.extension, key, html);
    }

    fn post_to_webview(&self, key: &str, message: &str) {
        self.hub.post_to_webview(&self.extension, key, message);
    }

    fn reveal_webview(&self, key: &str, preserve_focus: bool) {
        self.hub
            .reveal_webview(&self.extension, key, preserve_focus);
    }
}

impl TestingHost for HubEditor {
    fn set_test_controller(&self, controller: &str, state: Option<&TestController>) {
        self.hub
            .set_test_controller(&self.extension, controller, state);
    }
    fn change_tests(&self, controller: &str, tests: &[Test], removed: &[String]) {
        self.hub
            .change_tests(&self.extension, controller, tests, removed);
    }
    fn test_run(&self, controller: &str, run: &str, event: &TestEvent) {
        self.hub.test_run(&self.extension, controller, run, event);
    }
    fn outdate_tests(&self, controller: &str, tests: Option<&[String]>) {
        self.hub.outdate_tests(&self.extension, controller, tests);
    }
}

impl StatusHost for HubEditor {
    fn set_status_item(&self, key: &str, item: Option<&StatusItem>) {
        self.hub.set_status_item(&self.extension, key, item);
    }

    fn progress(&self, key: &str, progress: &Progress) {
        self.hub.progress(&self.extension, key, progress);
    }
}

impl TreeHost for HubEditor {
    fn update_tree_view(&self, view: &str, state: &TreeView) {
        self.hub.update_tree_view(&self.extension, view, state);
    }

    fn remove_tree_view(&self, view: &str) {
        self.hub.remove_tree_view(&self.extension, view);
    }

    fn tree_changed(&self, view: &str, items: Option<&[TreeItem]>) {
        self.hub.tree_changed(&self.extension, view, items);
    }

    fn reveal_tree_item(&self, view: &str, reveal: &TreeReveal) {
        self.hub.reveal_tree_item(&self.extension, view, reveal);
    }
}

impl WorkspaceHost for HubEditor {
    fn apply_edit(&self, edit: &WorkspaceEdit) -> EditOutcome {
        if let Some(permissions) = &self.permissions {
            if !may_apply(permissions, edit) {
                eprintln!(
                    "native-osscode-lsp: {} may not make the edit it asks for",
                    self.extension
                );
                return EditOutcome::refused();
            }
        }
        self.hub.apply_edit(edit)
    }
}

impl EditorHost for HubEditor {
    fn workspace(&self) -> &dyn WorkspaceHost {
        self
    }
    fn commands(&self) -> &dyn CommandHost {
        self
    }
    fn window(&self) -> &dyn WindowHost {
        self
    }
    fn languages(&self) -> &dyn LanguageHost {
        self
    }
    fn decorations(&self) -> &dyn DecorationHost {
        self
    }
    fn trees(&self) -> &dyn TreeHost {
        self
    }
    fn status(&self) -> &dyn StatusHost {
        self
    }
    fn testing(&self) -> &dyn TestingHost {
        self
    }
    fn webviews(&self) -> &dyn WebviewHost {
        self
    }
    fn prompts(&self) -> &dyn PromptHost {
        self
    }
}

/// The runtime of an extension that may do `permissions`.
fn runtime(config: &ServerConfig, permissions: Option<&Permissions>) -> Box<dyn ExtensionRuntime> {
    let script = config.runtime_script.clone();
    let storage = config.storage.clone();
    if config.runtime == RuntimeKind::Deno {
        let runtime = DenoRuntime::new(script).with_storage(storage);
        return Box::new(match permissions {
            Some(permissions) => runtime.with_permissions(permissions.clone()),
            None => runtime,
        });
    }
    let runtime = NodeRuntime::new(script).with_storage(storage);
    Box::new(match permissions {
        Some(permissions) => runtime.with_permissions(permissions.clone()),
        None => runtime,
    })
}

/// A server that runs the extensions itself, for one client at a time.
pub struct Server {
    hub: Arc<Hub>,
}

impl Server {
    /// Starts the extensions' runtimes.
    pub fn launch(config: &ServerConfig) -> Self {
        let hub = Hub::new();
        hub.set_workspace_trusted(config.workspace_trusted);
        for directory in &config.extensions {
            let manifest = match Manifest::load(directory) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!("native-osscode-lsp: {}: {error}", directory.display());
                    continue;
                }
            };
            if !manifest.has_code() {
                continue;
            }
            let permissions = config.permissions.of(manifest.id().as_str());
            let runtime = runtime(config, permissions);
            let launched = ExtensionHost::launch(&*runtime, &NativePlatform, directory);
            let (host, mut notifications) = match launched {
                Ok(launched) => launched,
                Err(error) => {
                    eprintln!(
                        "native-osscode-lsp: cannot start {}: {error}",
                        manifest.id()
                    );
                    continue;
                }
            };
            // Before anything is activated, so no extension sees the wrong
            // answer.
            if let Err(error) = host.set_workspace_trusted(config.workspace_trusted) {
                eprintln!("native-osscode-lsp: {}: {error}", manifest.id());
            }
            let host = Arc::new(host);
            let editor = HubEditor {
                extension: manifest.id().to_string(),
                hub: hub.clone(),
                host: Arc::downgrade(&host),
                permissions: permissions.cloned(),
            };
            let weak = Arc::downgrade(&host);
            std::thread::spawn(move || {
                block_on(async move {
                    while let Some(notification) = notifications.next().await {
                        let reply = notification.apply(&editor);
                        let Some(host) = weak.upgrade() else { break };
                        match reply {
                            Some(HostReply::Edit(reply)) => host.reply_to_edit(reply),
                            Some(HostReply::Answer(reply)) => {
                                host.answer(reply.ask_id, reply.answer)
                            }
                            None => {}
                        }
                    }
                });
            });
            hub.add_host(
                &manifest.id().to_string(),
                host,
                manifest
                    .commands
                    .iter()
                    .map(|command| command.command.clone())
                    // How any client can show the views extensions draw.
                    .chain(
                        manifest
                            .views()
                            .iter()
                            .filter(|view| view.webview)
                            .map(|view| format!("{}.focus", view.id)),
                    )
                    .collect(),
            );
            hub.declare(&manifest.id().to_string(), directory, &manifest);
        }
        Self { hub }
    }

    /// Serves one client until it says `exit` or closes the connection, then
    /// stops the extensions.
    pub fn serve(&self, reader: impl BufRead, writer: Box<dyn Write + Send>) -> io::Result<()> {
        let result = self.hub.serve(reader, writer);
        for hosted in self.hub.hosts() {
            block_on(hosted.host.shutdown()).ok();
        }
        result
    }
}

/// One LSP connection: its documents and its conversation with the client.
pub(crate) struct Session {
    hub: Arc<Hub>,
    handle: Arc<SessionHandle>,
    store: Mutex<DocumentStore>,
    /// Documents whose text the client and this server no longer agree on
    /// (a change that could not be applied); requests for them fail until
    /// the client opens them again.
    out_of_sync: Mutex<HashSet<String>>,
    initialized: AtomicBool,
    /// The client said it draws decorations.
    draws_decorations: AtomicBool,
    /// The client said it shows tree views.
    shows_trees: AtomicBool,
    /// The client said it shows status bar items.
    shows_status: AtomicBool,
    /// The client said it takes language configurations.
    takes_languages: AtomicBool,
    /// The client said it shows webviews itself.
    shows_webviews: AtomicBool,
    /// The client said it shows tests itself.
    shows_tests: AtomicBool,
    /// The client said it debugs.
    debugs: AtomicBool,
    shutting_down: AtomicBool,
    in_flight: AtomicUsize,
    /// What the client sent, in order, for the worker thread: activating an
    /// extension can take seconds, and must not stop this server from reading
    /// (`shutdown`, `initialize`) in the meantime.
    queue: Mutex<Option<mpsc::SyncSender<Task>>>,
    /// The client left: the worker drops what is left in the queue.
    stopping: AtomicBool,
}

/// A message waiting for the worker.
enum Task {
    Notification(String, Value),
    Request(String, Value, Value),
}

/// Gives back the room a request took, however it ended.
struct InFlight<'a>(&'a AtomicUsize);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Session {
    /// Runs one connection to its end.
    pub(crate) fn run(
        hub: &Arc<Hub>,
        mut reader: impl BufRead,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<()> {
        let handle = Arc::new(SessionHandle::new(Arc::new(Output::new(writer))));
        hub.attach(&handle);
        // Bounded: a client that sends faster than the worker works waits.
        let (queue, tasks) = mpsc::sync_channel(MAX_QUEUED);
        let session = Arc::new(Self {
            hub: hub.clone(),
            handle,
            store: Mutex::new(DocumentStore::default()),
            out_of_sync: Mutex::new(HashSet::new()),
            initialized: AtomicBool::new(false),
            draws_decorations: AtomicBool::new(false),
            shows_trees: AtomicBool::new(false),
            shows_status: AtomicBool::new(false),
            takes_languages: AtomicBool::new(false),
            shows_webviews: AtomicBool::new(false),
            shows_tests: AtomicBool::new(false),
            debugs: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            queue: Mutex::new(Some(queue)),
            stopping: AtomicBool::new(false),
        });
        let worker = {
            let session = Arc::clone(&session);
            std::thread::spawn(move || session.work(tasks))
        };
        let result = session.serve_messages(&mut reader);
        // Whoever waits for this client's answer (a question to the person) is
        // told there is none.
        session.handle.close();
        // The worker finishes what it is doing and leaves the rest.
        session.stopping.store(true, Ordering::SeqCst);
        drop(lock(&session.queue).take());
        worker.join().ok();
        session.close_documents();
        session.handle.output.flush();
        result?;
        if session.shutting_down.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(io::Error::other(
                "the client left without asking for a shutdown",
            ))
        }
    }

    /// The client is gone: its documents are closed, for the runtimes too
    /// unless another client has them open.
    fn close_documents(&self) {
        let open: Vec<Uri> = lock(&self.store)
            .documents()
            .map(|document| document.uri().clone())
            .collect();
        for uri in open {
            self.close(&uri);
        }
    }

    fn serve_messages(self: &Arc<Self>, reader: &mut impl BufRead) -> io::Result<()> {
        while let Some(message) = read_message(reader)? {
            let method = message.get("method").and_then(Value::as_str);
            let id = message.get("id").cloned();
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            match (method, id) {
                (Some("exit"), _) => return Ok(()),
                (Some(method), Some(id)) => self.handle_request(method, id, params),
                (Some(method), None) => {
                    self.enqueue(Task::Notification(method.to_string(), params))
                }
                // The client's answer to a request of ours (an edit it was
                // asked to apply). Read here, not by the worker: the worker
                // may be waiting for it.
                (None, Some(id)) => self.handle.answered(&id, message),
                _ => {}
            }
        }
        Ok(())
    }

    fn respond(&self, id: Value, result: Result<Value, Failure>) {
        self.handle.output.send(&match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        });
    }

    fn handle_request(self: &Arc<Self>, method: &str, id: Value, params: Value) {
        if method == "initialize" {
            if self.initialized.swap(true, Ordering::SeqCst) {
                return self.respond(id, Err((INVALID_REQUEST, "already initialized".into())));
            }
            let result = self.initialize(&params);
            return self.respond(id, Ok(result));
        }
        if !self.initialized.load(Ordering::SeqCst) {
            return self.respond(
                id,
                Err((SERVER_NOT_INITIALIZED, "initialize comes first".into())),
            );
        }
        if method == "shutdown" {
            self.shutting_down.store(true, Ordering::SeqCst);
            return self.respond(id, Ok(Value::Null));
        }
        if self.shutting_down.load(Ordering::SeqCst) {
            return self.respond(
                id,
                Err((INVALID_REQUEST, "the server is shutting down".into())),
            );
        }
        self.enqueue(Task::Request(method.to_string(), id, params));
    }

    fn enqueue(&self, task: Task) {
        if let Some(queue) = lock(&self.queue).as_ref() {
            queue.send(task).ok();
        }
    }

    /// Does what the client sent, one message at a time and in order. A
    /// request is started here (with the document as it is at that point in
    /// the conversation) and answered by a thread of its own.
    fn work(self: &Arc<Self>, tasks: mpsc::Receiver<Task>) {
        for task in tasks {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            // A panic in one message must not end the worker: every later
            // request would wait for an answer that never comes.
            let failed_id = match &task {
                Task::Request(_, id, _) => Some(id.clone()),
                Task::Notification(..) => None,
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match task {
                Task::Notification(method, params) => self.handle_notification(&method, &params),
                Task::Request(method, id, params) => self.start_request(&method, id, params),
            }));
            if done.is_err() {
                eprintln!("native-osscode-lsp: a message made the server panic; it is dropped");
                if let Some(id) = failed_id {
                    self.respond(id, Err((INTERNAL_ERROR, "the request panicked".into())));
                }
            }
        }
    }

    fn start_request(self: &Arc<Self>, method: &str, id: Value, params: Value) {
        if self.in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            return self.respond(id, Err((SERVER_BUSY, "too many requests at once".into())));
        }
        let document = self.document(&params);
        let server = Arc::clone(self);
        let method = method.to_string();
        std::thread::spawn(move || {
            let _room = InFlight(&server.in_flight);
            let answered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                block_on(server.request(&method, &params, document))
            }));
            let result =
                answered.unwrap_or_else(|_| Err((INTERNAL_ERROR, "the request panicked".into())));
            server.respond(id, result);
        });
    }

    fn initialize(&self, params: &Value) -> Value {
        self.handle.can_apply_edit.store(
            params["capabilities"]["workspace"]["applyEdit"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        *lock(&self.handle.file_operations) = convert::FileOperations::of(&params["capabilities"]);
        self.handle.can_ask.store(
            params["capabilities"]["experimental"]["osscode"]["asks"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.draws_decorations.store(
            params["capabilities"]["experimental"]["osscode"]["decorations"].as_bool()
                == Some(true),
            Ordering::SeqCst,
        );
        self.shows_trees.store(
            params["capabilities"]["experimental"]["osscode"]["trees"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.shows_status.store(
            params["capabilities"]["experimental"]["osscode"]["status"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.shows_tests.store(
            params["capabilities"]["experimental"]["osscode"]["tests"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.debugs.store(
            params["capabilities"]["experimental"]["osscode"]["debug"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.handle.refreshes_lenses.store(
            params["capabilities"]["workspace"]["codeLens"]["refreshSupport"].as_bool()
                == Some(true),
            Ordering::SeqCst,
        );
        let webviews = &params["capabilities"]["experimental"]["osscode"]["webviews"];
        self.shows_webviews
            .store(webviews.as_bool() == Some(true), Ordering::SeqCst);
        self.handle.lists_webviews.store(
            webviews.as_bool() == Some(true) || webviews == "browser",
            Ordering::SeqCst,
        );
        self.handle.shows_documents.store(
            params["capabilities"]["window"]["showDocument"]["support"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.takes_languages.store(
            params["capabilities"]["experimental"]["osscode"]["languages"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        self.handle.shows_progress.store(
            params["capabilities"]["window"]["workDoneProgress"].as_bool() == Some(true),
            Ordering::SeqCst,
        );
        let mut folders = Vec::new();
        let listed = params.get("workspaceFolders").and_then(Value::as_array);
        for (index, folder) in listed.into_iter().flatten().enumerate() {
            let uri = folder
                .get("uri")
                .and_then(Value::as_str)
                .and_then(|uri| Uri::parse(uri).ok());
            let name = folder.get("name").and_then(Value::as_str).unwrap_or("");
            if let Some(uri) = uri {
                folders.push(WorkspaceFolder {
                    uri,
                    name: name.to_string(),
                    index,
                });
            }
        }
        if folders.is_empty() {
            if let Some(root) = params
                .get("rootUri")
                .and_then(Value::as_str)
                .and_then(|uri| Uri::parse(uri).ok())
            {
                folders.push(WorkspaceFolder {
                    name: String::new(),
                    uri: root,
                    index: 0,
                });
            }
        }
        lock(&self.store).set_folders(
            folders
                .iter()
                .map(|folder| (folder.uri.clone(), folder.name.clone()))
                .collect(),
        );
        self.hub.set_folder_count(folders.len());
        for hosted in &self.hub.hosts() {
            hosted.host.set_workspace_folders(&folders).ok();
        }
        let hosts = self.hub.hosts();
        let commands: Vec<&str> = hosts
            .iter()
            .flat_map(|hosted| &hosted.commands)
            .map(String::as_str)
            .chain(testing::COMMANDS)
            .chain(debug::COMMANDS)
            .collect();
        json!({
            "capabilities": {
                "experimental": { "osscode": { "version": 1, "asks": true, "decorations": true, "active_editor": true, "selections": true, "trees": true, "status": true, "languages": true, "webviews": true, "tests": true, "debug": true } },
                "workspace": { "workspaceFolders": { "supported": true, "changeNotifications": true } },
                "textDocumentSync": { "openClose": true, "change": 2, "save": { "includeText": false } },
                "completionProvider": { "triggerCharacters": [".", ":", "<", "/", "@"], "resolveProvider": true },
                "hoverProvider": true,
                "definitionProvider": true,
                "documentFormattingProvider": true,
                "documentRangeFormattingProvider": true,
                "codeActionProvider": true,
                "declarationProvider": true,
                "implementationProvider": true,
                "typeDefinitionProvider": true,
                "referencesProvider": true,
                "documentHighlightProvider": true,
                "documentSymbolProvider": true,
                "workspaceSymbolProvider": true,
                "foldingRangeProvider": true,
                "selectionRangeProvider": true,
                "documentLinkProvider": { "resolveProvider": false },
                "renameProvider": { "prepareProvider": true },
                "signatureHelpProvider": { "triggerCharacters": ["(", ","], "retriggerCharacters": [","] },
                "codeLensProvider": { "resolveProvider": false },
                "inlayHintProvider": true,
                "executeCommandProvider": { "commands": commands },
            },
            "serverInfo": { "name": "native-osscode-lsp", "version": env!("CARGO_PKG_VERSION") },
        })
    }

    /// `workspace/didChangeWorkspaceFolders`: the extensions see the new
    /// folders, and those that wait for a file in one of the added folders
    /// start.
    fn did_change_folders(&self, params: &Value) {
        let listed = |key: &str| -> Vec<(Uri, String)> {
            params["event"][key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|folder| {
                    let uri = Uri::parse(folder.get("uri")?.as_str()?).ok()?;
                    let name = folder.get("name").and_then(Value::as_str).unwrap_or("");
                    Some((uri, name.to_string()))
                })
                .collect()
        };
        let (added, removed) = (listed("added"), listed("removed"));
        let current: Vec<WorkspaceFolder> = {
            let mut store = lock(&self.store);
            let mut folders: Vec<(Uri, String)> = store
                .folders()
                .iter()
                .filter(|folder| !removed.iter().any(|(uri, _)| *uri == folder.uri))
                .map(|folder| (folder.uri.clone(), folder.name.clone()))
                .collect();
            for each in &added {
                if !folders.iter().any(|(uri, _)| *uri == each.0) {
                    folders.push(each.clone());
                }
            }
            store.set_folders(folders);
            store.folders().to_vec()
        };
        self.hub.set_folder_count(current.len());
        let new: Vec<PathBuf> = added
            .iter()
            .filter(|(uri, _)| uri.scheme() == "file")
            .map(|(uri, _)| PathBuf::from(uri.fs_path(cfg!(windows))))
            .collect();
        let deadline = Instant::now() + Duration::from_secs(3);
        for hosted in &self.hub.hosts() {
            hosted.host.set_workspace_folders(&current).ok();
            if !new.is_empty() {
                block_on(async {
                    let _one_at_a_time = hosted.activation.lock().await;
                    hosted
                        .host
                        .activate_for_workspace_before(&new, deadline)
                        .await
                        .ok();
                });
            }
        }
    }

    fn handle_notification(self: &Arc<Self>, method: &str, params: &Value) {
        match method {
            // Synchronous: what the extensions register at startup must be
            // there when the first document arrives.
            "initialized" => {
                // Before the extensions start and create decoration types.
                if self.draws_decorations.load(Ordering::SeqCst) {
                    self.hub.start_drawing(&self.handle);
                }
                if self.shows_trees.load(Ordering::SeqCst) {
                    self.hub.start_showing_trees(&self.handle);
                }
                if self.shows_status.load(Ordering::SeqCst) {
                    self.hub.start_showing_status(&self.handle);
                }
                if self.shows_webviews.load(Ordering::SeqCst) {
                    self.hub.start_showing_webviews(&self.handle);
                }
                if self.shows_tests.load(Ordering::SeqCst) {
                    self.hub.start_showing_tests(&self.handle);
                }
                if self.debugs.load(Ordering::SeqCst) {
                    self.hub.start_debugging_with(&self.handle);
                }
                if self.takes_languages.load(Ordering::SeqCst) {
                    self.hub.start_telling_languages(&self.handle);
                }
                let folders: Vec<PathBuf> = lock(&self.store)
                    .folders()
                    .iter()
                    .filter(|folder| folder.uri.scheme() == "file")
                    .map(|folder| PathBuf::from(folder.uri.fs_path(cfg!(windows))))
                    .collect();
                // One time limit for every search of the tree, whatever the
                // number of extensions and patterns: this handler holds up
                // the first document.
                let deadline = Instant::now() + Duration::from_secs(3);
                for hosted in &self.hub.hosts() {
                    for event in [ActivationEvent::Startup, ActivationEvent::OnStartupFinished] {
                        block_on(async {
                            let _one_at_a_time = hosted.activation.lock().await;
                            hosted.host.activate_on(&event).await.ok();
                        });
                    }
                    // `workspaceContains:` — the folders the client opened.
                    block_on(async {
                        let _one_at_a_time = hosted.activation.lock().await;
                        hosted
                            .host
                            .activate_for_workspace_before(&folders, deadline)
                            .await
                            .ok();
                    });
                }
                // What the extensions reported before this client came.
                self.hub.publish_all_to(&self.handle);
            }
            "osscode/didChangeActiveEditor" => {
                let active = uri_at(&params["active"]);
                let visible = match params["visible"].as_array() {
                    Some(uris) => uris.iter().filter_map(uri_at).collect(),
                    None => active.iter().cloned().collect(),
                };
                self.hub.set_editors(active, visible);
            }
            "osscode/didChangeSelection" => {
                let selections = convert::selections_from(&params["selections"]);
                if let (Some(uri), Some(selections)) = (uri_at(&params["uri"]), selections) {
                    let kind = match params["kind"].as_str() {
                        Some("keyboard") => Some(SelectionChangeKind::Keyboard),
                        Some("mouse") => Some(SelectionChangeKind::Mouse),
                        Some("command") => Some(SelectionChangeKind::Command),
                        _ => None,
                    };
                    self.hub.set_selections(uri, selections, kind);
                }
            }
            "osscode/testResolve" | "osscode/testRefresh" | "osscode/testCancel" => {
                let text = |key: &str| params[key].as_str();
                let (Some(extension), Some(controller)) = (text("extension"), text("controller"))
                else {
                    return;
                };
                let Some(hosted) = self.hub.host_of(extension) else {
                    return;
                };
                let host = &hosted.host;
                match (method, text("run")) {
                    ("osscode/testResolve", _) => host.resolve_tests(controller, text("test")),
                    ("osscode/testRefresh", _) => host.refresh_tests(controller),
                    (_, Some(run)) => host.cancel_test_run(controller, run),
                    _ => Ok(()),
                }
                .ok();
            }
            "osscode/didChangeWebview" => {
                let text = |key: &str| params[key].as_str().unwrap_or_default();
                if let Some(hosted) = self.hub.host_of(text("extension")) {
                    let key = text("webview");
                    if params["closed"].as_bool() == Some(true) {
                        hosted.host.close_webview(key).ok();
                    } else {
                        let is = |key: &str| params[key].as_bool() == Some(true);
                        hosted
                            .host
                            .set_webview_state(key, is("visible"), is("active"))
                            .ok();
                    }
                }
            }
            "window/workDoneProgress/cancel" => {
                if let Some((extension, key)) = status::read_token(&params["token"]) {
                    if let Some(hosted) = self.hub.host_of(extension) {
                        match testing::run_of_progress(key) {
                            Some((controller, run)) => {
                                hosted.host.cancel_test_run(controller, run).ok();
                            }
                            None => {
                                hosted.host.cancel_progress(key).ok();
                            }
                        }
                    }
                }
            }
            "osscode/didChangeTree" => {
                let (Ok((hosted, view)), Some(event)) =
                    (self.tree_of(params), trees::event_from(&params["event"]))
                else {
                    return;
                };
                // Showing a view starts its extension, as in VS Code.
                if event == (TreeEvent::Visible { visible: true }) {
                    block_on(activate_view(&hosted, &view));
                }
                hosted.host.notify_tree(&view, &event).ok();
            }
            "textDocument/didOpen" => self.did_open(params),
            "textDocument/didChange" => self.did_change(params),
            "textDocument/didSave" => {
                if let Some(uri) = uri_of(params) {
                    let saved = lock(&self.store).save(&uri);
                    saved.iter().for_each(|event| self.forward(event));
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = uri_of(params) {
                    self.close(&uri);
                }
            }
            "workspace/didChangeWorkspaceFolders" => self.did_change_folders(params),
            "workspace/didChangeConfiguration" => {
                if let Some(settings) = params.get("settings") {
                    self.hub.set_settings(settings);
                    for hosted in &self.hub.hosts() {
                        hosted.host.set_configuration(settings.clone()).ok();
                    }
                }
            }
            _ => {}
        }
    }

    /// Closes `uri` here; the runtimes hear of it unless another client still
    /// has the document open.
    fn close(&self, uri: &Uri) {
        let closed = lock(&self.store).close(uri);
        self.handle.client_uris.forget(uri);
        if let Ok(event) = closed {
            if self.hub.document_closed(uri) {
                self.forward(&event);
                self.hub.forget_editor(uri);
            }
        }
        lock(&self.out_of_sync).remove(&uri.to_string());
    }

    fn forward(&self, event: &DocumentEvent) {
        for hosted in &self.hub.hosts() {
            hosted.host.notify_document(event).ok();
        }
    }

    fn did_open(&self, params: &Value) {
        let document = &params["textDocument"];
        let (Some(uri), Some(language), Some(text)) = (
            document
                .get("uri")
                .and_then(Value::as_str)
                .and_then(|uri| Uri::parse(uri).ok()),
            document.get("languageId").and_then(Value::as_str),
            document.get("text").and_then(Value::as_str),
        ) else {
            return;
        };
        // The extensions that handle the language must be up, and listening,
        // before they hear about the document.
        let event = ActivationEvent::OnLanguage(language.to_string());
        for hosted in &self.hub.hosts() {
            block_on(async {
                let _one_at_a_time = hosted.activation.lock().await;
                hosted.host.activate_on(&event).await.ok();
            });
        }
        let written = document["uri"].as_str().unwrap_or_default();
        self.handle.client_uris.remember(&uri, written);
        lock(&self.out_of_sync).remove(&uri.to_string());
        // Opening a document that is already open starts it over.
        let was_open = lock(&self.store).get(&uri).is_some();
        let new_to_runtimes = if was_open {
            let reopened = lock(&self.store).close(&uri);
            reopened.iter().for_each(|event| self.forward(event));
            self.hub.forget_editor(&uri);
            true
        } else {
            self.hub.document_opened(&uri, language, 1, text)
        };
        let opened = lock(&self.store).open(uri.clone(), language, text.to_string());
        if was_open {
            // Started over: the hub's copy follows.
            self.hub.document_changed(&uri, 1, text);
        }
        match opened {
            Ok(event) => self.forward(&event),
            Err(error) => eprintln!("native-osscode-lsp: didOpen: {error:?}"),
        }
        if new_to_runtimes {
            self.hub.tell_editor_of(&uri);
        }
        self.hub.tell_decorations_of(&self.handle, &uri);
    }

    fn did_change(&self, params: &Value) {
        let Some(uri) = uri_of(params) else { return };
        let Some(raw) = params.get("contentChanges").and_then(Value::as_array) else {
            return self.desync(&uri, "contentChanges is missing");
        };
        // All the changes or none: a change left out would make the text
        // differ from the client's, and a malformed range must not turn into
        // "replace everything".
        let mut changes = Vec::with_capacity(raw.len());
        for change in raw {
            let range = match change.get("range") {
                None | Some(Value::Null) => None,
                Some(range) => match convert::range_from(range) {
                    Some(range) => Some(range),
                    None => return self.desync(&uri, "a change has a malformed range"),
                },
            };
            let Some(text) = change.get("text").and_then(Value::as_str) else {
                return self.desync(&uri, "a change has no text");
            };
            changes.push(ContentChange {
                range,
                text: text.to_string(),
            });
        }
        let changed = lock(&self.store).change(&uri, &changes);
        if let Ok(DocumentEvent::Change { version, .. }) = &changed {
            let text = lock(&self.store)
                .get(&uri)
                .map(|document| document.text().to_string());
            if let Some(text) = text {
                self.hub.document_changed(&uri, *version, &text);
            }
        }
        match changed {
            Ok(event) => self.forward(&event),
            Err(error) => eprintln!("native-osscode-lsp: didChange: {error:?}"),
        }
    }

    fn desync(&self, uri: &Uri, why: &str) {
        eprintln!("native-osscode-lsp: {uri}: {why}; the document is not trusted until it is opened again");
        lock(&self.out_of_sync).insert(uri.to_string());
    }

    fn document(&self, params: &Value) -> Result<TextDocument, Failure> {
        let uri =
            uri_of(params).ok_or((INVALID_PARAMS, "textDocument.uri is missing".to_string()))?;
        if lock(&self.out_of_sync).contains(&uri.to_string()) {
            return Err((
                INVALID_PARAMS,
                format!("{uri} is out of sync with the client; open it again"),
            ));
        }
        lock(&self.store)
            .get(&uri)
            .cloned()
            .ok_or((INVALID_PARAMS, format!("{uri} is not open")))
    }

    /// The answer, unless the document changed while it was computed: the
    /// edits or positions would then be against text the client no longer
    /// has.
    async fn request(
        &self,
        method: &str,
        params: &Value,
        document: Result<TextDocument, Failure>,
    ) -> Result<Value, Failure> {
        let answer = self.answer(method, params, &document).await?;
        if let (Ok(before), Some(uri)) = (&document, uri_of(params)) {
            let now = lock(&self.store).get(&uri).map(TextDocument::version);
            if now != Some(before.version()) {
                return Err((CONTENT_MODIFIED, "the document changed meanwhile".into()));
            }
        }
        Ok(answer)
    }

    /// The extension and the view a message is about.
    fn tree_of(&self, params: &Value) -> Result<(Arc<Hosted>, String), Failure> {
        let text = |key: &str| {
            params[key]
                .as_str()
                .ok_or((INVALID_PARAMS, format!("{key} is missing")))
        };
        let (extension, view) = (text("extension")?, text("view")?);
        let hosted = self
            .hub
            .host_of(extension)
            .ok_or((INVALID_PARAMS, format!("{extension} is not running")))?;
        Ok((hosted, view.to_string()))
    }

    async fn answer(
        &self,
        method: &str,
        params: &Value,
        document: &Result<TextDocument, Failure>,
    ) -> Result<Value, Failure> {
        let internal = |error: &dyn std::fmt::Display| (INTERNAL_ERROR, error.to_string());
        match method {
            "textDocument/formatting" | "textDocument/rangeFormatting" => {
                let document = document.clone()?;
                let tab_size = params["options"]["tabSize"]
                    .as_u64()
                    .unwrap_or(4)
                    .clamp(1, 64);
                let options = FormattingOptions {
                    tab_size: u32::try_from(tab_size).unwrap_or(4),
                    insert_spaces: params["options"]["insertSpaces"].as_bool().unwrap_or(true),
                };
                let range = if method == "textDocument/rangeFormatting" {
                    let range = params.get("range").and_then(convert::range_from);
                    Some(
                        range
                            .ok_or((INVALID_PARAMS, "range is missing or malformed".to_string()))?,
                    )
                } else {
                    None
                };
                let kind = if range.is_some() {
                    ProviderKind::RangeFormatting
                } else {
                    ProviderKind::Formatting
                };
                for hosted in &self.hub.hosts() {
                    if !hosted.host.has_provider(kind, &document) {
                        continue;
                    }
                    let edits = match range {
                        Some(range) => {
                            hosted
                                .host
                                .provide_range_formatting(&document, range, options)
                                .await
                        }
                        None => hosted.host.provide_formatting(&document, options).await,
                    }
                    .map_err(|error| internal(&error))?;
                    if let Some(edits) = edits {
                        return Ok(convert::text_edits_json(&edits));
                    }
                }
                Ok(Value::Null)
            }
            "textDocument/hover" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let mut hovers = Vec::new();
                for hosted in &self.hub.hosts() {
                    if hosted.host.has_provider(ProviderKind::Hover, &document) {
                        match hosted.host.provide_hover(&document, position).await {
                            Ok(found) => hovers.extend(found),
                            Err(error) => {
                                eprintln!("native-osscode-lsp: {}: hover: {error}", hosted.id)
                            }
                        }
                    }
                }
                Ok(convert::hover_json(&hovers))
            }
            "textDocument/completion" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let trigger = params["context"]["triggerCharacter"].as_str();
                let mut incomplete = false;
                let mut items: Vec<Value> = Vec::new();
                for hosted in &self.hub.hosts() {
                    if hosted
                        .host
                        .has_provider(ProviderKind::Completion, &document)
                    {
                        match hosted
                            .host
                            .provide_completion(&document, position, trigger)
                            .await
                        {
                            Ok(list) => {
                                let mut json = convert::completion_json(&list);
                                incomplete |= json["isIncomplete"].as_bool().unwrap_or(false);
                                if let Some(found) = json["items"].as_array_mut() {
                                    for item in found.iter_mut() {
                                        if let Some(data) = item.get_mut("data") {
                                            data["h"] = json!(hosted.id);
                                        }
                                    }
                                    items.append(found);
                                }
                            }
                            Err(error) => {
                                eprintln!("native-osscode-lsp: {}: completion: {error}", hosted.id)
                            }
                        }
                    }
                }
                incomplete |= items.len() > convert::MAX_COMPLETION_ITEMS;
                items.truncate(convert::MAX_COMPLETION_ITEMS);
                Ok(json!({ "isIncomplete": incomplete, "items": items }))
            }
            "completionItem/resolve" => {
                // Whatever goes wrong, the client keeps the item it had.
                let Some((extension, provider, token)) = convert::completion_handle(params) else {
                    return Ok(params.clone());
                };
                let Some(hosted) = self.hub.hosts().into_iter().find(|h| h.id == extension) else {
                    return Ok(params.clone());
                };
                let item = CompletionItem {
                    label: params["label"].as_str().unwrap_or_default().to_string(),
                    resolve: Some((provider, token)),
                    ..Default::default()
                };
                match hosted.host.resolve_completion(&item).await {
                    Ok(resolved) => Ok(convert::merge_resolved_completion(params, &resolved)),
                    Err(error) => {
                        eprintln!(
                            "native-osscode-lsp: {}: completion resolve: {error}",
                            hosted.id
                        );
                        Ok(params.clone())
                    }
                }
            }
            "textDocument/definition" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let mut locations = Vec::new();
                for hosted in &self.hub.hosts() {
                    if hosted
                        .host
                        .has_provider(ProviderKind::Definition, &document)
                    {
                        match hosted.host.provide_definition(&document, position).await {
                            Ok(found) => locations.extend(found),
                            Err(error) => {
                                eprintln!("native-osscode-lsp: {}: definition: {error}", hosted.id)
                            }
                        }
                    }
                }
                Ok(if locations.is_empty() {
                    Value::Null
                } else {
                    convert::locations_json(&locations, &|uri| self.handle.client_uris.text(uri))
                })
            }
            "textDocument/codeAction" => {
                let document = document.clone()?;
                let range = params
                    .get("range")
                    .and_then(convert::range_from)
                    .ok_or((INVALID_PARAMS, "range is missing".to_string()))?;
                let only: Vec<String> = params["context"]["only"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|kind| kind.as_str().map(str::to_string))
                    .collect();
                let only: Vec<&str> = only.iter().map(String::as_str).collect();
                let mut actions = Vec::new();
                for hosted in &self.hub.hosts() {
                    if hosted
                        .host
                        .has_provider(ProviderKind::CodeActions, &document)
                    {
                        match hosted
                            .host
                            .provide_code_actions(&document, range, &only)
                            .await
                        {
                            Ok(found) => actions.extend(found),
                            Err(error) => eprintln!(
                                "native-osscode-lsp: {}: code actions: {error}",
                                hosted.id
                            ),
                        }
                    }
                }
                let uri_text = |uri: &Uri| self.handle.client_uris.text(uri);
                let supported = *lock(&self.handle.file_operations);
                Ok(Value::Array(
                    actions
                        .iter()
                        .filter_map(|action| {
                            convert::code_action_json(action, supported, &uri_text)
                        })
                        .collect(),
                ))
            }
            "textDocument/declaration"
            | "textDocument/implementation"
            | "textDocument/typeDefinition"
            | "textDocument/references" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let include = params["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(false);
                let mut locations = Vec::new();
                for hosted in &self.hub.hosts() {
                    let found = match method {
                        "textDocument/declaration" => {
                            hosted.host.provide_declaration(&document, position).await
                        }
                        "textDocument/implementation" => {
                            hosted
                                .host
                                .provide_implementation(&document, position)
                                .await
                        }
                        "textDocument/typeDefinition" => {
                            hosted
                                .host
                                .provide_type_definition(&document, position)
                                .await
                        }
                        _ => {
                            hosted
                                .host
                                .provide_references(&document, position, include)
                                .await
                        }
                    };
                    match found {
                        Ok(found) => locations.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: {method}: {error}", hosted.id)
                        }
                    }
                }
                Ok(if locations.is_empty() {
                    Value::Null
                } else {
                    convert::locations_json(&locations, &|uri| self.handle.client_uris.text(uri))
                })
            }
            "textDocument/documentHighlight" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let mut highlights = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted
                        .host
                        .provide_document_highlights(&document, position)
                        .await
                    {
                        Ok(found) => highlights.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: highlights: {error}", hosted.id)
                        }
                    }
                }
                Ok(convert::highlights_json(&highlights))
            }
            "textDocument/documentSymbol" => {
                let document = document.clone()?;
                let mut symbols = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted.host.provide_document_symbols(&document).await {
                        Ok(found) => symbols.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: symbols: {error}", hosted.id)
                        }
                    }
                }
                Ok(convert::document_symbols_json(&symbols))
            }
            "workspace/symbol" => {
                let query = params["query"].as_str().unwrap_or_default();
                let mut symbols = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted.host.provide_workspace_symbols(query).await {
                        Ok(found) => symbols.extend(found),
                        Err(error) => eprintln!(
                            "native-osscode-lsp: {}: workspace symbols: {error}",
                            hosted.id
                        ),
                    }
                }
                Ok(convert::workspace_symbols_json(&symbols, &|uri| {
                    self.handle.client_uris.text(uri)
                }))
            }
            "textDocument/foldingRange" => {
                let document = document.clone()?;
                let mut ranges = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted.host.provide_folding_ranges(&document).await {
                        Ok(found) => ranges.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: folding: {error}", hosted.id)
                        }
                    }
                }
                Ok(convert::folding_ranges_json(&ranges))
            }
            "textDocument/selectionRange" => {
                let document = document.clone()?;
                let listed = params["positions"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice);
                if listed.len() > convert::MAX_SELECTION_POSITIONS {
                    return Err((INVALID_PARAMS, "too many positions".to_string()));
                }
                // One answer per position, in order: a malformed one is an error.
                let mut positions = Vec::with_capacity(listed.len());
                for position in listed {
                    positions.push(
                        convert::position_from(position)
                            .ok_or((INVALID_PARAMS, "a position is malformed".to_string()))?,
                    );
                }
                // For each position, the first host that has ranges for it.
                let mut chains: Vec<Vec<native_osscode_api::workspace::Range>> =
                    vec![Vec::new(); positions.len()];
                for hosted in &self.hub.hosts() {
                    match hosted
                        .host
                        .provide_selection_ranges(&document, &positions)
                        .await
                    {
                        Ok(found) => {
                            for (chain, found) in chains.iter_mut().zip(found) {
                                if chain.is_empty() {
                                    *chain = found;
                                }
                            }
                        }
                        Err(error) => eprintln!(
                            "native-osscode-lsp: {}: selection ranges: {error}",
                            hosted.id
                        ),
                    }
                }
                if chains.iter().all(Vec::is_empty) {
                    return Ok(Value::Null);
                }
                Ok(Value::Array(
                    chains
                        .iter()
                        .zip(&positions)
                        .map(|(chain, position)| convert::selection_range_json(chain, *position))
                        .collect(),
                ))
            }
            "textDocument/documentLink" => {
                let document = document.clone()?;
                let mut links = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted.host.provide_document_links(&document).await {
                        Ok(found) => links.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: links: {error}", hosted.id)
                        }
                    }
                }
                Ok(convert::document_links_json(&links, &|uri| {
                    self.handle.client_uris.text(uri)
                }))
            }
            "textDocument/prepareRename" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                for hosted in &self.hub.hosts() {
                    match hosted.host.prepare_rename(&document, position).await {
                        Ok(Some(prepared)) => return Ok(convert::prepare_rename_json(&prepared)),
                        Ok(None) => {}
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: prepare rename: {error}", hosted.id)
                        }
                    }
                }
                Ok(Value::Null)
            }
            "textDocument/rename" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let new_name = params["newName"]
                    .as_str()
                    .ok_or((INVALID_PARAMS, "newName is missing".to_string()))?;
                for hosted in &self.hub.hosts() {
                    match hosted
                        .host
                        .provide_rename(&document, position, new_name)
                        .await
                    {
                        Ok(Some(edit)) => {
                            let uri_text = |uri: &Uri| self.handle.client_uris.text(uri);
                            let supported = *lock(&self.handle.file_operations);
                            return convert::workspace_edit_json(&edit, supported, &uri_text)
                                .ok_or((REQUEST_FAILED, "the rename also creates, renames or deletes files, which this client does not do".to_string()));
                        }
                        Ok(None) => {}
                        Err(error) => return Err(internal(&error)),
                    }
                }
                Ok(Value::Null)
            }
            "textDocument/signatureHelp" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let trigger = params["context"]["triggerCharacter"].as_str();
                let retrigger = params["context"]["isRetrigger"].as_bool().unwrap_or(false);
                for hosted in &self.hub.hosts() {
                    match hosted
                        .host
                        .provide_signature_help(&document, position, trigger, retrigger)
                        .await
                    {
                        Ok(Some(help)) => return Ok(convert::signature_help_json(&help)),
                        Ok(None) => {}
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: signature help: {error}", hosted.id)
                        }
                    }
                }
                Ok(Value::Null)
            }
            "textDocument/codeLens" => {
                let document = document.clone()?;
                let mut lenses = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted.host.provide_code_lenses(&document).await {
                        Ok(found) => lenses.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: code lenses: {error}", hosted.id)
                        }
                    }
                }
                if !self.shows_tests.load(Ordering::SeqCst) {
                    // An extension may have lenses of its own over its tests.
                    let taken: HashSet<u32> =
                        lenses.iter().map(|lens| lens.range.start.line).collect();
                    let tests = self.hub.test_lenses(document.uri());
                    lenses.extend(
                        tests
                            .into_iter()
                            .filter(|lens| !taken.contains(&lens.range.start.line)),
                    );
                }
                Ok(convert::code_lenses_json(&lenses))
            }
            "textDocument/inlayHint" => {
                let document = document.clone()?;
                let range = params
                    .get("range")
                    .and_then(convert::range_from)
                    .ok_or((INVALID_PARAMS, "range is missing".to_string()))?;
                let mut hints = Vec::new();
                for hosted in &self.hub.hosts() {
                    match hosted.host.provide_inlay_hints(&document, range).await {
                        Ok(found) => hints.extend(found),
                        Err(error) => {
                            eprintln!("native-osscode-lsp: {}: inlay hints: {error}", hosted.id)
                        }
                    }
                }
                Ok(convert::inlay_hints_json(&hints))
            }
            "osscode/statusExecute" => {
                let extension = params["extension"].as_str().unwrap_or_default();
                let hosted = self
                    .hub
                    .host_of(extension)
                    .ok_or((INVALID_PARAMS, format!("{extension} is not running")))?;
                hosted
                    .host
                    .execute_status_item(item_of(params)?)
                    .await
                    .map_err(|error| internal(&error))?;
                Ok(Value::Null)
            }
            "osscode/testRun" => {
                let text = |key: &str| params[key].as_str();
                let keys = |key: &str| -> Option<Vec<String>> {
                    let keys = params[key].as_array()?;
                    Some(
                        keys.iter()
                            .filter_map(|key| key.as_str().map(str::to_string))
                            .collect(),
                    )
                };
                let run = self
                    .hub
                    .run_tests(
                        text("extension").unwrap_or_default(),
                        text("controller").unwrap_or_default(),
                        text("profile"),
                        keys("include"),
                        keys("exclude").unwrap_or_default(),
                    )
                    .ok_or((INVALID_PARAMS, "nothing runs these tests".to_string()))?;
                Ok(json!({ "run": run }))
            }
            "osscode/webviewOpen" => {
                let (hosted, view) = self.tree_of(params)?;
                hosted
                    .open_webview_view(&view)
                    .await
                    .map_err(|error| internal(&error))?;
                Ok(Value::Null)
            }
            "osscode/treeChildren" => {
                let (hosted, view) = self.tree_of(params)?;
                activate_view(&hosted, &view).await;
                let items = hosted
                    .host
                    .tree_children(&view, params["item"].as_str())
                    .await
                    .map_err(|error| internal(&error))?;
                Ok(trees::items_json(&items))
            }
            "osscode/treeItem" => {
                let (hosted, view) = self.tree_of(params)?;
                let item = hosted
                    .host
                    .resolve_tree_item(&view, item_of(params)?)
                    .await
                    .map_err(|error| internal(&error))?;
                Ok(item.as_ref().map_or(Value::Null, trees::item_json))
            }
            "osscode/treeMenu" => {
                let (hosted, view) = self.tree_of(params)?;
                let menu = match params["item"].as_str() {
                    None => TreeMenu::Title,
                    Some(_) => TreeMenu::Item {
                        context: params["context"].as_str(),
                        selected: params["selected"].as_array().map_or(1, Vec::len),
                    },
                };
                Ok(self.hub.tree_menu_json(&hosted.id, &view, menu))
            }
            "osscode/treeExecute" => {
                let (hosted, view) = self.tree_of(params)?;
                let selected = trees::handles(&params["selected"]).unwrap_or_default();
                hosted
                    .host
                    .execute_tree_item(
                        &view,
                        item_of(params)?,
                        params["command"].as_str(),
                        &selected,
                    )
                    .await
                    .map_err(|error| internal(&error))?;
                Ok(Value::Null)
            }
            "workspace/executeCommand" => {
                let command = params["command"]
                    .as_str()
                    .ok_or((INVALID_PARAMS, "command is missing".to_string()))?;
                let arguments = params["arguments"].as_array().cloned().unwrap_or_default();
                if testing::COMMANDS.contains(&command) {
                    return Ok(json!(self.hub.run_test_command(command, &arguments)));
                }
                if debug::COMMANDS.contains(&command) {
                    return self
                        .hub
                        .run_debug_command(command, &arguments)
                        .await
                        .map_err(|error| internal(&error));
                }
                // What the command returned is the request's result.
                self.hub
                    .execute_command(None, command, &arguments)
                    .await
                    .map_err(|error| internal(&error))?
                    .ok_or((INVALID_PARAMS, format!("no extension registered {command}")))
            }
            other => Err((METHOD_NOT_FOUND, format!("{other} is not supported"))),
        }
    }
}

/// The view is shown: its extension starts, if it did not yet.
async fn activate_view(hosted: &Hosted, view: &str) {
    let _one_at_a_time = hosted.activation.lock().await;
    let event = ActivationEvent::OnView(view.to_string());
    hosted.host.activate_on(&event).await.ok();
}

fn item_of(params: &Value) -> Result<&str, Failure> {
    params["item"]
        .as_str()
        .ok_or((INVALID_PARAMS, "item is missing".to_string()))
}

fn uri_of(params: &Value) -> Option<Uri> {
    uri_at(&params["textDocument"]["uri"])
}

fn uri_at(value: &Value) -> Option<Uri> {
    Uri::parse(value.as_str()?).ok()
}

fn position_of(params: &Value) -> Result<native_osscode_api::workspace::Position, Failure> {
    convert::position_from(&params["position"])
        .ok_or((INVALID_PARAMS, "position is missing".to_string()))
}
