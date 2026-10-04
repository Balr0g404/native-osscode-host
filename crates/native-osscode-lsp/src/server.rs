//! The server: LSP messages in, extension host calls out.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::executor::block_on;
use futures::StreamExt as _;
use native_osscode_api::workspace::language::{
    CompletionList, Diagnostic, FormattingOptions, ProviderKind,
};
use native_osscode_api::workspace::store::{ContentChange, WorkspaceFolder};
use native_osscode_api::workspace::{DocumentEvent, DocumentStore, TextDocument, Uri};
use native_osscode_api::{CommandHost, EditorHost, LanguageHost, MessageSeverity, WindowHost};
use native_osscode_core::{ExtensionHost, HostReply};
use native_osscode_manifest::{ActivationEvent, Manifest};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::NodeRuntime;
use serde_json::{json, Value};

use crate::convert;
use crate::framing::{frame, read_message};

/// Requests answered at the same time; more are told the server is busy.
const MAX_IN_FLIGHT: usize = 16;

/// JSON-RPC error codes.
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const SERVER_BUSY: i64 = -32001;
const SERVER_NOT_INITIALIZED: i64 = -32002;
const CONTENT_MODIFIED: i64 = -32801;

/// Messages waiting for the client to read them; a client further behind is
/// not reading, and the messages are dropped.
const OUTPUT_QUEUE: usize = 4096;

type Failure = (i64, String);

