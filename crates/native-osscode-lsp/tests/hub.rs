//! Several clients on one hub, and the relay to a socket: how Codoxa serves
//! the extensions it already runs to the language servers its editor starts.

#![cfg(unix)]

use native_osscode_api::decoration::{Decoration, DecorationAttachments, DecorationStyle};
use native_osscode_api::workspace::language::{Diagnostic, DiagnosticSeverity};
use native_osscode_api::workspace::{Position, Range, Selection, Uri};
use native_osscode_lsp::{read_message, write_message, Hub};
use serde_json::{json, Value};
use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

struct Client {
    stream: UnixStream,
    messages: Receiver<Value>,
    pending: Vec<Value>,
    next_id: u64,
}

impl Client {
    /// A client connected to `hub` by a socket pair.
    fn connect(hub: &Arc<Hub>) -> Self {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let hub = hub.clone();
        let reader = BufReader::new(theirs.try_clone().unwrap());
        std::thread::spawn(move || {
            hub.serve(reader, Box::new(theirs)).ok();
        });
        Self::over(ours)
    }

    fn over(stream: UnixStream) -> Self {
        Self::with_capabilities(stream, json!({}))
    }

    /// A client connected to `hub` that draws decorations.
    fn drawing(hub: &Arc<Hub>) -> Self {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let hub = hub.clone();
        let reader = BufReader::new(theirs.try_clone().unwrap());
        std::thread::spawn(move || {
            hub.serve(reader, Box::new(theirs)).ok();
        });
        Self::with_capabilities(
            ours,
            json!({ "experimental": { "osscode": { "decorations": true } } }),
        )
    }

    fn with_capabilities(stream: UnixStream, capabilities: Value) -> Self {
        let (sender, messages) = mpsc::channel();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        std::thread::spawn(move || {
            while let Ok(Some(message)) = read_message(&mut reader) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        let mut client = Self {
            stream,
            messages,
            pending: Vec::new(),
            next_id: 0,
        };
        let initialized = client.request("initialize", json!({ "capabilities": capabilities }));
        assert!(
            initialized["result"]["capabilities"].is_object(),
            "{initialized}"
        );
        client.notify("initialized", json!({}));
        client
    }

    fn notify(&mut self, method: &str, params: Value) {
        write_message(
            &mut self.stream,
            &json!({ "jsonrpc": "2.0", "method": method, "params": params }),
        )
        .unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        write_message(
            &mut self.stream,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .unwrap();
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(20))
                .expect("an answer");
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            self.pending.push(message);
        }
    }

    fn notification(&mut self, method: &str) -> Value {
        if let Some(at) = self.pending.iter().position(|m| m["method"] == method) {
            return self.pending.remove(at)["params"].clone();
        }
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(20))
                .expect("a notification");
            if message["method"] == method {
                return message["params"].clone();
            }
            self.pending.push(message);
        }
    }

    /// Nothing of `method` arrives in a moment.
    fn none(&mut self, method: &str) -> bool {
        while let Ok(message) = self.messages.recv_timeout(Duration::from_millis(400)) {
            if message["method"] == method {
                return false;
            }
        }
        true
    }

    fn open(&mut self, uri: &str) {
        self.open_with(uri, "x");
    }

    fn open_with(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": uri, "languageId": "plaintext", "version": 1, "text": text } }),
        );
    }

    fn close(&mut self, uri: &str) {
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
    }
}

fn warning(message: &str) -> Diagnostic {
    Diagnostic {
        range: Range::new(Position::new(0, 0), Position::new(0, 1)),
        message: message.into(),
        severity: DiagnosticSeverity::Warning,
        source: None,
        code: None,
        tags: Vec::new(),
    }
}

