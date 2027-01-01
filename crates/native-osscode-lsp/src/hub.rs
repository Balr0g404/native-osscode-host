//! What sessions share: the running extensions, their commands and
//! diagnostics. One [`Hub`] serves any number of LSP connections (an editor
//! starts one language server per language), so the extensions run once.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use native_osscode_api::decoration::{Decoration, DecorationStyle};
use native_osscode_api::languages::LanguageConfiguration;
use native_osscode_api::status::{Progress, StatusItem};
use native_osscode_api::tree::{TreeItem, TreeReveal, TreeView};
use native_osscode_api::workspace::language::Diagnostic;
use native_osscode_api::workspace::{DocumentEvent, Selection, Uri, WorkspaceEdit};
use native_osscode_api::{Answer, Ask, EditOutcome, SelectionChangeKind};
use native_osscode_core::{ExtensionHost, HostError};
use native_osscode_manifest::menus::MenuEntry;
use native_osscode_manifest::{ActivationEvent, Manifest};
use serde_json::{json, Value};

use crate::asks;
use crate::contexts::Contexts;
use crate::convert;
use crate::debug::Debugger;
use crate::decorations::{type_name, Decorations};
use crate::framing::frame;
use crate::server::Session;
use crate::status::{self, StatusItems};
use crate::testing::Tests;
use crate::trees::{self, TreeMenu, Trees};
use crate::webviews::Webviews;

/// Messages waiting for the client to read them; a client further behind is
/// not reading, and the messages are dropped.
const OUTPUT_QUEUE: usize = 4096;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the writer thread is asked to do.
enum Outgoing {
    Bytes(Vec<u8>),
    /// Reports back once everything before it is written.
    Flush(mpsc::Sender<()>),
}

/// Where messages to the client go: a thread of its own writes them, so that
/// a client that does not read cannot block the threads that talk (and hold
/// locks while doing it).
pub(crate) struct Output(mpsc::SyncSender<Outgoing>);

impl Output {
    pub(crate) fn new(mut writer: Box<dyn Write + Send>) -> Self {
        let (sender, receiver) = mpsc::sync_channel(OUTPUT_QUEUE);
        std::thread::spawn(move || {
            for outgoing in receiver {
                match outgoing {
                    Outgoing::Bytes(bytes) => {
                        if writer
                            .write_all(&bytes)
                            .and_then(|()| writer.flush())
                            .is_err()
                        {
                            break;
                        }
                    }
                    Outgoing::Flush(done) => {
                        done.send(()).ok();
                    }
                }
            }
        });
        Self(sender)
    }

    pub(crate) fn send(&self, message: &Value) {
        match frame(message) {
            Ok(bytes) => {
                if self.0.try_send(Outgoing::Bytes(bytes)).is_err() {
                    eprintln!(
                        "native-osscode-lsp: the client is not reading; a message was dropped"
                    );
                }
            }
            Err(error) => eprintln!("native-osscode-lsp: cannot encode a message: {error}"),
        }
    }

    pub(crate) fn notify(&self, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// Waits (a little) until what was sent is written.
    pub(crate) fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.0.send(Outgoing::Flush(done)).is_ok() {
            wait.recv_timeout(Duration::from_secs(5)).ok();
        }
    }
}

/// The text the client used for each open document's uri, by normalized
/// uri: diagnostics and locations must name documents the way the client
/// does, or it finds no document for them.
#[derive(Default)]
pub(crate) struct ClientUris(Mutex<HashMap<String, String>>);

impl ClientUris {
    pub(crate) fn remember(&self, uri: &Uri, written: &str) {
        lock(&self.0).insert(uri.to_string(), written.to_string());
    }

    pub(crate) fn forget(&self, uri: &Uri) {
        lock(&self.0).remove(&uri.to_string());
    }

    pub(crate) fn is_open(&self, normalized: &str) -> bool {
        lock(&self.0).contains_key(normalized)
    }

    pub(crate) fn text(&self, uri: &Uri) -> String {
        let normalized = uri.to_string();
        lock(&self.0)
            .get(&normalized)
            .cloned()
            .unwrap_or(normalized)
    }
}

/// How long an extension waits for the client to apply an edit.
const APPLY_EDIT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a question waits for the person: they may have gone for coffee.
const ASK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Questions waiting for a person at once; more are dismissed.
const MAX_PENDING_ASKS: usize = 8;

/// One connected client, as the hub tells it about diagnostics.
pub(crate) struct SessionHandle {
    pub(crate) output: Arc<Output>,
    pub(crate) client_uris: Arc<ClientUris>,
    /// The client said it applies the edits a server sends it
    /// (`workspace.applyEdit` in its capabilities).
    pub(crate) can_apply_edit: AtomicBool,
    /// The file operations it makes as part of an edit.
    pub(crate) file_operations: Mutex<convert::FileOperations>,
    /// The client said it answers `osscode/ask` (the person's questions).
    pub(crate) can_ask: AtomicBool,
    /// The client said it draws decorations, and knows of those there are:
    /// it is told what changes from now on.
    draws_decorations: AtomicBool,
    /// The client said it shows tree views, and knows of those there are.
    shows_trees: AtomicBool,
    /// The client said it shows status bar items, and knows of those there
    /// are.
    shows_status: AtomicBool,
    /// The client said it shows tests, and knows of those there are.
    pub(crate) shows_tests: AtomicBool,
    /// The client said it debugs, and knows of the debuggers there are.
    pub(crate) debugs: AtomicBool,
    /// The client asks for code lenses again when it is told to
    /// (`workspace.codeLens.refreshSupport`).
    pub(crate) refreshes_lenses: AtomicBool,
    /// The client said it shows webviews itself.
    pub(crate) shows_webviews: AtomicBool,
    /// The client lists the views extensions draw: it shows webviews, or has
    /// them opened in the browser.
    pub(crate) lists_webviews: AtomicBool,
    /// The client said it opens documents (`window/showDocument`).
    pub(crate) shows_documents: AtomicBool,
    /// The client said it takes language configurations, and knows of those
    /// there are.
    takes_languages: AtomicBool,
    /// The client said it shows progress (`window.workDoneProgress`).
    pub(crate) shows_progress: AtomicBool,
    /// The client is gone: nothing is sent to it, and nobody waits for it.
    closed: AtomicBool,
    next_request: AtomicU64,
    /// Requests this server sent and the client has not answered yet.
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
}