pub struct ServerConfig {
    /// The Node runtime script (`runtimes/node/host.js` of the host).
    pub runtime_script: PathBuf,
    /// Extension folders (each with its `package.json`). Those without code
    /// have no language features to offer and are skipped.
    pub extensions: Vec<PathBuf>,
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
struct Output(mpsc::SyncSender<Outgoing>);

impl Output {
    fn new(mut writer: Box<dyn Write + Send>) -> Self {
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

    fn send(&self, message: &Value) {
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

    fn notify(&self, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// Waits (a little) until what was sent is written.
    fn flush(&self) {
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
struct ClientUris(Mutex<HashMap<String, String>>);

impl ClientUris {
    fn remember(&self, uri: &Uri, written: &str) {
        lock(&self.0).insert(uri.to_string(), written.to_string());
    }

    fn forget(&self, uri: &Uri) {
        lock(&self.0).remove(&uri.to_string());
    }

    fn text(&self, uri: &Uri) -> String {
        let normalized = uri.to_string();
        lock(&self.0)
            .get(&normalized)
            .cloned()
            .unwrap_or(normalized)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// uri → (extension, collection) → diagnostics.
type DiagnosticsByUri = HashMap<String, HashMap<(String, String), Vec<Diagnostic>>>;

/// What every extension's diagnostic collections report, by document. The
/// client gets the union, as one list per document.
struct Diagnostics {
    by_uri: Mutex<DiagnosticsByUri>,
    output: Arc<Output>,
    client_uris: Arc<ClientUris>,
}

impl Diagnostics {
    fn publish(&self, uri: &str, map: &DiagnosticsByUri) {
        let diagnostics: Vec<Value> = map
            .get(uri)
            .into_iter()
            .flat_map(|collections| collections.values().flatten())
            .take(convert::MAX_DIAGNOSTICS_PER_URI)
            .map(convert::diagnostic_json)
            .collect();
        let shown = Uri::parse(uri)
            .map_or_else(|_| uri.to_string(), |parsed| self.client_uris.text(&parsed));
        self.output.notify(
            "textDocument/publishDiagnostics",
            json!({ "uri": shown, "diagnostics": diagnostics }),
        );
    }

    fn set(&self, extension: &str, collection: &str, uri: &Uri, diagnostics: &[Diagnostic]) {
        let key = uri.to_string();
        let mut map = lock(&self.by_uri);
        if !map.contains_key(&key) && map.len() >= convert::MAX_URIS_WITH_DIAGNOSTICS {
            return;
        }
        let collections = map.entry(key.clone()).or_default();
        let id = (extension.to_string(), collection.to_string());
        if diagnostics.is_empty() {
            collections.remove(&id);
        } else {
            collections.insert(id, diagnostics.to_vec());
        }
        if collections.is_empty() {
            self.publish(&key, &map);
            map.remove(&key);
        } else {
            self.publish(&key, &map);
        }
    }

    fn clear(&self, extension: &str, collection: &str, uri: Option<&Uri>) {
        let id = (extension.to_string(), collection.to_string());
        let mut map = lock(&self.by_uri);
        let uris: Vec<String> = match uri {
            Some(uri) => vec![uri.to_string()],
            None => map.keys().cloned().collect(),
        };
        for key in uris {
            let removed = map
                .get_mut(&key)
                .is_some_and(|collections| collections.remove(&id).is_some());
            if removed {
                self.publish(&key, &map);
                if map.get(&key).is_some_and(HashMap::is_empty) {
                    map.remove(&key);
                }
            }
        }
    }
}

/// What one extension's runtime does in the editor, as LSP says it.
struct LspEditor {
    extension: String,
    index: usize,
    output: Arc<Output>,
    diagnostics: Arc<Diagnostics>,
    /// command → index of the host that registered it.
    commands: Arc<Mutex<HashMap<String, usize>>>,
}

impl CommandHost for LspEditor {
    fn register_command(&self, command: &str) {
        lock(&self.commands).insert(command.to_string(), self.index);
    }
}

impl WindowHost for LspEditor {
    fn show_message(&self, severity: MessageSeverity, message: &str) {
        let kind = match severity {
            MessageSeverity::Error => 1,
            MessageSeverity::Warning => 2,
            MessageSeverity::Information => 3,
        };
        self.output.notify(
            "window/showMessage",
            json!({ "type": kind, "message": format!("{}: {message}", self.extension) }),
        );
    }

    fn append_output(&self, channel: &str, text: &str) {
        self.output.notify(
            "window/logMessage",
            json!({ "type": 4, "message": format!("[{} / {channel}] {text}", self.extension) }),
        );
    }
}

impl LanguageHost for LspEditor {
    fn set_diagnostics(&self, collection: &str, uri: &Uri, diagnostics: &[Diagnostic]) {
        self.diagnostics
            .set(&self.extension, collection, uri, diagnostics);
    }

    fn clear_diagnostics(&self, collection: &str, uri: Option<&Uri>) {
        self.diagnostics.clear(&self.extension, collection, uri);
    }
}

impl EditorHost for LspEditor {
    fn commands(&self) -> &dyn CommandHost {
        self
    }
    fn window(&self) -> &dyn WindowHost {
        self
    }
    fn languages(&self) -> &dyn LanguageHost {
        self
    }
}

struct Hosted {
    id: String,
    host: Arc<ExtensionHost>,
    /// Activation is one request at a time (see `ExtensionHost::activate_on`).
    activation: futures::lock::Mutex<()>,
    /// `contributes.commands`, advertised to the client.
    commands: Vec<String>,
}

pub struct Server {
    hosts: Vec<Hosted>,
    store: Mutex<DocumentStore>,
    output: Arc<Output>,
    commands: Arc<Mutex<HashMap<String, usize>>>,
    client_uris: Arc<ClientUris>,
    /// Documents whose text the client and this server no longer agree on
    /// (a change that could not be applied); requests for them fail until
    /// the client opens them again.
    out_of_sync: Mutex<HashSet<String>>,
    initialized: AtomicBool,
    shutting_down: AtomicBool,
    in_flight: AtomicUsize,
}

/// Gives back the room a request took, however it ended.
struct InFlight<'a>(&'a AtomicUsize);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Server {
    /// Starts the extensions' runtimes; `output` receives every message to
    /// the client.
    pub fn launch(config: &ServerConfig, output: Box<dyn Write + Send>) -> Arc<Self> {
        let output = Arc::new(Output::new(output));
        let client_uris = Arc::new(ClientUris::default());
        let diagnostics = Arc::new(Diagnostics {
            by_uri: Mutex::new(HashMap::new()),
            output: output.clone(),
            client_uris: client_uris.clone(),
        });
        let commands = Arc::new(Mutex::new(HashMap::new()));
        let runtime = NodeRuntime::new(config.runtime_script.clone());
        let mut hosts = Vec::new();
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
            let launched = ExtensionHost::launch(&runtime, &NativePlatform, directory);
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
            let host = Arc::new(host);
            let index = hosts.len();
            let editor = LspEditor {
                extension: manifest.id().to_string(),
                index,
                output: output.clone(),
                diagnostics: diagnostics.clone(),
                commands: commands.clone(),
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
            hosts.push(Hosted {
                id: manifest.id().to_string(),
                host,
                activation: futures::lock::Mutex::new(()),
                commands: manifest
                    .commands
                    .iter()
                    .map(|command| command.command.clone())
                    .collect(),
            });
        }
        Arc::new(Self {
            hosts,
            store: Mutex::new(DocumentStore::default()),
            output,
            commands,
            client_uris,
            out_of_sync: Mutex::new(HashSet::new()),
            initialized: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
        })
    }

    /// Serves one client until it says `exit` or closes the connection.
    /// Like LSP says, that is a success only after `shutdown`.
    pub fn serve(self: &Arc<Self>, mut reader: impl BufRead) -> io::Result<()> {
        let result = self.serve_messages(&mut reader);
        for hosted in &self.hosts {
            block_on(hosted.host.shutdown()).ok();
        }
        self.output.flush();
        result?;
        if self.shutting_down.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(io::Error::other(
                "the client left without asking for a shutdown",
            ))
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
                (Some(method), None) => self.handle_notification(method, &params),
                // Answers to requests: this server sends none (it cannot ask
                // the client to apply an edit or to prompt yet).
                _ => {}
            }
        }
        Ok(())
    }

    fn respond(&self, id: Value, result: Result<Value, Failure>) {
        self.output.send(&match result {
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
        if self.in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            return self.respond(id, Err((SERVER_BUSY, "too many requests at once".into())));
        }
        // The document the request is about is the one the client had when
        // it asked: later changes are read after this, in order.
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
        for hosted in &self.hosts {
            hosted.host.set_workspace_folders(&folders).ok();
        }
        let commands: Vec<&String> = self
            .hosts
            .iter()
            .flat_map(|hosted| &hosted.commands)
            .collect();
        json!({
            "capabilities": {
                "textDocumentSync": { "openClose": true, "change": 2, "save": { "includeText": false } },
                "completionProvider": { "triggerCharacters": [".", ":", "<", "/", "@"], "resolveProvider": false },
                "hoverProvider": true,
                "definitionProvider": true,
                "documentFormattingProvider": true,
                "documentRangeFormattingProvider": true,
                "codeActionProvider": true,
                "executeCommandProvider": { "commands": commands },
            },
            "serverInfo": { "name": "native-osscode-lsp", "version": env!("CARGO_PKG_VERSION") },
        })
    }

    fn handle_notification(self: &Arc<Self>, method: &str, params: &Value) {
        match method {
            // Synchronous: what the extensions register at startup must be
            // there when the first document arrives.
            "initialized" => {
                for hosted in &self.hosts {
                    for event in [ActivationEvent::Startup, ActivationEvent::OnStartupFinished] {
                        block_on(async {
                            let _one_at_a_time = hosted.activation.lock().await;
                            hosted.host.activate_on(&event).await.ok();
                        });
                    }
                }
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
                    let closed = lock(&self.store).close(&uri);
                    closed.iter().for_each(|event| self.forward(event));
                    self.client_uris.forget(&uri);
                    lock(&self.out_of_sync).remove(&uri.to_string());
                }
            }
            "workspace/didChangeConfiguration" => {
                if let Some(settings) = params.get("settings") {
                    for hosted in &self.hosts {
                        hosted.host.set_configuration(settings.clone()).ok();
                    }
                }
            }
            _ => {}
        }
    }

    fn forward(&self, event: &DocumentEvent) {
        for hosted in &self.hosts {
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
        for hosted in &self.hosts {
            block_on(async {
                let _one_at_a_time = hosted.activation.lock().await;
                hosted.host.activate_on(&event).await.ok();
            });
        }
        let written = document["uri"].as_str().unwrap_or_default();
        self.client_uris.remember(&uri, written);
        lock(&self.out_of_sync).remove(&uri.to_string());
        // Opening a document that is already open starts it over.
        let reopened = lock(&self.store).close(&uri);
        reopened.iter().for_each(|event| self.forward(event));
        let opened = lock(&self.store).open(uri, language, text.to_string());
        match opened {
            Ok(event) => self.forward(&event),
            Err(error) => eprintln!("native-osscode-lsp: didOpen: {error:?}"),
        }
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
                for hosted in &self.hosts {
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
                for hosted in &self.hosts {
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
                let mut merged = CompletionList::default();
                for hosted in &self.hosts {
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
                                merged.is_incomplete |= list.is_incomplete;
                                merged.items.extend(list.items);
                            }
                            Err(error) => {
                                eprintln!("native-osscode-lsp: {}: completion: {error}", hosted.id)
                            }
                        }
                    }
                }
                Ok(convert::completion_json(&merged))
            }
            "textDocument/definition" => {
                let document = document.clone()?;
                let position = position_of(params)?;
                let mut locations = Vec::new();
                for hosted in &self.hosts {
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
                    convert::locations_json(&locations, &|uri| self.client_uris.text(uri))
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
                for hosted in &self.hosts {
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
                let uri_text = |uri: &Uri| self.client_uris.text(uri);
                Ok(Value::Array(
                    actions
                        .iter()
                        .filter_map(|action| convert::code_action_json(action, &uri_text))
                        .collect(),
                ))
            }
            "workspace/executeCommand" => {
                let command = params["command"]
                    .as_str()
                    .ok_or((INVALID_PARAMS, "command is missing".to_string()))?;
                let arguments = params["arguments"].as_array().cloned().unwrap_or_default();
                // A command the extension declared activates it first.
                if !lock(&self.commands).contains_key(command) {
                    let event = ActivationEvent::OnCommand(command.to_string());
                    for hosted in &self.hosts {
                        let _one_at_a_time = hosted.activation.lock().await;
                        hosted.host.activate_on(&event).await.ok();
                    }
                }
                let index = lock(&self.commands).get(command).copied();
                let hosted = index
                    .and_then(|index| self.hosts.get(index))
                    .ok_or((INVALID_PARAMS, format!("no extension registered {command}")))?;
                hosted
                    .host
                    .execute_command_with(command, arguments)
                    .await
                    .map_err(|error| internal(&error))?;
                Ok(Value::Null)
            }
            other => Err((METHOD_NOT_FOUND, format!("{other} is not supported"))),
        }
    }
}

fn uri_of(params: &Value) -> Option<Uri> {
    Uri::parse(params["textDocument"]["uri"].as_str()?).ok()
}

fn position_of(params: &Value) -> Result<native_osscode_api::workspace::Position, Failure> {
    convert::position_from(&params["position"])
        .ok_or((INVALID_PARAMS, "position is missing".to_string()))
}