fn wait_until(condition: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !condition() {
        assert!(std::time::Instant::now() < end, "it never came true");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const A: &str = "file:///w/a.txt";
const B: &str = "file:///w/b.txt";

#[test]
fn diagnostics_go_to_the_clients_that_have_the_document_open() {
    let hub = Hub::new();
    let mut first = Client::connect(&hub);
    let mut second = Client::connect(&hub);
    first.open(A);
    second.open(B);
    // The request answers after the notifications before it were handled.
    first.request("shutdown_probe_not_a_method", json!({}));
    second.request("shutdown_probe_not_a_method", json!({}));

    hub.set_diagnostics(
        "acme.lint",
        "todo",
        &Uri::parse(A).unwrap(),
        &[warning("in a")],
    );
    let published = first.notification("textDocument/publishDiagnostics");
    assert_eq!(published["uri"], A);
    assert_eq!(published["diagnostics"][0]["message"], "in a");
    assert!(
        second.none("textDocument/publishDiagnostics"),
        "the other client does not have a.txt"
    );

    // A document nobody has open still reaches every client.
    hub.set_diagnostics(
        "acme.lint",
        "todo",
        &Uri::parse("file:///w/c.txt").unwrap(),
        &[warning("in c")],
    );
    assert_eq!(
        first.notification("textDocument/publishDiagnostics")["diagnostics"][0]["message"],
        "in c"
    );
    assert_eq!(
        second.notification("textDocument/publishDiagnostics")["diagnostics"][0]["message"],
        "in c"
    );

    // Removing an extension clears what it reported.
    hub.clear_diagnostics("acme.lint", "todo", None);
    assert_eq!(
        first.notification("textDocument/publishDiagnostics")["diagnostics"],
        json!([])
    );
}

#[test]
fn a_client_that_connects_later_gets_what_was_reported_before() {
    let hub = Hub::new();
    hub.set_diagnostics(
        "acme.lint",
        "todo",
        &Uri::parse(A).unwrap(),
        &[warning("early")],
    );
    let mut late = Client::connect(&hub);
    let published = late.notification("textDocument/publishDiagnostics");
    assert_eq!(published["diagnostics"][0]["message"], "early");
}

#[test]
fn a_document_is_open_for_the_runtimes_until_the_last_client_closes_it() {
    let hub = Hub::new();
    let uri = Uri::parse(A).unwrap();
    let mut first = Client::connect(&hub);
    let mut second = Client::connect(&hub);
    first.open(A);
    second.open(A);
    first.request("probe", json!({}));
    second.request("probe", json!({}));
    assert!(hub.is_open(&uri));
    first.close(A);
    first.request("probe", json!({}));
    assert!(hub.is_open(&uri), "the other client still has it");
    second.close(A);
    second.request("probe", json!({}));
    assert!(!hub.is_open(&uri));
    // A client that just leaves closes what it had open.
    first.open(A);
    first.request("probe", json!({}));
    assert!(hub.is_open(&uri));
    first.request("shutdown", Value::Null);
    first.notify("exit", Value::Null);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while hub.is_open(&uri) {
        assert!(
            std::time::Instant::now() < deadline,
            "the document stayed open"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_relay_connects_a_stdio_server_to_a_hub_on_a_socket() {
    let socket: PathBuf =
        std::env::temp_dir().join(format!("hub-relay-{}.sock", std::process::id()));
    std::fs::remove_file(&socket).ok();
    let listener = UnixListener::bind(&socket).unwrap();
    let hub = Hub::new();
    {
        let hub = hub.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = hub.clone();
                std::thread::spawn(move || {
                    let reader = BufReader::new(stream.try_clone().unwrap());
                    hub.serve(reader, Box::new(stream)).ok();
                });
            }
        });
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_native-osscode-lsp"))
        .arg("--connect")
        .arg(&socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    write_message(&mut stdin, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } })).unwrap();
    let answer = read_message(&mut stdout).unwrap().unwrap();
    assert_eq!(
        answer["result"]["serverInfo"]["name"], "native-osscode-lsp",
        "{answer}"
    );
    write_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }),
    )
    .unwrap();
    assert_eq!(
        read_message(&mut stdout).unwrap().unwrap()["result"],
        Value::Null
    );
    write_message(&mut stdin, &json!({ "jsonrpc": "2.0", "method": "exit" })).unwrap();
    // The hub ends the connection on exit; the relay follows.
    assert!(child.wait().unwrap().success());
    std::fs::remove_file(&socket).ok();
}