impl SessionHandle {
    pub(crate) fn new(output: Arc<Output>) -> Self {
        Self {
            output,
            client_uris: Arc::new(ClientUris::default()),
            can_apply_edit: AtomicBool::new(false),
            file_operations: Mutex::default(),
            can_ask: AtomicBool::new(false),
            draws_decorations: AtomicBool::new(false),
            shows_trees: AtomicBool::new(false),
            shows_status: AtomicBool::new(false),
            shows_tests: AtomicBool::new(false),
            debugs: AtomicBool::new(false),
            refreshes_lenses: AtomicBool::new(false),
            shows_webviews: AtomicBool::new(false),
            lists_webviews: AtomicBool::new(false),
            shows_documents: AtomicBool::new(false),
            takes_languages: AtomicBool::new(false),
            shows_progress: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            next_request: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
        }
    }

    /// Asks the client something and waits for the answer's `result`; `None`
    /// when it fails, says no, or does not answer in time.
    pub(crate) fn request(&self, method: &str, params: Value, timeout: Duration) -> Option<Value> {
        if self.is_closed() {
            return None;
        }
        let number = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = mpsc::channel();
        lock(&self.waiting).insert(number, reply);
        // Closed between the check and the insertion: nobody would drain it.
        if self.is_closed() {
            lock(&self.waiting).remove(&number);
            return None;
        }
        self.output.send(&json!({
            "jsonrpc": "2.0",
            "id": format!("{REQUEST_PREFIX}{number}"),
            "method": method,
            "params": params,
        }));
        let message = answer.recv_timeout(timeout).ok();
        lock(&self.waiting).remove(&number);
        message?.get("result").cloned()
    }

    /// Asks the client something whose answer changes nothing.
    pub(crate) fn request_and_forget(&self, method: &str, params: Value) {
        let number = self.next_request.fetch_add(1, Ordering::Relaxed);
        self.output.send(&json!({
            "jsonrpc": "2.0",
            "id": format!("{REQUEST_PREFIX}{number}"),
            "method": method,
            "params": params,
        }));
    }

    /// The client left: whoever waits for one of its answers is told there is
    /// none, at once, instead of at the end of their timeout.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        for (_, waiting) in lock(&self.waiting).drain() {
            waiting.send(Value::Null).ok();
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// A message with an `id` and no method: the client's answer to a request
    /// of ours, if that is what it is.
    pub(crate) fn answered(&self, id: &Value, message: Value) {
        let number = id
            .as_str()
            .and_then(|id| id.strip_prefix(REQUEST_PREFIX))
            .and_then(|number| number.parse::<u64>().ok());
        if let Some(reply) = number.and_then(|number| lock(&self.waiting).remove(&number)) {
            reply.send(message).ok();
        }
    }
}

/// One of the questions waiting for a person; gives its place back however
/// the wait ends.
struct PendingAsk<'a>(&'a AtomicUsize);

impl<'a> PendingAsk<'a> {
    fn take(count: &'a AtomicUsize) -> Option<Self> {
        if count.fetch_add(1, Ordering::SeqCst) >= MAX_PENDING_ASKS {
            count.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Self(count))
    }
}

impl Drop for PendingAsk<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The ids of the requests this server sends start with this, so that its
/// answers are told from anything else a client might send.
const REQUEST_PREFIX: &str = "osscode-";

/// Language configurations kept at once, all extensions together.
const MAX_LANGUAGES: usize = 1024;

/// An extension's running host.
pub struct Hosted {
    pub(crate) id: String,
    pub(crate) host: Arc<ExtensionHost>,
    /// Activation is one request at a time (see `ExtensionHost::activate_on`).
    pub(crate) activation: futures::lock::Mutex<()>,
    /// `contributes.commands`, advertised to the clients.
    pub(crate) commands: Vec<String>,
}

/// uri → (extension, collection) → diagnostics.
type DiagnosticsByUri = HashMap<String, HashMap<(String, String), Vec<Diagnostic>>>;

/// (extension, key) of the tasks under way → the clients that show them.
type Tasks = HashMap<(String, String), Vec<Weak<SessionHandle>>>;

#[derive(Default)]
pub struct Hub {
    hosts: Mutex<Vec<Arc<Hosted>>>,
    /// command → id of the extension that registered it.
    commands: Mutex<HashMap<String, String>>,
    diagnostics: Mutex<DiagnosticsByUri>,
    decorations: Mutex<Decorations>,
    trees: Mutex<Trees>,
    status: Mutex<StatusItems>,
    pub(crate) webviews: Mutex<Webviews>,
    pub(crate) tests: Mutex<Tests>,
    pub(crate) debuggers: Mutex<Vec<Debugger>>,
    /// The clients will be told to ask for the lenses again.
    pub(crate) refreshing_lenses: AtomicBool,
    /// (extension, key) → what the clients were told of it.
    languages: Mutex<BTreeMap<(String, String), Value>>,
    progress: Mutex<Tasks>,
    /// What the client said last of its editors, for the extensions that
    /// start later.
    editors: Mutex<Editors>,
    sessions: Mutex<Vec<Weak<SessionHandle>>>,
    /// The documents sessions have open, as the runtimes have them: how many
    /// sessions, and the latest text. The runtimes are told a document is
    /// closed when the last session closes it, and an extension that starts
    /// later is told about the open ones.
    open_documents: Mutex<HashMap<String, OpenDocument>>,
    /// Questions a person has not answered yet.
    pending_asks: AtomicUsize,
}