#[test]
fn a_relay_to_nothing_fails_instead_of_hanging() {
    let status = Command::new(env!("CARGO_BIN_EXE_native-osscode-lsp"))
        .arg("--connect")
        .arg("/nonexistent/hub.sock")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
}

#[test]
fn an_extension_that_starts_after_the_client_is_told_about_the_open_documents() {
    use futures::StreamExt as _;
    use native_osscode_core::ExtensionHost;
    use native_osscode_platform::NativePlatform;
    use native_osscode_runtime::{NodeRuntime, Storage};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let hub = Hub::new();
    let mut client = Client::connect(&hub);
    client.open_with(A, "hello world");
    client.request("probe", json!({}));
    let uri = Uri::parse(A).unwrap();
    assert_eq!(hub.document_text(&uri).as_deref(), Some("hello world"));

    // The extension (a formatter that upper-cases the document it sees)
    // starts only now.
    let (host, mut notifications) = ExtensionHost::launch(
        &NodeRuntime::new(root.join("runtimes/node/host.js")).with_storage(Storage::Session),
        &NativePlatform,
        &root.join("fixtures/language-features"),
    )
    .unwrap();
    std::thread::spawn(move || {
        futures::executor::block_on(async move { while notifications.next().await.is_some() {} });
    });
    futures::executor::block_on(host.activate()).unwrap();
    hub.add_host(
        "native-osscode-host.language-features",
        Arc::new(host),
        Vec::new(),
    );

    let formatted = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": A }, "options": { "tabSize": 2, "insertSpaces": true } }),
    );
    assert_eq!(
        formatted["result"][0]["newText"], "  HELLO WORLD",
        "{formatted}"
    );

    // The hub follows the client's changes, which reach the runtimes first.
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": A, "version": 2 }, "contentChanges": [{ "text": "bye" }] }),
    );
    client.request("probe", json!({}));
    assert_eq!(hub.document_text(&uri).as_deref(), Some("bye"));
    let formatted = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": A }, "options": { "tabSize": 2, "insertSpaces": true } }),
    );
    assert_eq!(formatted["result"][0]["newText"], "  BYE", "{formatted}");
    client.close(A);
    client.request("probe", json!({}));
    assert_eq!(hub.document_text(&uri), None);
}

fn decoration(line: u32) -> Decoration {
    Decoration {
        range: Range::new(Position::new(line, 0), Position::new(line, 1)),
        hover: Vec::new(),
        attachments: DecorationAttachments::default(),
        light: None,
        dark: None,
    }
}

#[test]
fn a_client_that_comes_later_is_told_the_decorations_there_are() {
    let hub = Hub::new();
    let uri = Uri::file("/w/a.txt", false);
    let shown = uri.to_string();
    hub.create_decoration_type("e.a", "1", &DecorationStyle::default());
    // Not open anywhere: nothing is kept.
    hub.set_decorations("e.a", "1", &uri, &[decoration(7)]);

    let mut first = Client::drawing(&hub);
    let created = first.notification("osscode/decorationType");
    assert_eq!(created["type"], "e.a/1");
    first.open(&shown);
    wait_until(|| hub.is_open(&uri));
    hub.set_decorations("e.a", "1", &uri, &[decoration(0), decoration(1)]);
    let set = first.notification("osscode/decorations");
    assert_eq!(set["decorations"].as_array().unwrap().len(), 2);

    let mut second = Client::drawing(&hub);
    assert_eq!(second.notification("osscode/decorationType"), created);
    second.open(&shown);
    assert_eq!(second.notification("osscode/decorations"), set);

    // The extension stopped: its types go, for everyone.
    hub.remove_host("e.a");
    for client in [&mut first, &mut second] {
        let gone = client.notification("osscode/decorationType");
        assert_eq!(gone, json!({ "type": "e.a/1", "style": null }));
    }
}