#[derive(Default)]
struct Editors {
    shown: Option<ShownEditors>,
    /// uri → the cursors there, for the open documents and those shown.
    selections: HashMap<String, (Uri, Vec<Selection>)>,
}

impl Editors {
    fn tell(&self, host: &ExtensionHost) {
        for (uri, selections) in self.selections.values() {
            host.set_selections(uri, selections, None).ok();
        }
        if let Some(shown) = &self.shown {
            shown.tell(host);
        }
    }
}

/// The documents in the client's editors.
struct ShownEditors {
    active: Option<Uri>,
    visible: Vec<Uri>,
}

impl ShownEditors {
    fn shows(&self, uri: &Uri) -> bool {
        self.active.as_ref() == Some(uri) || self.visible.contains(uri)
    }

    fn tell(&self, host: &ExtensionHost) {
        // What is visible first: a listener of the active editor's change
        // then reads `visibleTextEditors` as it is.
        host.set_visible_documents(&self.visible).ok();
        host.set_active_document(self.active.as_ref()).ok();
    }
}

struct OpenDocument {
    sessions: usize,
    uri: Uri,
    language_id: String,
    version: i32,
    text: String,
}

impl Hub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// An extension started: its language features are served from now on,
    /// and it is told about the documents that are open.
    pub fn add_host(&self, id: &str, host: Arc<ExtensionHost>, declared_commands: Vec<String>) {
        self.remove_host(id);
        for document in lock(&self.open_documents).values() {
            host.notify_document(&DocumentEvent::Open {
                uri: document.uri.clone(),
                language_id: document.language_id.clone(),
                version: document.version,
                text: document.text.clone(),
            })
            .ok();
        }
        // Held until the host is listed: it misses no change.
        let editors = lock(&self.editors);
        editors.tell(&host);
        lock(&self.hosts).push(Arc::new(Hosted {
            id: id.to_string(),
            host,
            activation: futures::lock::Mutex::new(()),
            commands: declared_commands,
        }));
    }

    /// `host` stopped: like [`Hub::remove_host`], unless `id` has meanwhile
    /// been started again (the newer host stays).
    pub fn remove_host_of(&self, id: &str, host: &Arc<ExtensionHost>) {
        let current = lock(&self.hosts)
            .iter()
            .any(|hosted| hosted.id == id && Arc::ptr_eq(&hosted.host, host));
        if current {
            self.remove_host(id);
        }
    }

    /// An extension stopped: what it registered and reported goes with it.
    pub fn remove_host(&self, id: &str) {
        lock(&self.hosts).retain(|hosted| hosted.id != id);
        lock(&self.commands).retain(|_, owner| owner != id);
        let collections: Vec<String> = lock(&self.diagnostics)
            .values()
            .flat_map(|collections| collections.keys())
            .filter(|(owner, _)| owner == id)
            .map(|(_, collection)| collection.clone())
            .collect();
        for collection in collections {
            self.clear_diagnostics(id, &collection, None);
        }
        let mut decorations = lock(&self.decorations);
        for name in decorations.types_of(id) {
            self.tell_type(decorations.remove_type(&name));
        }
        drop(decorations);
        let mut trees = lock(&self.trees);
        for gone in trees.forget(id) {
            self.tell_trees("osscode/treeView", gone);
        }
        drop(trees);
        let mut items = lock(&self.status);
        for gone in items.forget(id) {
            self.tell_status(gone);
        }
        drop(items);
        let controllers = lock(&self.tests).controllers_of(id);
        for controller in controllers {
            self.forget_tests(id, &controller);
        }
        self.forget_debuggers(id);
        let webviews = lock(&self.webviews).keys_of(id);
        for key in webviews {
            self.close_webview(id, &key);
        }
        let configured: Vec<(String, Value)> = lock(&self.languages)
            .iter()
            .filter(|((owner, _), _)| owner == id)
            .map(|((_, key), told)| (key.clone(), told["language"].clone()))
            .collect();
        for (key, language) in configured {
            let language = language.as_str().unwrap_or_default();
            self.set_language_configuration(id, &key, language, None);
        }
        let running: Vec<String> = lock(&self.progress)
            .keys()
            .filter(|(owner, _)| owner == id)
            .map(|(_, key)| key.clone())
            .collect();
        for key in running {
            self.progress(id, &key, &Progress::End);
        }
    }

    /// The tree views an extension's manifest declares and their menus, and
    /// its debuggers, for
    /// the clients to have them before the extension starts. Call it after
    /// [`Hub::add_host`]. `directory` is the extension's folder.
    pub fn declare(&self, id: &str, directory: &Path, manifest: &Manifest) {
        let mut trees = lock(&self.trees);
        for view in trees.declare(id, directory, manifest) {
            self.tell_trees("osscode/treeView", view);
        }
        drop(trees);
        self.declare_debuggers(id, manifest);
    }

    /// Changes what the conditions of views and menus read.
    fn change_contexts(&self, change: impl FnOnce(&mut Contexts)) {
        let mut trees = lock(&self.trees);
        for view in trees.change(change) {
            self.tell_trees("osscode/treeView", view);
        }
    }

    /// `setContext` of extension `id`; no value: the key is not set.
    pub fn set_context(&self, id: &str, key: &str, value: Option<&Value>) {
        self.change_contexts(|contexts| contexts.set(id, key, value.cloned()));
    }

    /// The editor's settings, for the conditions that read one (`config.`).
    /// An LSP client gives them with `workspace/didChangeConfiguration`.
    pub fn set_settings(&self, settings: &Value) {
        self.change_contexts(|contexts| contexts.set_settings(settings));
    }

    /// How many folders the workspace has.
    pub fn set_folder_count(&self, count: usize) {
        self.change_contexts(|contexts| contexts.set_folders(count));
    }

    /// Whether the person trusts the workspace; they do until told otherwise.
    pub fn set_workspace_trusted(&self, trusted: bool) {
        self.change_contexts(|contexts| contexts.set_trusted(trusted));
    }

    /// What a menu of a tree view of extension `id` shows now.
    pub fn tree_menu(&self, id: &str, view: &str, menu: TreeMenu<'_>) -> Vec<MenuEntry> {
        lock(&self.trees).menu(id, view, menu)
    }

    pub(crate) fn tree_menu_json(&self, id: &str, view: &str, menu: TreeMenu<'_>) -> Value {
        let trees = lock(&self.trees);
        trees.menu_json(id, &trees.menu(id, view, menu))
    }

    /// The ids of the extensions being served.
    pub fn host_ids(&self) -> Vec<String> {
        lock(&self.hosts)
            .iter()
            .map(|hosted| hosted.id.clone())
            .collect()
    }

    pub(crate) fn hosts(&self) -> Vec<Arc<Hosted>> {
        lock(&self.hosts).clone()
    }

    pub fn register_command(&self, id: &str, command: &str) {
        lock(&self.commands).insert(command.to_string(), id.to_string());
    }

    pub(crate) fn host_for_command(&self, command: &str) -> Option<Arc<Hosted>> {
        let owner = lock(&self.commands).get(command).cloned()?;
        lock(&self.hosts)
            .iter()
            .find(|hosted| hosted.id == owner)
            .cloned()
    }

    /// The commands extensions registered.
    pub(crate) fn commands(&self) -> Vec<String> {
        let mut commands: Vec<String> = lock(&self.commands).keys().cloned().collect();
        commands.sort_unstable();
        commands
    }

    /// Runs the command of an extension, which starts if it declared it and
    /// did not yet. `None`: no extension has it. `caller` is the extension
    /// that asks, if one does: its runtime said it has not got the command.
    pub(crate) async fn execute_command(
        &self,
        caller: Option<&str>,
        command: &str,
        arguments: &[Value],
    ) -> Result<Option<Value>, HostError> {
        let others = || {
            let mut hosts = self.hosts();
            hosts.retain(|hosted| Some(hosted.id.as_str()) != caller);
            hosts
        };
        if self.host_for_command(command).is_none() {
            // `<view>.focus`, a command VS Code makes for each view.
            let drawn_by = command
                .strip_suffix(".focus")
                .and_then(|view| Some((view, lock(&self.trees).drawn_by(view)?)));
            if let Some((view, owner)) = drawn_by {
                if let Some(hosted) = self.host_of(&owner) {
                    hosted.open_webview_view(view).await?;
                    return Ok(Some(Value::Null));
                }
            }
            let event = ActivationEvent::OnCommand(command.to_string());
            for hosted in others() {
                // Asked before it is waited for: an extension that is
                // starting may be the one this command is run for.
                if hosted.host.would_activate_on(&event) {
                    let _one_at_a_time = hosted.activation.lock().await;
                    hosted.host.activate_on(&event).await.ok();
                }
            }
        }
        // The extension that registered it; or, when the hub has not heard of
        // the registration yet (the runtime says it before it answers, the hub
        // learns it from a notification that may come a moment later), each
        // extension is asked in turn: the runtime knows its own commands.
        let candidates = match self.host_for_command(command) {
            Some(hosted) => vec![hosted],
            None => others(),
        };
        for hosted in &candidates {
            match hosted
                .host
                .execute_command_returning(command, arguments.to_vec())
                .await
            {
                Ok(result) => return Ok(Some(result.unwrap_or(Value::Null))),
                Err(HostError::Runtime(message))
                    if message == format!("unknown command: {command}") => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// Whether any client has the document open (and so the runtimes have it).
    pub fn is_open(&self, uri: &Uri) -> bool {
        lock(&self.open_documents).contains_key(&uri.to_string())
    }

    /// The text of an open document as the runtimes have it, or will have it
    /// before they answer anything sent after this call: updates reach them in
    /// order.
    pub fn document_text(&self, uri: &Uri) -> Option<String> {
        lock(&self.open_documents)
            .get(&uri.to_string())
            .map(|document| document.text.clone())
    }

    /// The language of the document the person is in.
    pub(crate) fn active_language(&self) -> Option<String> {
        let active = lock(&self.editors).shown.as_ref()?.active.clone()?;
        lock(&self.open_documents)
            .get(&active.to_string())
            .map(|document| document.language_id.clone())
    }

    /// A session opened `uri` (or opened it again: the latest text wins).
    /// Whether it is the first to have it.
    pub(crate) fn document_opened(
        &self,
        uri: &Uri,
        language_id: &str,
        version: i32,
        text: &str,
    ) -> bool {
        let mut open = lock(&self.open_documents);
        let document = open.entry(uri.to_string()).or_insert_with(|| OpenDocument {
            sessions: 0,
            uri: uri.clone(),
            language_id: language_id.to_string(),
            version,
            text: String::new(),
        });
        document.sessions += 1;
        document.language_id = language_id.to_string();
        document.version = version;
        document.text = text.to_string();
        document.sessions == 1
    }

    /// A session's text for `uri` changed.
    pub(crate) fn document_changed(&self, uri: &Uri, version: i32, text: &str) {
        if let Some(document) = lock(&self.open_documents).get_mut(&uri.to_string()) {
            document.version = version;
            document.text = text.to_string();
        }
    }

    /// A session closed `uri`: whether it was the last one, and the
    /// runtimes should be told.
    pub(crate) fn document_closed(&self, uri: &Uri) -> bool {
        let mut open = lock(&self.open_documents);
        match open.get_mut(&uri.to_string()) {
            Some(document) if document.sessions > 1 => {
                document.sessions -= 1;
                false
            }
            Some(_) => {
                open.remove(&uri.to_string());
                true
            }
            None => false,
        }
    }

    pub(crate) fn attach(&self, session: &Arc<SessionHandle>) {
        let mut sessions = lock(&self.sessions);
        sessions.retain(|session| session.strong_count() > 0);
        sessions.push(Arc::downgrade(session));
    }

    /// `workspace.applyEdit` of an extension: asks a client to apply `edit`
    /// (one that has the edited documents open, else any that applies edits)
    /// and says whether it did. Edits that create, rename or delete files are
    /// refused, as are all of them when no client applies edits.
    pub fn apply_edit(&self, edit: &WorkspaceEdit) -> EditOutcome {
        let sessions: Vec<Arc<SessionHandle>> = lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|session| session.can_apply_edit.load(Ordering::SeqCst))
            .collect();
        let target = sessions
            .iter()
            .find(|session| {
                edit.entries()
                    .iter()
                    .any(|(uri, _)| session.client_uris.is_open(&uri.to_string()))
            })
            .or_else(|| sessions.first());
        let Some(session) = target else {
            return EditOutcome::refused();
        };
        let supported = *lock(&session.file_operations);
        let Some(json) =
            convert::workspace_edit_json(edit, supported, &|uri| session.client_uris.text(uri))
        else {
            return EditOutcome::refused();
        };
        let result = session.request(
            "workspace/applyEdit",
            json!({ "label": "Extension edit", "edit": json }),
            APPLY_EDIT_TIMEOUT,
        );
        EditOutcome {
            applied: result.is_some_and(|result| result["applied"].as_bool() == Some(true)),
            // The client reports the new text with didChange.
            events: Vec::new(),
        }
    }

    /// The client that answers the person's questions: the one that connected
    /// last, which is the one in front of them.
    fn asking_session(&self) -> Option<Arc<SessionHandle>> {
        lock(&self.sessions)
            .iter()
            .rev()
            .filter_map(Weak::upgrade)
            .find(|session| !session.is_closed() && session.can_ask.load(Ordering::SeqCst))
    }

    /// Whether some client answers questions (messages with buttons are
    /// shown to it, not turned into plain notifications).
    pub(crate) fn can_ask(&self) -> bool {
        self.asking_session().is_some()
    }

    /// Asks the person, through a client, on behalf of `extension`: blocks
    /// until they answer. `None` when the question could not be put (no client
    /// answers questions, or too many wait already); a client that gives up,
    /// leaves or does not answer in time gives a dismissal.
    pub(crate) fn ask(&self, extension: &str, ask: &Ask) -> Option<Answer> {
        let session = self.asking_session()?;
        let _slot = PendingAsk::take(&self.pending_asks)?;
        let result = session.request("osscode/ask", asks::ask_params(extension, ask), ASK_TIMEOUT);
        Some(asks::answer_from(ask, result.as_ref()))
    }

    /// Sends `method` to every connected client.
    pub fn broadcast(&self, method: &str, params: &Value) {
        for session in lock(&self.sessions).iter().filter_map(Weak::upgrade) {
            session.output.notify(method, params.clone());
        }
    }

    /// The union of what every collection reports for `key`, to the clients
    /// that have the document open (to all of them when none does: what an
    /// extension reports about a closed file is still the person's to see).
    fn publish(&self, key: &str, map: &DiagnosticsByUri) {
        let diagnostics: Vec<Value> = map
            .get(key)
            .into_iter()
            .flat_map(|collections| collections.values().flatten())
            .take(convert::MAX_DIAGNOSTICS_PER_URI)
            .map(convert::diagnostic_json)
            .collect();
        let sessions: Vec<Arc<SessionHandle>> = lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        let having: Vec<&Arc<SessionHandle>> = sessions
            .iter()
            .filter(|session| session.client_uris.is_open(key))
            .collect();
        let targets: Vec<&Arc<SessionHandle>> = if having.is_empty() {
            sessions.iter().collect()
        } else {
            having
        };
        for session in targets {
            let shown = Uri::parse(key).map_or_else(
                |_| key.to_string(),
                |parsed| session.client_uris.text(&parsed),
            );
            session.output.notify(
                "textDocument/publishDiagnostics",
                json!({ "uri": shown, "diagnostics": diagnostics }),
            );
        }
    }

    /// Sends what is known for every document to a client that just
    /// connected: diagnostics reported before it came are not lost.
    pub(crate) fn publish_all_to(&self, session: &SessionHandle) {
        let map = lock(&self.diagnostics);
        for (key, collections) in map.iter() {
            let diagnostics: Vec<Value> = collections
                .values()
                .flatten()
                .take(convert::MAX_DIAGNOSTICS_PER_URI)
                .map(convert::diagnostic_json)
                .collect();
            let shown = Uri::parse(key)
                .map_or_else(|_| key.clone(), |parsed| session.client_uris.text(&parsed));
            session.output.notify(
                "textDocument/publishDiagnostics",
                json!({ "uri": shown, "diagnostics": diagnostics }),
            );
        }
    }

    /// `DiagnosticCollection.set(uri, diagnostics)` of extension `id`.
    pub fn set_diagnostics(
        &self,
        id: &str,
        collection: &str,
        uri: &Uri,
        diagnostics: &[Diagnostic],
    ) {
        let key = uri.to_string();
        let mut map = lock(&self.diagnostics);
        if !map.contains_key(&key) && map.len() >= convert::MAX_URIS_WITH_DIAGNOSTICS {
            return;
        }
        let collections = map.entry(key.clone()).or_default();
        let owner = (id.to_string(), collection.to_string());
        if diagnostics.is_empty() {
            collections.remove(&owner);
        } else {
            collections.insert(owner, diagnostics.to_vec());
        }
        let empty = collections.is_empty();
        self.publish(&key, &map);
        if empty {
            map.remove(&key);
        }
    }

    /// `delete(uri)` when `uri` is given, `clear()` or `dispose()` otherwise.
    pub fn clear_diagnostics(&self, id: &str, collection: &str, uri: Option<&Uri>) {
        let owner = (id.to_string(), collection.to_string());
        let mut map = lock(&self.diagnostics);
        let keys: Vec<String> = match uri {
            Some(uri) => vec![uri.to_string()],
            None => map.keys().cloned().collect(),
        };
        for key in keys {
            let removed = map
                .get_mut(&key)
                .is_some_and(|collections| collections.remove(&owner).is_some());
            if removed {
                self.publish(&key, &map);
                if map.get(&key).is_some_and(HashMap::is_empty) {
                    map.remove(&key);
                }
            }
        }
    }

    /// The editor's active document, and the ones it shows, changed. LSP
    /// clients say it with `osscode/didChangeActiveEditor`; an editor that
    /// runs the hub itself calls this.
    ///
    /// Extensions see the editor of an open document only: one that is shown
    /// before a session opened it is told again when that happens.
    pub fn set_editors(&self, active: Option<Uri>, visible: Vec<Uri>) {
        let mut editors = lock(&self.editors);
        let Editors { shown, selections } = &mut *editors;
        let shown = shown.insert(ShownEditors { active, visible });
        selections.retain(|_, (uri, _)| shown.shows(uri) || self.is_open(uri));
        for hosted in self.hosts() {
            shown.tell(&hosted.host);
        }
    }

    /// The editor moved its cursors in `uri` (`osscode/didChangeSelection`).
    /// Ignored for a document that is neither open nor shown.
    pub fn set_selections(
        &self,
        uri: Uri,
        selections: Vec<Selection>,
        kind: Option<SelectionChangeKind>,
    ) {
        // Held before asking whether the document is open, as for decorations.
        let mut editors = lock(&self.editors);
        let shown = editors.shown.as_ref().is_some_and(|all| all.shows(&uri));
        if selections.is_empty() || !(shown || self.is_open(&uri)) {
            return;
        }
        for hosted in self.hosts() {
            hosted.host.set_selections(&uri, &selections, kind).ok();
        }
        editors
            .selections
            .insert(uri.to_string(), (uri, selections));
    }

    /// The runtimes were told `uri` is open: if the editor was showing it
    /// already, they had no document to make an editor of.
    pub(crate) fn tell_editor_of(&self, uri: &Uri) {
        let editors = lock(&self.editors);
        let Some(shown) = editors.shown.as_ref().filter(|shown| shown.shows(uri)) else {
            return;
        };
        for hosted in self.hosts() {
            if let Some((uri, selections)) = editors.selections.get(&uri.to_string()) {
                hosted.host.set_selections(uri, selections, None).ok();
            }
            shown.tell(&hosted.host);
        }
    }

    /// Tells the clients that show tree views.
    fn tell_trees(&self, method: &str, params: Value) {
        // A view that is no tree is for who can show it.
        let drawn = params["state"]["webview"] == true;
        let sessions: Vec<_> = lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|session| session.shows_trees.load(Ordering::SeqCst))
            .filter(|session| !drawn || session.lists_webviews.load(Ordering::SeqCst))
            .collect();
        for session in sessions {
            session.output.notify(method, params.clone());
        }
    }

    /// Extension `id` has this tree view, or changed it.
    pub fn update_tree_view(&self, id: &str, view: &str, state: &TreeView) {
        let mut trees = lock(&self.trees);
        if let Some((params, first)) = trees.update(id, view, state) {
            self.tell_trees("osscode/treeView", params);
            // A client that asked before the extension had it got nothing.
            if first {
                self.tell_trees("osscode/treeChanged", trees::changed_json(id, view, None));
            }
        }
    }

    /// Extension `id` disposed of this tree view.
    pub fn remove_tree_view(&self, id: &str, view: &str) {
        let mut trees = lock(&self.trees);
        if let Some(params) = trees.remove(id, view) {
            self.tell_trees("osscode/treeView", params);
            self.tell_trees("osscode/treeChanged", trees::changed_json(id, view, None));
        }
    }

    /// Items of a tree view of extension `id` changed; `None`: all of them.
    pub fn tree_changed(&self, id: &str, view: &str, items: Option<&[TreeItem]>) {
        self.tell_trees("osscode/treeChanged", trees::changed_json(id, view, items));
    }

    /// `TreeView.reveal` of extension `id`.
    pub fn reveal_tree_item(&self, id: &str, view: &str, reveal: &TreeReveal) {
        self.tell_trees("osscode/treeReveal", trees::reveal_json(id, view, reveal));
    }

    /// `session` shows tree views from now on.
    pub(crate) fn start_showing_trees(&self, session: &SessionHandle) {
        // Held, so that the client hears of each view once.
        let trees = lock(&self.trees);
        let lists_webviews = session.lists_webviews.load(Ordering::SeqCst);
        for params in trees.all() {
            if lists_webviews || params["state"]["webview"] != true {
                session.output.notify("osscode/treeView", params);
            }
        }
        session.shows_trees.store(true, Ordering::SeqCst);
    }

    /// Tells the clients that show webviews. Whether there are any.
    pub(crate) fn tell_webviews(&self, method: &str, params: &Value) -> bool {
        let sessions: Vec<_> = lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|session| session.shows_webviews.load(Ordering::SeqCst))
            .collect();
        for session in &sessions {
            session.output.notify(method, params.clone());
        }
        !sessions.is_empty()
    }

    /// `session` shows webviews from now on.
    pub(crate) fn start_showing_webviews(&self, session: &SessionHandle) {
        // Held, so that the client hears of each one once.
        let webviews = lock(&self.webviews);
        for params in webviews.all() {
            session.output.notify("osscode/webview", params);
        }
        session.shows_webviews.store(true, Ordering::SeqCst);
    }

    /// Has a client open `uri` in the person's browser. Whether one can.
    pub(crate) fn open_in_browser(&self, uri: &str) -> bool {
        let session = lock(&self.sessions)
            .iter()
            .rev()
            .filter_map(Weak::upgrade)
            .find(|session| !session.is_closed() && session.shows_documents.load(Ordering::SeqCst));
        if let Some(session) = &session {
            session.request_and_forget(
                "window/showDocument",
                json!({ "uri": uri, "external": true }),
            );
        }
        session.is_some()
    }

    /// Something the person may want to know of, in the client's log.
    pub(crate) fn log(&self, extension: &str, message: &str) {
        self.broadcast(
            "window/logMessage",
            &json!({ "type": 2, "message": format!("{extension}: {message}") }),
        );
    }

    /// Tells the clients that show status bar items.
    fn tell_status(&self, params: Value) {
        for session in lock(&self.sessions).iter().filter_map(Weak::upgrade) {
            if session.shows_status.load(Ordering::SeqCst) {
                session.output.notify("osscode/statusItem", params.clone());
            }
        }
    }

    /// A status bar item of extension `id` as it is now, or its end.
    pub fn set_status_item(&self, id: &str, key: &str, item: Option<&StatusItem>) {
        let mut items = lock(&self.status);
        if let Some(params) = items.set(id, key, item) {
            self.tell_status(params);
        }
    }

    /// `session` shows status bar items from now on.
    pub(crate) fn start_showing_status(&self, session: &SessionHandle) {
        // Held, so that the client hears of each item once.
        let items = lock(&self.status);
        for params in items.all() {
            session.output.notify("osscode/statusItem", params);
        }
        session.shows_status.store(true, Ordering::SeqCst);
    }

    /// Extension `id` configures `language`, or stops to.
    pub fn set_language_configuration(
        &self,
        id: &str,
        key: &str,
        language: &str,
        configuration: Option<&LanguageConfiguration>,
    ) {
        let mut languages = lock(&self.languages);
        let name = (id.to_string(), key.to_string());
        let params = json!({
            "extension": id,
            "item": key,
            "language": language,
            "configuration": configuration.map(LanguageConfiguration::to_value),
        });
        if configuration.is_some() {
            if languages.len() >= MAX_LANGUAGES && !languages.contains_key(&name) {
                return;
            }
            languages.insert(name, params.clone());
        } else if languages.remove(&name).is_none() {
            return;
        }
        for session in lock(&self.sessions).iter().filter_map(Weak::upgrade) {
            if session.takes_languages.load(Ordering::SeqCst) {
                session
                    .output
                    .notify("osscode/languageConfiguration", params.clone());
            }
        }
    }

    /// `session` takes language configurations from now on.
    pub(crate) fn start_telling_languages(&self, session: &SessionHandle) {
        // Held, so that the client hears of each one once.
        let languages = lock(&self.languages);
        for params in languages.values() {
            session
                .output
                .notify("osscode/languageConfiguration", params.clone());
        }
        session.takes_languages.store(true, Ordering::SeqCst);
    }

    /// The progress of a task of extension `id`, for the clients there are
    /// when it begins.
    pub fn progress(&self, id: &str, key: &str, progress: &Progress) {
        let token = status::token(id, key);
        let mut running = lock(&self.progress);
        let task = (id.to_string(), key.to_string());
        if let Progress::Begin { .. } = progress {
            let clients: Vec<_> = lock(&self.sessions)
                .iter()
                .filter_map(Weak::upgrade)
                .filter(|session| session.shows_progress.load(Ordering::SeqCst))
                .collect();
            for session in &clients {
                // Clients take what follows without having answered.
                session.request_and_forget(
                    "window/workDoneProgress/create",
                    json!({ "token": token }),
                );
            }
            running.insert(task.clone(), clients.iter().map(Arc::downgrade).collect());
        }
        let value = status::progress_json(id, progress);
        for session in running.get(&task).into_iter().flatten() {
            if let Some(session) = session.upgrade() {
                session
                    .output
                    .notify("$/progress", json!({ "token": token, "value": value }));
            }
        }
        if *progress == Progress::End {
            running.remove(&task);
        }
    }

    pub(crate) fn host_of(&self, id: &str) -> Option<Arc<Hosted>> {
        lock(&self.hosts)
            .iter()
            .find(|hosted| hosted.id == id)
            .cloned()
    }

    pub(crate) fn sessions(&self) -> Vec<Arc<SessionHandle>> {
        lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .collect()
    }

    /// The clients that draw decorations.
    fn drawing_sessions(&self) -> Vec<Arc<SessionHandle>> {
        lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|session| session.draws_decorations.load(Ordering::SeqCst))
            .collect()
    }

    fn tell_type(&self, params: Option<Value>) {
        let Some(params) = params else { return };
        for session in self.drawing_sessions() {
            session
                .output
                .notify("osscode/decorationType", params.clone());
        }
    }

    /// Tells the clients that have `uri` open about its ranges of type `name`.
    fn tell_ranges(&self, decorations: &Decorations, name: &str, uri: &Uri) {
        for session in self.drawing_sessions() {
            if session.client_uris.is_open(&uri.to_string()) {
                session.output.notify(
                    "osscode/decorations",
                    decorations.ranges_json(name, uri, &session.client_uris.text(uri)),
                );
            }
        }
    }

    /// `window.createTextEditorDecorationType` of extension `id`.
    pub fn create_decoration_type(&self, id: &str, key: &str, style: &DecorationStyle) {
        let mut decorations = lock(&self.decorations);
        self.tell_type(decorations.create_type(&type_name(id, key), style));
    }

    /// `TextEditorDecorationType.dispose` of extension `id`.
    pub fn remove_decoration_type(&self, id: &str, key: &str) {
        let mut decorations = lock(&self.decorations);
        self.tell_type(decorations.remove_type(&type_name(id, key)));
    }

    /// `TextEditor.setDecorations` of extension `id`. Ignored for a document
    /// that has been closed meanwhile.
    pub fn set_decorations(&self, id: &str, key: &str, uri: &Uri, ranges: &[Decoration]) {
        let name = type_name(id, key);
        // Held before asking whether the document is open: one closed after
        // that is forgotten after this.
        let mut decorations = lock(&self.decorations);
        if self.is_open(uri) && decorations.set(&name, uri, ranges) {
            self.tell_ranges(&decorations, &name, uri);
        }
    }

    /// `session` draws decorations from now on; it has no document open yet.
    pub(crate) fn start_drawing(&self, session: &SessionHandle) {
        // Held, so that the client hears of each type once.
        let decorations = lock(&self.decorations);
        for params in decorations.all_types() {
            session.output.notify("osscode/decorationType", params);
        }
        session.draws_decorations.store(true, Ordering::SeqCst);
    }

    /// `session` opened `uri`, which another client may have had open
    /// already: it is told the decorations there are.
    pub(crate) fn tell_decorations_of(&self, session: &SessionHandle, uri: &Uri) {
        if !session.draws_decorations.load(Ordering::SeqCst) {
            return;
        }
        let decorations = lock(&self.decorations);
        for name in decorations.types_in(uri) {
            session.output.notify(
                "osscode/decorations",
                decorations.ranges_json(&name, uri, &session.client_uris.text(uri)),
            );
        }
    }

    /// The runtimes were told `uri` is closed: its editor is gone, and with it
    /// the cursors and the decorations, in the clients that still have it open
    /// too (one started it over).
    pub(crate) fn forget_editor(&self, uri: &Uri) {
        lock(&self.editors).selections.remove(&uri.to_string());
        let mut decorations = lock(&self.decorations);
        let names = decorations.types_in(uri);
        decorations.forget(uri);
        for name in names {
            self.tell_ranges(&decorations, &name, uri);
        }
    }

    /// Serves one client until it says `exit` or closes the connection.
    /// Like LSP says, that is a success only after `shutdown`.
    pub fn serve(
        self: &Arc<Self>,
        reader: impl BufRead,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<()> {
        Session::run(self, reader, writer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Instant;

    fn asking_session(hub: &Arc<Hub>) -> Arc<SessionHandle> {
        let session = Arc::new(SessionHandle::new(Arc::new(Output::new(Box::new(
            io::sink(),
        )))));
        session.can_ask.store(true, Ordering::SeqCst);
        hub.attach(&session);
        session
    }

    fn waiting(session: &SessionHandle) -> usize {
        lock(&session.waiting).len()
    }

    fn wait_until(condition: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(Instant::now() < end, "the condition never came true");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_client_that_leaves_with_a_question_pending_dismisses_it_at_once() {
        let hub = Hub::new();
        let session = asking_session(&hub);
        let asking = {
            let hub = hub.clone();
            thread::spawn(move || {
                let started = Instant::now();
                (hub.ask("e", &Ask::ClipboardRead), started.elapsed())
            })
        };
        wait_until(|| waiting(&session) == 1);
        session.close();
        let (answer, took) = asking.join().unwrap();
        assert_eq!(answer, Some(Answer::Text(None)));
        assert!(took < Duration::from_secs(5), "{took:?}");
        // The place it held is free, and the gone client is not asked again.
        assert_eq!(hub.pending_asks.load(Ordering::SeqCst), 0);
        assert_eq!(hub.ask("e", &Ask::ClipboardRead), None);
        assert!(!hub.can_ask());
    }

    #[test]
    fn at_most_eight_questions_wait_for_the_person_at_once() {
        let hub = Hub::new();
        let session = asking_session(&hub);
        let askers: Vec<_> = (0..MAX_PENDING_ASKS)
            .map(|_| {
                let hub = hub.clone();
                thread::spawn(move || hub.ask("e", &Ask::ClipboardRead))
            })
            .collect();
        wait_until(|| waiting(&session) == MAX_PENDING_ASKS);
        // One more is not put to the person.
        assert_eq!(hub.ask("e", &Ask::ClipboardRead), None);
        assert_eq!(hub.pending_asks.load(Ordering::SeqCst), MAX_PENDING_ASKS);
        session.close();
        for asker in askers {
            assert_eq!(asker.join().unwrap(), Some(Answer::Text(None)));
        }
        assert_eq!(hub.pending_asks.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_newest_client_that_asks_is_the_one_asked() {
        let hub = Hub::new();
        let older = asking_session(&hub);
        let newer = asking_session(&hub);
        let not_asking = Arc::new(SessionHandle::new(Arc::new(Output::new(Box::new(
            io::sink(),
        )))));
        hub.attach(&not_asking);
        let chosen = hub.asking_session().unwrap();
        assert!(Arc::ptr_eq(&chosen, &newer));
        newer.close();
        let chosen = hub.asking_session().unwrap();
        assert!(Arc::ptr_eq(&chosen, &older));
    }
}