#[test]
fn a_document_closed_everywhere_has_no_decorations_when_it_opens_again() {
    let hub = Hub::new();
    let uri = Uri::file("/w/a.txt", false);
    let mut client = Client::drawing(&hub);
    hub.create_decoration_type("e.a", "1", &DecorationStyle::default());
    client.open(&uri.to_string());
    wait_until(|| hub.is_open(&uri));
    hub.set_decorations("e.a", "1", &uri, &[decoration(0)]);
    client.notification("osscode/decorations");
    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": uri.to_string() } }),
    );
    wait_until(|| !hub.is_open(&uri));
    client.open(&uri.to_string());
    wait_until(|| hub.is_open(&uri));
    // The next one it hears of is this one.
    hub.set_decorations("e.a", "1", &uri, &[decoration(5)]);
    let set = client.notification("osscode/decorations");
    assert_eq!(set["decorations"][0]["range"]["start"]["line"], 5);
}

#[test]
fn an_extension_that_starts_later_is_told_where_the_cursor_is() {
    let hub = Hub::new();
    let uri = Uri::file("/w/a.txt", false);
    let shown = uri.to_string();
    let mut client = Client::connect(&hub);
    client.open(&shown);
    client.notify("osscode/didChangeActiveEditor", json!({ "active": shown }));
    let start = json!({ "line": 0, "character": 0 });
    let end = json!({ "line": 0, "character": 1 });
    client.notify(
        "osscode/didChangeSelection",
        json!({ "uri": shown, "selections": [{ "anchor": start, "active": end }] }),
    );
    // Answered after what was notified before it.
    client.request("probe", json!({}));

    let host = selection_extension();
    hub.add_host("native-osscode-host.selection", host.clone(), Vec::new());
    assert_eq!(selection_report(&host)["main"], json!([0, 0, 0, 1]));
}

/// `fixtures/selection`, running under Node and activated.
fn selection_extension() -> Arc<native_osscode_core::ExtensionHost> {
    use futures::StreamExt;
    use native_osscode_core::ExtensionHost;
    use native_osscode_platform::NativePlatform;
    use native_osscode_runtime::{NodeRuntime, Storage};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (host, mut notifications) = ExtensionHost::launch(
        &NodeRuntime::new(root.join("runtimes/node/host.js")).with_storage(Storage::Session),
        &NativePlatform,
        &root.join("fixtures/selection"),
    )
    .unwrap();
    std::thread::spawn(move || {
        futures::executor::block_on(async move { while notifications.next().await.is_some() {} });
    });
    futures::executor::block_on(host.activate()).unwrap();
    Arc::new(host)
}

fn selection_report(host: &native_osscode_core::ExtensionHost) -> Value {
    futures::executor::block_on(host.execute_command_returning("selection.report", Vec::new()))
        .unwrap()
        .unwrap()
}

/// An editor that runs the hub itself says what it shows when it shows it: the
/// session that opens the document may come after.
#[test]
fn a_document_shown_before_it_is_open_gets_its_editor_when_it_opens() {
    let hub = Hub::new();
    let host = selection_extension();
    hub.add_host("native-osscode-host.selection", host.clone(), Vec::new());
    let uri = Uri::file("/w/a.txt", false);
    let cursor = |character| vec![Selection::cursor(Position::new(0, character))];
    hub.set_editors(Some(uri.clone()), vec![uri.clone()]);
    hub.set_selections(uri.clone(), cursor(1), None);
    // Not shown, nor open: nobody will ask.
    hub.set_selections(Uri::file("/w/other.txt", false), cursor(1), None);

    let mut client = Client::connect(&hub);
    client.open(&uri.to_string());
    // Answered after what was notified before it.
    client.request("probe", json!({}));
    assert_eq!(selection_report(&host)["main"], json!([0, 1, 0, 1]));

    // Opening it again starts it over, and its editor with it.
    client.open(&uri.to_string());
    client.request("probe", json!({}));
    assert_eq!(selection_report(&host)["main"], json!([0, 0, 0, 0]));
}
