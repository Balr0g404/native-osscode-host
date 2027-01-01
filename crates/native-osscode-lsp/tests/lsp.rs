//! The server end to end: the real binary, a real Node runtime, the host's
//! `language-features` fixture, and a client that speaks LSP on pipes.

use native_osscode_api::workspace::Uri;
use native_osscode_lsp::{read_message, write_message};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn host_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The fixture with `*` as its activation event, in a folder of its own.
fn extension_of(tag: &str, fixture: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("lsp-{tag}-{}", std::process::id()));
    std::fs::remove_dir_all(&directory).ok();
    std::fs::create_dir_all(&directory).unwrap();
    let source = host_root().join("fixtures").join(fixture);
    for file in std::fs::read_dir(&source).unwrap().flatten() {
        if file.file_type().unwrap().is_file() {
            std::fs::copy(file.path(), directory.join(file.file_name())).unwrap();
        }
    }
    if let Ok(media) = std::fs::read_dir(source.join("media")) {
        std::fs::create_dir(directory.join("media")).unwrap();
        for file in media.flatten() {
            std::fs::copy(file.path(), directory.join("media").join(file.file_name())).unwrap();
        }
    }
    let manifest = std::fs::read_to_string(directory.join("package.json"))
        .unwrap()
        .replace("onCommand:languageFeatures.lint", "*");
    std::fs::write(directory.join("package.json"), manifest).unwrap();
    directory
}

struct Client {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    next_id: u64,
    /// Notifications that arrived while waiting for something else.
    pending: Vec<Value>,
    directory: PathBuf,
    /// What this client answers to `workspace/applyEdit`, and what it was
    /// asked.
    apply_edits: bool,
    asked_to_apply: Vec<Value>,
    /// What this client answers to `osscode/ask`, in order (`None`: it does
    /// not answer questions), and what it was asked.
    answers: Vec<Value>,
    questions: Vec<Value>,
}

impl Client {
    fn start(tag: &str) -> Self {
        Self::start_fixture(tag, "language-features")
    }

    fn start_fixture(tag: &str, fixture: &str) -> Self {
        Self::start_with_capabilities(tag, fixture, json!({}))
    }

    /// A client that applies the edits the server asks it to.
    fn start_applying_edits(tag: &str) -> Self {
        let mut client = Self::start_with_capabilities(
            tag,
            "language-features",
            json!({ "workspace": { "applyEdit": true } }),
        );
        client.apply_edits = true;
        client
    }

    fn start_with_capabilities(tag: &str, fixture: &str, capabilities: Value) -> Self {
        Self::start_in(tag, fixture, "file:///w", capabilities)
    }

    /// A client whose one workspace folder is `root`.
    fn start_in(tag: &str, fixture: &str, root: &str, capabilities: Value) -> Self {
        let mut client = Self::start_uninitialized_with(tag, fixture);
        let initialized = client.request(
            "initialize",
            json!({ "rootUri": root, "capabilities": capabilities, "workspaceFolders": [{ "uri": root, "name": "w" }] }),
        );
        assert!(
            initialized["result"]["capabilities"]["documentFormattingProvider"]
                .as_bool()
                .unwrap()
        );
        client.notify("initialized", json!({}));
        client
    }

    fn start_uninitialized(tag: &str) -> Self {
        Self::start_uninitialized_with(tag, "language-features")
    }

    fn start_uninitialized_with(tag: &str, fixture: &str) -> Self {
        Self::spawn(extension_of(tag, fixture))
    }

    /// The server, serving the extension in `directory`.
    fn spawn(directory: PathBuf) -> Self {
        Self::spawn_with(directory, &[])
    }

    /// The server, serving the extension in `directory` and `others`.
    fn spawn_with(directory: PathBuf, others: &[PathBuf]) -> Self {
        let others: Vec<&OsStr> = others
            .iter()
            .flat_map(|other| [OsStr::new("--extension"), other.as_os_str()])
            .collect();
        Self::spawn_given(&directory, &others)
    }

    /// The server with more `arguments`, serving the extension in `directory`.
    fn spawn_given(directory: &Path, arguments: &[&OsStr]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_native-osscode-lsp"))
            .arg("--runtime")
            .arg(host_root().join("runtimes/node/host.js"))
            .arg("--extension")
            .arg(directory)
            .arg("--storage-dir")
            .arg(directory.join(".storage"))
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("the server starts");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(Some(message)) = read_message(&mut stdout) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            messages,
            next_id: 0,
            pending: Vec::new(),
            directory: directory.to_path_buf(),
            apply_edits: false,
            asked_to_apply: Vec::new(),
            answers: Vec::new(),
            questions: Vec::new(),
        }
    }

    fn send(&mut self, message: Value) {
        write_message(&mut self.stdin, &message).unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// The whole response (`result` or `error`).
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(30))
                .expect("the server answers");
            if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
                return message;
            }
            if message["method"] == "osscode/ask" && message.get("id").is_some() {
                self.questions.push(message["params"].clone());
                let result = if self.answers.is_empty() {
                    json!(null)
                } else {
                    self.answers.remove(0)
                };
                self.send(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }));
                continue;
            }
            if message["method"] == "workspace/applyEdit" && message.get("id").is_some() {
                self.asked_to_apply.push(message["params"].clone());
                let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": { "applied": self.apply_edits } });
                self.send(answer);
                continue;
            }
            self.pending.push(message);
        }
    }

    /// The next notification `method` (already received, or yet to come).
    fn notification(&mut self, method: &str) -> Value {
        if let Some(at) = self.pending.iter().position(|m| m["method"] == method) {
            return self.pending.remove(at)["params"].clone();
        }
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(30))
                .expect("a notification comes");
            if message["method"] == method {
                return message["params"].clone();
            }
            self.pending.push(message);
        }
    }

    fn open(&mut self, uri: &str, language: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": uri, "languageId": language, "version": 1, "text": text } }),
        );
    }

    fn at(uri: &str, line: u32, character: u32) -> Value {
        json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": character } })
    }

    fn finish(mut self) {
        let shutdown = self.request("shutdown", Value::Null);
        assert_eq!(shutdown["result"], Value::Null);
        self.notify("exit", Value::Null);
        let status = self.child.wait().unwrap();
        assert!(status.success(), "{status}");
        std::fs::remove_dir_all(&self.directory).ok();
    }
}

const A: &str = "file:///w/a.txt";

#[test]
fn an_extension_formats_the_open_document_with_the_options_asked_for() {
    let mut client = Client::start("format");
    client.open(A, "plaintext", "hello");
    let response = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": A }, "options": { "tabSize": 2, "insertSpaces": true } }),
    );
    assert_eq!(response["result"][0]["newText"], "  HELLO", "{response}");
    // The server's copy follows the client's changes (incremental, then full).
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": A, "version": 2 }, "contentChanges": [
            { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 5 } }, "text": "bye" } ] }),
    );
    let response = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": A }, "options": { "tabSize": 4, "insertSpaces": false } }),
    );
    assert_eq!(response["result"][0]["newText"], "\tBYE", "{response}");
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": A, "version": 3 }, "contentChanges": [{ "text": "full text" }] }),
    );
    let response = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": A }, "options": { "tabSize": 1, "insertSpaces": true } }),
    );
    assert_eq!(response["result"][0]["newText"], " FULL TEXT", "{response}");
    client.finish();
}

#[test]
fn hover_completion_and_definition_come_from_the_extension() {
    let mut client = Client::start("features");
    client.open(A, "plaintext", "x.");

    let hover = client.request("textDocument/hover", Client::at(A, 0, 1));
    let text = hover["result"]["contents"]["value"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        text.contains("word") && text.contains("plain **markdown**"),
        "{hover}"
    );

    let completion = client.request(
        "textDocument/completion",
        json!({ "textDocument": { "uri": A }, "position": { "line": 0, "character": 2 },
                "context": { "triggerKind": 2, "triggerCharacter": "." } }),
    );
    let items = completion["result"]["items"].as_array().unwrap();
    let labels: Vec<_> = items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["alpha", "beta", "gamma"], "{completion}");
    assert_eq!(items[0]["kind"], 14, "Keyword");
    assert_eq!(
        items[0]["insertTextFormat"], 2,
        "`alpha($1)` is a SnippetString: a snippet"
    );
    assert!(
        items[1].get("insertTextFormat").is_none(),
        "plain items stay plain"
    );
    assert_eq!(
        items[0]["detail"], "kind 1:.",
        "VS Code's TriggerCharacter reached the provider"
    );
    assert_eq!(completion["result"]["isIncomplete"], true);

    // alpha and beta come from a provider that can complete them later,
    // gamma's provider has no resolve.
    assert!(items[0]["data"]["t"].is_u64(), "{completion}");
    assert!(items[1]["data"]["t"].is_u64());
    assert!(items[2].get("data").is_none());
    let resolved = client.request("completionItem/resolve", items[0].clone());
    assert_eq!(resolved["result"]["label"], "alpha", "{resolved}");
    assert_eq!(resolved["result"]["documentation"]["value"], "*resolved*");
    assert_eq!(
        resolved["result"]["additionalTextEdits"][0]["newText"],
        "import alpha\n"
    );
    assert_eq!(
        resolved["result"]["insertTextFormat"], 2,
        "what the client already had is kept"
    );
    // An item that is not ours, or whose token is unknown, comes back as it was.
    let foreign = json!({ "label": "x", "data": { "h": "nobody", "p": 1, "t": 1 } });
    assert_eq!(
        client.request("completionItem/resolve", foreign.clone())["result"],
        foreign
    );
    let mut stale = items[0].clone();
    stale["data"]["t"] = json!(999_999);
    assert_eq!(
        client.request("completionItem/resolve", stale.clone())["result"]["label"],
        "alpha"
    );

    let definition = client.request("textDocument/definition", Client::at(A, 0, 0));
    let locations = definition["result"].as_array().unwrap();
    assert_eq!(locations[0]["uri"], A);
    assert_eq!(locations[1]["uri"], "file:///elsewhere/other.txt");
    client.finish();
}

#[test]
fn diagnostics_an_extension_pushes_reach_the_client_and_clear() {
    let mut client = Client::start("diagnostics");
    client.open(A, "plaintext", "fine\nTODO: fix");
    let lint = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.lint" }),
    );
    assert_eq!(lint["result"], Value::Null, "{lint}");
    let published = client.notification("textDocument/publishDiagnostics");
    assert_eq!(published["uri"], A);
    let diagnostic = &published["diagnostics"][0];
    assert_eq!(diagnostic["message"], "TODO left in the text");
    assert_eq!(diagnostic["severity"], 2);
    assert_eq!(diagnostic["source"], "todo-lint");
    assert_eq!(diagnostic["code"], "42");
    assert_eq!(diagnostic["tags"], json!([1]));
    assert_eq!(
        diagnostic["range"]["start"],
        json!({ "line": 1, "character": 0 })
    );

    client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.clear" }),
    );
    let cleared = client.notification("textDocument/publishDiagnostics");
    assert_eq!(cleared["diagnostics"], json!([]));
    client.finish();
}

#[test]
fn bad_requests_get_errors_and_the_server_stays_up() {
    let mut client = Client::start("errors");
    let unknown = client.request("textDocument/madeUp", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);
    let not_open = client.request(
        "textDocument/hover",
        Client::at("file:///w/never.txt", 0, 0),
    );
    assert_eq!(not_open["error"]["code"], -32602);
    let no_command = client.request(
        "workspace/executeCommand",
        json!({ "command": "nobody.registered" }),
    );
    assert_eq!(no_command["error"]["code"], -32602);
    let no_position = client.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": A } }),
    );
    assert_eq!(no_position["error"]["code"], -32602);
    // A language nobody handles: null, not an error.
    client.open("file:///w/b.rs", "rust", "fn main() {}");
    let formatted = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": "file:///w/b.rs" }, "options": { "tabSize": 4, "insertSpaces": true } }),
    );
    assert_eq!(formatted["result"], Value::Null, "{formatted}");
    // Closing forgets the document.
    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": "file:///w/b.rs" } }),
    );
    let closed = client.request("textDocument/hover", Client::at("file:///w/b.rs", 0, 0));
    assert_eq!(closed["error"]["code"], -32602);
    client.finish();
}

fn format_params(uri: &str, tab_size: u64) -> Value {
    json!({ "textDocument": { "uri": uri }, "options": { "tabSize": tab_size, "insertSpaces": true } })
}

#[test]
fn a_change_that_cannot_be_applied_never_becomes_a_full_replace() {
    let mut client = Client::start("desync");
    client.open(A, "plaintext", "hello");
    // A malformed range: not "replace everything".
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": A, "version": 2 }, "contentChanges": [
            { "range": { "start": { "line": -1, "character": 0 }, "end": {} }, "text": "garbage" } ] }),
    );
    let refused = client.request("textDocument/formatting", format_params(A, 2));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    // Opening it again puts both sides back in step.
    client.open(A, "plaintext", "again");
    let formatted = client.request("textDocument/formatting", format_params(A, 2));
    assert_eq!(formatted["result"][0]["newText"], "  AGAIN", "{formatted}");
    // Opening an open document starts it over, rather than being ignored.
    client.open(A, "plaintext", "third");
    let formatted = client.request("textDocument/formatting", format_params(A, 2));
    assert_eq!(formatted["result"][0]["newText"], "  THIRD", "{formatted}");
    client.finish();
}

#[test]
fn range_formatting_needs_its_range_and_tab_sizes_are_bounded() {
    let mut client = Client::start("ranges");
    client.open(A, "plaintext", "hello");
    let no_range = client.request("textDocument/rangeFormatting", format_params(A, 2));
    assert_eq!(no_range["error"]["code"], -32602, "{no_range}");
    let huge = client.request("textDocument/formatting", format_params(A, 4_000_000_000));
    let text = huge["result"][0]["newText"].as_str().unwrap();
    assert_eq!(
        text.len(),
        64 + "HELLO".len(),
        "the tab size is clamped to 64"
    );
    client.finish();
}

#[test]
fn the_protocol_order_is_enforced() {
    let mut client = Client::start_uninitialized("order");
    let early = client.request("textDocument/hover", Client::at(A, 0, 0));
    assert_eq!(early["error"]["code"], -32002, "{early}");
    let first = client.request("initialize", json!({ "capabilities": {} }));
    assert!(first["result"]["capabilities"].is_object());
    let second = client.request("initialize", json!({ "capabilities": {} }));
    assert_eq!(second["error"]["code"], -32600, "{second}");
    // A request after shutdown is refused.
    client.request("shutdown", Value::Null);
    let late = client.request("textDocument/hover", Client::at(A, 0, 0));
    assert_eq!(late["error"]["code"], -32600, "{late}");
    client.notify("exit", Value::Null);
    assert!(client.child.wait().unwrap().success());
    std::fs::remove_dir_all(&client.directory).ok();
}

#[test]
fn leaving_without_a_shutdown_is_an_error_exit() {
    let mut client = Client::start("noshutdown");
    client.notify("exit", Value::Null);
    assert_eq!(client.child.wait().unwrap().code(), Some(1));
    std::fs::remove_dir_all(&client.directory).ok();

    // So is a connection that just closes.
    let mut client = Client::start("eof");
    drop(std::mem::replace(
        &mut client.stdin,
        Command::new("true")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap()
            .stdin
            .take()
            .unwrap(),
    ));
    assert_eq!(client.child.wait().unwrap().code(), Some(1));
    std::fs::remove_dir_all(&client.directory).ok();
}

#[test]
fn documents_are_named_to_the_client_the_way_it_wrote_them() {
    let mut client = Client::start("uris");
    // The host's own spelling of this uri is `file:///c%3A/w/a.txt`.
    let written = "file:///C:/w/a.txt";
    client.open(written, "plaintext", "TODO: now");
    client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.lint" }),
    );
    let published = client.notification("textDocument/publishDiagnostics");
    assert_eq!(published["uri"], written, "{published}");
    let definition = client.request("textDocument/definition", Client::at(written, 0, 0));
    assert_eq!(definition["result"][0]["uri"], written, "{definition}");
    client.finish();
}

#[test]
fn navigation_symbols_rename_and_hints_come_from_the_extension() {
    let mut client = Client::start_fixture("more", "language-more");
    client.open(A, "plaintext", "word one\nsecond line\nthird");
    let at = |line: u32, character: u32| Client::at(A, line, character);

    let declaration = client.request("textDocument/declaration", at(1, 3));
    assert_eq!(declaration["result"][0]["uri"], A, "{declaration}");
    assert_eq!(
        declaration["result"][0]["range"]["start"],
        json!({ "line": 1, "character": 0 })
    );
    let implementation = client.request("textDocument/implementation", at(0, 0));
    assert_eq!(
        implementation["result"][0]["uri"], "file:///work/other.txt",
        "{implementation}"
    );
    let type_definition = client.request("textDocument/typeDefinition", at(0, 0));
    assert_eq!(
        type_definition["result"][0]["uri"], "file:///work/other.txt",
        "{type_definition}"
    );

    let with = client.request(
        "textDocument/references",
        json!({ "textDocument": { "uri": A }, "position": { "line": 0, "character": 0 }, "context": { "includeDeclaration": true } }),
    );
    let without = client.request(
        "textDocument/references",
        json!({ "textDocument": { "uri": A }, "position": { "line": 0, "character": 0 }, "context": { "includeDeclaration": false } }),
    );
    assert_eq!(with["result"].as_array().unwrap().len(), 2, "{with}");
    assert_eq!(without["result"].as_array().unwrap().len(), 1, "{without}");

    let highlights = client.request("textDocument/documentHighlight", at(0, 0));
    assert_eq!(highlights["result"][0]["kind"], 1, "Text");
    assert_eq!(highlights["result"][1]["kind"], 3, "Write");

    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": A } }),
    );
    assert_eq!(symbols["result"][0]["name"], "Outer", "{symbols}");
    assert_eq!(
        symbols["result"][0]["kind"], 5,
        "Class is 4 in VS Code and 5 in LSP"
    );
    assert_eq!(symbols["result"][0]["children"][0]["name"], "inner");
    let workspace = client.request("workspace/symbol", json!({ "query": "ab" }));
    assert_eq!(workspace["result"][0]["name"], "match:ab", "{workspace}");
    assert_eq!(
        workspace["result"][0]["location"]["uri"],
        "file:///work/other.txt"
    );

    let folding = client.request(
        "textDocument/foldingRange",
        json!({ "textDocument": { "uri": A } }),
    );
    let folds = folding["result"].as_array().unwrap();
    assert_eq!(folds.len(), 2, "the inverted range is dropped: {folding}");
    assert_eq!(folds[0]["kind"], "region");
    let selection = client.request(
        "textDocument/selectionRange",
        json!({ "textDocument": { "uri": A }, "positions": [{ "line": 0, "character": 2 }] }),
    );
    assert_eq!(
        selection["result"][0]["range"]["end"]["character"], 3,
        "{selection}"
    );
    assert_eq!(
        selection["result"][0]["parent"]["range"]["end"]["character"], 80,
        "the wider range is the parent"
    );
    let links = client.request(
        "textDocument/documentLink",
        json!({ "textDocument": { "uri": A } }),
    );
    assert_eq!(
        links["result"][0]["target"], "https://example.com/a",
        "{links}"
    );

    let renamable = client.request("textDocument/prepareRename", at(0, 1));
    assert_eq!(renamable["result"]["placeholder"], "word", "{renamable}");
    let nothing = client.request("textDocument/prepareRename", at(1, 1));
    assert_eq!(nothing["result"], Value::Null, "{nothing}");
    let renamed = client.request(
        "textDocument/rename",
        json!({ "textDocument": { "uri": A }, "position": { "line": 0, "character": 1 }, "newName": "term" }),
    );
    assert_eq!(
        renamed["result"]["changes"][A][0]["newText"], "term",
        "{renamed}"
    );

    let help = client.request(
        "textDocument/signatureHelp",
        json!({ "textDocument": { "uri": A }, "position": { "line": 0, "character": 1 }, "context": { "triggerCharacter": ",", "isRetrigger": true } }),
    );
    assert_eq!(help["result"]["activeParameter"], 1, "{help}");
    assert_eq!(
        help["result"]["signatures"][0]["parameters"][1]["label"],
        json!([5, 6])
    );
    let lenses = client.request(
        "textDocument/codeLens",
        json!({ "textDocument": { "uri": A } }),
    );
    assert_eq!(lenses["result"][0]["command"]["title"], "Run", "{lenses}");
    let hints = client.request(
        "textDocument/inlayHint",
        json!({ "textDocument": { "uri": A }, "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 3, "character": 0 } } }),
    );
    assert_eq!(
        hints["result"][0]["position"],
        json!({ "line": 2, "character": 4 }),
        "{hints}"
    );
    assert_eq!(hints["result"][0]["kind"], 1, "Type");
    assert_eq!(hints["result"][0]["paddingLeft"], true);
    client.finish();
}

/// An extension whose activation takes `delay_ms`.
fn slow_extension(tag: &str, delay_ms: u32) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("lsp-{tag}-{}", std::process::id()));
    std::fs::remove_dir_all(&directory).ok();
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("package.json"),
        r#"{ "name": "slow", "publisher": "acme", "version": "1.0.0", "main": "./extension.js",
             "engines": { "vscode": "^1.80.0" }, "activationEvents": ["onLanguage:plaintext"] }"#,
    )
    .unwrap();
    std::fs::write(
        directory.join("extension.js"),
        format!(
            "exports.activate = () => new Promise((resolve) => setTimeout(resolve, {delay_ms}));"
        ),
    )
    .unwrap();
    directory
}

#[test]
fn a_slow_activation_does_not_stop_the_server_from_answering() {
    let mut client = Client::spawn(slow_extension("slow", 3000));
    let initialized = client.request("initialize", json!({ "capabilities": {} }));
    assert!(initialized["result"]["capabilities"].is_object());
    client.notify("initialized", json!({}));
    // This activates the extension, which takes three seconds.
    client.open(A, "plaintext", "x");
    let started = std::time::Instant::now();
    let shutdown = client.request("shutdown", Value::Null);
    assert_eq!(shutdown["result"], Value::Null);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "shutdown waited {:?} for the activation",
        started.elapsed()
    );
    client.notify("exit", Value::Null);
    assert!(client.child.wait().unwrap().success());
    std::fs::remove_dir_all(&client.directory).ok();
}

#[test]
fn requests_still_see_the_documents_in_the_order_the_client_sent_them() {
    // The activation is slow, and the client does not wait for it: the
    // document, a change, and a request come one after the other.
    let mut client = Client::spawn(slow_extension("ordered", 1500));
    client.request("initialize", json!({ "capabilities": {} }));
    client.notify("initialized", json!({}));
    client.open(A, "plaintext", "one");
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": A, "version": 2 }, "contentChanges": [{ "text": "two" }] }),
    );
    // Asked before the open was handled: answered once it is, about the text
    // the client had then (no formatter here: null, not "not open").
    let formatted = client.request("textDocument/formatting", format_params(A, 2));
    assert_eq!(formatted["result"], Value::Null, "{formatted}");
    assert!(formatted.get("error").is_none(), "{formatted}");
    client.finish();
}

#[test]
fn selection_range_positions_are_checked_not_skipped() {
    let mut client = Client::start_fixture("selection", "language-more");
    client.open(A, "plaintext", "word");
    let malformed = client.request(
        "textDocument/selectionRange",
        json!({ "textDocument": { "uri": A }, "positions": [{ "line": 0, "character": 1 }, { "line": "x" }] }),
    );
    assert_eq!(malformed["error"]["code"], -32602, "{malformed}");
    let many: Vec<Value> = (0..101)
        .map(|n| json!({ "line": 0, "character": n }))
        .collect();
    let too_many = client.request(
        "textDocument/selectionRange",
        json!({ "textDocument": { "uri": A }, "positions": many }),
    );
    assert_eq!(too_many["error"]["code"], -32602, "{too_many}");
    let two = client.request(
        "textDocument/selectionRange",
        json!({ "textDocument": { "uri": A }, "positions": [{ "line": 0, "character": 1 }, { "line": 0, "character": 3 }] }),
    );
    assert_eq!(
        two["result"].as_array().unwrap().len(),
        2,
        "one answer per position: {two}"
    );
    client.finish();
}

#[test]
fn what_a_command_returns_is_the_result_of_execute_command() {
    let mut client = Client::start("command-result");
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.answer", "arguments": ["x"] }),
    );
    // JSON data goes back; a function in it does not.
    assert_eq!(
        response["result"],
        json!({ "answer": 42, "list": [1, 2], "extra": "x" }),
        "{response}"
    );
    let nothing = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.nothing" }),
    );
    assert_eq!(nothing["result"], Value::Null, "{nothing}");
    client.finish();
}

#[test]
fn an_extension_edits_documents_through_the_client() {
    let mut client = Client::start_applying_edits("apply-edit");
    client.open(A, "plaintext", "body");
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.insertHeader", "arguments": ["// hi\n"] }),
    );
    assert_eq!(response["result"], json!({ "applied": true }), "{response}");
    assert_eq!(client.asked_to_apply.len(), 1);
    let edit = &client.asked_to_apply[0]["edit"]["changes"][A][0];
    assert_eq!(edit["newText"], "// hi\n");
    assert_eq!(edit["range"]["start"], json!({ "line": 0, "character": 0 }));
    client.finish();
}

/// A client that applies edits and, of the file operations, `operations`.
fn client_of_files(tag: &str, operations: &[&str]) -> Client {
    let mut client = Client::start_with_capabilities(
        tag,
        "language-features",
        json!({ "workspace": {
            "applyEdit": true,
            "workspaceEdit": { "resourceOperations": operations },
        } }),
    );
    client.apply_edits = true;
    client.open(A, "plaintext", "body");
    client
}

#[test]
fn an_extension_creates_renames_and_deletes_files_through_the_client() {
    let mut client = client_of_files("files", &["create", "rename", "delete"]);
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.files", "arguments": ["h\u{e9}llo"] }),
    );
    assert_eq!(response["result"], json!({ "applied": true }), "{response}");
    let insert = |uri: &str, text: &str| {
        json!({
            "textDocument": { "uri": uri, "version": null },
            "edits": [{ "newText": text, "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 0 },
            } }],
        })
    };
    assert_eq!(
        client.asked_to_apply[0]["edit"],
        json!({ "documentChanges": [
            insert(A, "moved "),
            {
                "kind": "create", "uri": "file:///w/new.txt",
                "options": { "overwrite": true, "ignoreIfExists": false },
            },
            insert("file:///w/new.txt", "h\u{e9}llo"),
            {
                "kind": "rename", "oldUri": A, "newUri": "file:///w/moved.txt",
                "options": { "overwrite": false, "ignoreIfExists": false },
            },
            {
                "kind": "delete", "uri": "file:///w/old",
                "options": { "recursive": true, "ignoreIfNotExists": false },
            },
            insert("file:///w/other.txt", "see moved.txt "),
        ] })
    );
    client.finish();
}

#[test]
fn a_client_that_does_not_do_all_of_an_edit_is_not_asked() {
    let mut client = client_of_files("files-some", &["create", "rename"]);
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.files", "arguments": ["text"] }),
    );
    assert_eq!(
        response["result"],
        json!({ "applied": false }),
        "{response}"
    );
    assert!(client.asked_to_apply.is_empty());
    client.finish();
}

#[test]
fn without_a_client_that_applies_edits_an_extension_is_told_no() {
    let mut client = Client::start("apply-edit-refused");
    client.open(A, "plaintext", "body");
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.insertHeader", "arguments": ["// hi\n"] }),
    );
    assert_eq!(
        response["result"],
        json!({ "applied": false }),
        "{response}"
    );
    assert!(client.asked_to_apply.is_empty(), "it was never asked");
    client.finish();
}

#[test]
fn a_client_that_refuses_the_edit_makes_it_fail_for_the_extension() {
    let mut client = Client::start_applying_edits("apply-edit-declined");
    client.apply_edits = false;
    client.open(A, "plaintext", "body");
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.insertHeader", "arguments": ["x"] }),
    );
    assert_eq!(
        response["result"],
        json!({ "applied": false }),
        "{response}"
    );
    assert_eq!(client.asked_to_apply.len(), 1);
    client.finish();
}

#[test]
fn the_person_is_asked_through_the_client_and_the_extension_gets_the_answers() {
    let mut client = Client::start_with_capabilities(
        "asks",
        "language-features",
        json!({ "experimental": { "osscode": { "asks": true } } }),
    );
    client.answers = vec![
        json!({ "text": "Ada" }),
        json!({ "choices": [1] }),
        json!({ "choices": [0] }),
    ];
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.ask" }),
    );
    assert_eq!(
        response["result"],
        json!({ "name": "Ada", "pick": "beta", "button": "Yes" }),
        "{response}"
    );
    let kinds: Vec<&str> = client
        .questions
        .iter()
        .map(|question| question["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["input_box", "quick_pick", "message"]);
    assert_eq!(client.questions[0]["prompt"], "Name?");
    assert_eq!(client.questions[1]["items"][1]["label"], "beta");
    assert_eq!(client.questions[2]["items"], json!(["Yes", "No"]));
    assert_eq!(client.questions[2]["answer"], "choices");
    client.finish();
}

#[test]
fn a_message_without_buttons_is_a_notification_even_for_a_client_that_answers() {
    let mut client = Client::start_with_capabilities(
        "notify",
        "language-features",
        json!({ "experimental": { "osscode": { "asks": true } } }),
    );
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.notify" }),
    );
    assert_eq!(response["result"], "sent", "{response}");
    let shown = client.notification("window/showMessage");
    assert!(
        shown["message"]
            .as_str()
            .unwrap()
            .contains("just so you know"),
        "{shown}"
    );
    assert!(client.questions.is_empty(), "{:?}", client.questions);
    client.finish();
}

#[test]
fn a_client_that_does_not_say_it_answers_is_not_asked() {
    let mut client = Client::start("no-asks");
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.ask" }),
    );
    // Dismissed: no name, no choice; the message falls back to a notification.
    assert_eq!(
        response["result"],
        json!({ "name": null, "pick": null, "button": null }),
        "{response}"
    );
    assert!(client.questions.is_empty());
    client.finish();
}

#[test]
fn a_client_that_gives_up_leaves_the_extension_with_a_dismissal() {
    let mut client = Client::start_with_capabilities(
        "asks-null",
        "language-features",
        json!({ "experimental": { "osscode": { "asks": true } } }),
    );
    // No scripted answers: the client answers null each time.
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "languageFeatures.ask" }),
    );
    assert_eq!(
        response["result"],
        json!({ "name": null, "pick": null, "button": null }),
        "{response}"
    );
    assert_eq!(client.questions.len(), 3);
    client.finish();
}

#[test]
fn an_added_folder_can_start_an_extension_that_waits_for_a_file() {
    let with = std::env::temp_dir().join(format!("lsp-added-with-{}", std::process::id()));
    let without = std::env::temp_dir().join(format!("lsp-added-without-{}", std::process::id()));
    for directory in [&with, &without] {
        std::fs::remove_dir_all(directory).ok();
        std::fs::create_dir_all(directory.join("deep")).unwrap();
    }
    std::fs::write(with.join("deep/here.marker"), "").unwrap();
    let uri =
        |path: &std::path::Path| Uri::file(&path.display().to_string(), cfg!(windows)).to_string();
    let mut client = Client::start_in("added", "workspace-contains", &uri(&without), json!({}));
    let asked = || json!({ "command": "workspaceContains.alive" });
    let response = client.request("workspace/executeCommand", asked());
    assert!(
        response.get("error").is_some(),
        "not started yet: {response}"
    );
    client.notify(
        "workspace/didChangeWorkspaceFolders",
        json!({ "event": { "added": [{ "uri": uri(&with), "name": "more" }], "removed": [] } }),
    );
    let response = client.request("workspace/executeCommand", asked());
    assert_eq!(response["result"], "alive", "{response}");
    client.finish();
    std::fs::remove_dir_all(with).ok();
    std::fs::remove_dir_all(without).ok();
}

#[test]
fn an_extension_that_waits_for_a_file_starts_when_the_workspace_has_it() {
    let with = std::env::temp_dir().join(format!("lsp-contains-with-{}", std::process::id()));
    let without = std::env::temp_dir().join(format!("lsp-contains-without-{}", std::process::id()));
    for directory in [&with, &without] {
        std::fs::remove_dir_all(directory).ok();
        std::fs::create_dir_all(directory.join("deep")).unwrap();
    }
    std::fs::write(with.join("deep/here.marker"), "").unwrap();

    let uri =
        |path: &std::path::Path| Uri::file(&path.display().to_string(), cfg!(windows)).to_string();
    let mut client = Client::start_in("contains", "workspace-contains", &uri(&with), json!({}));
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "workspaceContains.alive" }),
    );
    assert_eq!(response["result"], "alive", "{response}");
    client.finish();

    let mut client = Client::start_in(
        "contains-not",
        "workspace-contains",
        &uri(&without),
        json!({}),
    );
    let response = client.request(
        "workspace/executeCommand",
        json!({ "command": "workspaceContains.alive" }),
    );
    assert!(
        response["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("no extension registered")),
        "never activated: {response}"
    );
    client.finish();
    std::fs::remove_dir_all(with).ok();
    std::fs::remove_dir_all(without).ok();
}

const DRAWS: &str = r#"{ "experimental": { "osscode": { "decorations": true } } }"#;

/// The next `count` notifications `method`, in order.
fn notifications(client: &mut Client, method: &str, count: usize) -> Vec<Value> {
    (0..count).map(|_| client.notification(method)).collect()
}

#[test]
fn a_client_that_draws_gets_the_decorations_of_its_active_editor() {
    let capabilities = serde_json::from_str(DRAWS).unwrap();
    let mut client = Client::start_with_capabilities("decorations", "decorations", capabilities);
    let types = notifications(&mut client, "osscode/decorationType", 2);
    let todo = &types[0];
    assert_eq!(
        todo["type"],
        "native-osscode-host.decorations/TextEditorDecorationType1"
    );
    let style = &todo["style"];
    assert_eq!(style["background_color"], "#ff000080");
    assert_eq!(
        style["color"],
        json!({ "theme": "editorWarning.foreground" })
    );
    assert_eq!(style["grows_at_end"], false);
    assert_eq!(style["light"], json!({ "background_color": "#ffeeee" }));
    assert_eq!(style["dark"]["before"]["content_text"], ">");
    assert_eq!(types[1]["style"]["whole_line"], true);

    // The uri comes back as the client writes it.
    let uri = "file:///w/a%2Db.txt";
    client.open(uri, "plaintext", "a TODO");
    client.notify("osscode/didChangeActiveEditor", json!({ "active": uri }));
    let set = notifications(&mut client, "osscode/decorations", 2);
    assert_eq!(
        set[0],
        json!({
            "uri": uri,
            "type": todo["type"],
            "decorations": [{
                "range": { "start": { "line": 0, "character": 2 }, "end": { "line": 0, "character": 6 } },
            }],
        })
    );
    let line = &set[1]["decorations"][0];
    assert_eq!(line["after"]["content_text"], "first");
    assert_eq!(line["dark"]["after"]["color"], "#eeeeee");
    assert_eq!(line["hover"][0]["value"], "**to do**");

    client.request(
        "workspace/executeCommand",
        json!({ "command": "decorations.clear" }),
    );
    for cleared in notifications(&mut client, "osscode/decorations", 2) {
        assert_eq!(cleared["decorations"], json!([]));
    }
    client.request(
        "workspace/executeCommand",
        json!({ "command": "decorations.dispose" }),
    );
    for gone in notifications(&mut client, "osscode/decorationType", 2) {
        assert_eq!(gone["style"], Value::Null);
    }
    client.finish();
}

#[test]
fn a_client_that_does_not_draw_hears_nothing_of_decorations() {
    let mut client = Client::start_fixture("no-decorations", "decorations");
    let uri = "file:///w/a.txt";
    client.open(uri, "plaintext", "a TODO");
    client.notify("osscode/didChangeActiveEditor", json!({ "active": uri }));
    let reply = client.request(
        "workspace/executeCommand",
        json!({ "command": "decorations.decorate" }),
    );
    assert_eq!(reply["error"], Value::Null);
    let told = |message: &Value| {
        message["method"]
            .as_str()
            .is_some_and(|method| method.starts_with("osscode/"))
    };
    assert!(!client.pending.iter().any(told), "{:?}", client.pending);
    client.finish();
}

#[test]
fn an_extension_reads_and_moves_the_cursor_of_the_client() {
    let mut client = Client::start_with_capabilities(
        "cursor",
        "selection",
        json!({ "experimental": { "osscode": { "asks": true } } }),
    );
    let run = |client: &mut Client, command: &str, arguments: Value| {
        let response = client.request(
            "workspace/executeCommand",
            json!({ "command": format!("selection.{command}"), "arguments": arguments }),
        );
        assert_eq!(response["error"], Value::Null, "{response}");
        response["result"].clone()
    };
    let uri = "file:///w/a.txt";
    let at = |line: u32, character: u32| json!({ "line": line, "character": character });
    client.open(uri, "plaintext", "one\ntwo");
    client.notify("osscode/didChangeActiveEditor", json!({ "active": uri }));
    client.notify(
        "osscode/didChangeSelection",
        json!({
            "uri": uri,
            "selections": [{ "anchor": at(1, 2), "active": at(0, 1) }],
            "kind": "mouse",
        }),
    );
    // Malformed, or of a document that is not open: ignored as a whole.
    let here = json!({ "anchor": at(0, 0), "active": at(0, 0) });
    for params in [
        json!({ "uri": uri, "selections": [here, { "anchor": at(0, 0) }] }),
        json!({ "uri": uri, "selections": [] }),
        json!({ "uri": uri }),
        json!({ "uri": "file:///w/b.txt", "selections": [here] }),
    ] {
        client.notify("osscode/didChangeSelection", params);
    }
    let report = run(&mut client, "report", json!([]));
    assert_eq!(report["main"], json!([1, 2, 0, 1]));
    assert_eq!(report["events"], json!([[true, 2, [1, 2, 0, 1]]]));

    client.answers = vec![json!({ "done": true })];
    run(&mut client, "select", json!([[[0, 3, 0, 0]]]));
    // The question may come after the answer: some more round trips.
    for _ in 0..200 {
        if !client.questions.is_empty() {
            break;
        }
        run(&mut client, "report", json!([]));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        client.questions,
        [json!({
            "extension": "native-osscode-host.selection",
            "kind": "select",
            "answer": "done",
            "uri": uri,
            "selections": [{ "anchor": at(0, 3), "active": at(0, 0) }],
        })]
    );
    client.finish();
}

const GARDEN: &str = "native-osscode-host.trees";

/// Until the view is as `done` says, or 30 s pass.
fn tree_view(client: &mut Client, view: &str, done: impl Fn(&Value) -> bool) -> Value {
    loop {
        let told = client.notification("osscode/treeView");
        if told["view"] == view && done(&told["state"]) {
            return told["state"].clone();
        }
    }
}

#[test]
fn a_client_that_shows_trees_gets_their_items_and_says_what_the_person_does() {
    let capabilities = json!({ "experimental": { "osscode": { "trees": true } } });
    let mut client = Client::start_with_capabilities("trees", "trees", capabilities);
    // From the manifest: nothing started the extension yet.
    let declared = tree_view(&mut client, "garden.plants", |_| true);
    assert_eq!(declared["title"], "Plants");
    assert_eq!(declared["container"]["title"], "Garden");
    let icon = declared["container"]["icon"]["dark"].as_str().unwrap();
    assert!(
        icon.starts_with("file://") && icon.ends_with("/garden.svg"),
        "{icon}"
    );
    let simple = tree_view(&mut client, "garden.simple", |_| true);
    assert_eq!(simple["container"]["id"], "explorer");
    assert_eq!(
        (&simple["visible"], &declared["visible"]),
        (&json!(false), &json!(true))
    );

    let of = |more: Value| {
        let mut params = json!({ "extension": GARDEN, "view": "garden.plants" });
        let fields = more.as_object().unwrap().clone();
        params.as_object_mut().unwrap().extend(fields);
        params
    };
    // Showing it starts the extension.
    client.notify(
        "osscode/didChangeTree",
        of(json!({ "event": { "kind": "visible", "visible": true } })),
    );
    let roots = client.request("osscode/treeChildren", of(json!({})));
    assert_eq!(
        roots["result"][0],
        json!({
            "handle": "1/trees",
            "label": "trees",
            "description": "2 plants",
            "icon": { "theme": "folder", "color": "charts.green" },
            "state": "collapsed",
        })
    );
    let state = tree_view(&mut client, "garden.plants", |state| {
        state["title"] == "My plants"
    });
    assert_eq!(state["badge"]["value"], 4);
    assert_eq!(state["container"]["id"], "garden");

    let trees = client.request("osscode/treeChildren", of(json!({ "item": "1/trees" })));
    let oak = trees["result"][0].clone();
    assert_eq!(oak["tooltip"]["kind"], "plaintext");
    assert_eq!(
        (&oak["checked"], &oak["state"]),
        (&json!(false), &json!("leaf"))
    );
    let handle = oak["handle"].clone();
    for event in [
        json!({ "kind": "selected", "items": [handle] }),
        json!({ "kind": "selected", "items": "all" }),
    ] {
        client.notify("osscode/didChangeTree", of(json!({ "event": event })));
    }
    for more in [
        json!({ "item": handle }),
        json!({ "item": handle, "command": "garden.water", "selected": [handle] }),
    ] {
        let done = client.request("osscode/treeExecute", of(more));
        assert_eq!(done["error"], Value::Null, "{done}");
    }
    let resolved = client.request("osscode/treeItem", of(json!({ "item": handle })));
    assert_eq!(resolved["result"], oak);
    let log = client.request(
        "workspace/executeCommand",
        json!({ "command": "garden.log" }),
    );
    assert_eq!(
        log["result"]["log"],
        json!([
            ["visible", true, true],
            ["selected", ["oak"], ["oak"]],
            ["picked", "oak", 7],
            ["watered", "oak", ["oak"]],
        ])
    );

    let change = |client: &mut Client, what: &str| {
        client.request(
            "workspace/executeCommand",
            json!({ "command": "garden.change", "arguments": [what] }),
        )
    };
    change(&mut client, "rename");
    let changed = loop {
        let changed = client.notification("osscode/treeChanged");
        if changed["items"] != Value::Null {
            break changed;
        }
    };
    assert_eq!(changed["items"][0]["handle"], "1/trees");
    change(&mut client, "reveal");
    let reveal = client.notification("osscode/treeReveal");
    assert_eq!(reveal["path"][1]["label"], "rose");
    assert_eq!(
        (&reveal["select"], &reveal["expand"]),
        (&json!(true), &json!(3))
    );

    // Menus, as their conditions stand.
    let menu = |client: &mut Client, more: Value| {
        let reply = client.request("osscode/treeMenu", of(more));
        reply["result"].clone()
    };
    let title = menu(&mut client, json!({}));
    assert_eq!(title.as_array().unwrap().len(), 1, "{title}");
    assert_eq!(
        (&title[0]["command"], &title[0]["group"]),
        (&json!("garden.sow"), &json!("navigation"))
    );
    assert!(title[0]["icon"]["dark"]
        .as_str()
        .unwrap()
        .ends_with("/d.svg"));
    assert_eq!(menu(&mut client, json!({ "item": "1/trees" })), json!([]));
    let plant = json!({ "item": handle, "context": "plant" });
    let entries = menu(&mut client, plant.clone());
    assert_eq!(
        entries,
        json!([
            {
                "title": "Water",
                "icon": { "theme": "beaker" },
                "group": "inline",
                "command": "garden.water",
                "enabled": true,
            },
            {
                "title": "More",
                "entries": [{ "title": "Garden: what happened", "command": "garden.log", "enabled": true }],
            },
        ])
    );
    client.notify(
        "workspace/didChangeConfiguration",
        json!({ "settings": { "garden": { "canCut": true } } }),
    );
    change(&mut client, "dry");
    let simple = tree_view(&mut client, "garden.simple", |state| {
        state["visible"] == true
    });
    assert_eq!(simple["title"], "Simple");
    let entries = menu(&mut client, plant);
    assert_eq!(entries[0]["enabled"], false);
    assert_eq!(entries[1]["entries"][0]["title"], "Cut");
    change(&mut client, "rain");
    tree_view(&mut client, "garden.simple", |state| {
        state["visible"] == false
    });

    // A declared view stays listed when the extension lets go of it.
    change(&mut client, "dispose");
    assert_eq!(
        tree_view(&mut client, "garden.simple", |_| true)["title"],
        "Simple"
    );
    let missing = client.request(
        "osscode/treeChildren",
        json!({ "extension": "a.b", "view": "c" }),
    );
    assert_eq!(missing["error"]["code"], -32602);
    client.finish();
}

#[test]
fn a_client_shows_the_status_bar_and_the_progress_of_extensions() {
    let capabilities = json!({
        "window": { "workDoneProgress": true },
        "experimental": { "osscode": { "status": true } },
    });
    let mut client = Client::start_with_capabilities("status", "status", capabilities);
    let told = client.notification("osscode/statusItem");
    assert_eq!(told["extension"], "native-osscode-host.status");
    assert_eq!(
        told["state"],
        json!({
            "text": "$(check) fine",
            "name": "Main",
            "tooltip": { "kind": "markdown", "value": "**all** fine" },
            "color": { "theme": "charts.green" },
            "command": "status.click",
            "alignment": "right",
            "priority": 10.5,
        })
    );
    let run = |client: &mut Client, what: &str| {
        let params = json!({ "command": "status.run", "arguments": [what] });
        client.request("workspace/executeCommand", params)["result"].clone()
    };
    let clicked = client.request(
        "osscode/statusExecute",
        json!({ "extension": told["extension"], "item": told["item"] }),
    );
    assert_eq!(clicked["error"], Value::Null, "{clicked}");
    assert_eq!(run(&mut client, "clicks"), json!(["me"]));
    run(&mut client, "hide");
    assert_eq!(
        client.notification("osscode/statusItem")["state"],
        Value::Null
    );

    run(&mut client, "start");
    let begun = client.notification("$/progress");
    assert_eq!(
        begun["value"],
        json!({
            "kind": "begin",
            "title": "Indexing",
            "cancellable": true,
            "message": "a.js",
            "percentage": 25,
        })
    );
    let created = client.notification("window/workDoneProgress/create");
    assert_eq!(created["token"], begun["token"]);
    client.notify(
        "window/workDoneProgress/cancel",
        json!({ "token": begun["token"] }),
    );
    client.notify(
        "window/workDoneProgress/cancel",
        json!({ "token": "another" }),
    );
    let ended = client.notification("$/progress");
    assert_eq!(
        (&ended["token"], &ended["value"]),
        (&begun["token"], &json!({ "kind": "end" }))
    );
    client.finish();
}

#[test]
fn an_extension_runs_the_commands_of_another() {
    let owner = extension_of("command-owner", "command-owner");
    let caller = extension_of("command-caller", "command-caller");
    let mut client = Client::spawn_with(caller, std::slice::from_ref(&owner));
    client.request(
        "initialize",
        json!({ "rootUri": "file:///w", "capabilities": {} }),
    );
    client.notify("initialized", json!({}));
    let run = |client: &mut Client, command: &str, arguments: Value| {
        let params = json!({ "command": command, "arguments": arguments });
        client.request("workspace/executeCommand", params)["result"].clone()
    };
    let call = |client: &mut Client, arguments: Value| run(client, "caller.call", arguments);

    // Not before it started: VS Code lists what is registered.
    let listed = run(&mut client, "caller.list", json!([]));
    let listed = listed.as_array().unwrap();
    assert!(listed.contains(&json!("caller.echo")) && !listed.contains(&json!("owner.add")));

    // Its own activation event: `contributes.commands` implies it.
    assert_eq!(
        call(&mut client, json!(["owner.add", 2, 3])),
        json!({ "returned": 5 })
    );
    assert_eq!(
        call(&mut client, json!(["owner.nothing"])),
        json!({ "returned": null })
    );
    assert_eq!(
        call(&mut client, json!(["owner.fail"])),
        json!({ "failed": "out of paint" })
    );
    assert_eq!(
        call(&mut client, json!(["nobody.has.it"])),
        json!({ "failed": "command 'nobody.has.it' not found" })
    );
    // There and back while the first call waits.
    assert_eq!(
        call(&mut client, json!(["owner.askBack", "hello"])),
        json!({ "returned": "hello, said the caller" })
    );
    // A Uri is one on the other side.
    let paths = run(
        &mut client,
        "caller.callWithUri",
        json!(["owner.paths", "/w/a b.txt"]),
    );
    assert_eq!(paths["returned"][0], true, "{paths}");
    assert_eq!(paths["returned"][1], paths["returned"][2]);

    let listed = run(&mut client, "caller.list", json!([true]));
    let listed = listed.as_array().unwrap();
    for command in ["caller.call", "owner.add", "vscode.open"] {
        assert!(listed.contains(&json!(command)), "{command}: {listed:?}");
    }
    assert!(!listed.contains(&json!("_caller.hidden")));
    client.finish();
    std::fs::remove_dir_all(owner).ok();
}

#[test]
fn a_client_is_told_the_language_configurations_of_extensions() {
    let capabilities = json!({ "experimental": { "osscode": { "languages": true } } });
    let mut client = Client::start_with_capabilities("words", "words", capabilities);
    let run = |client: &mut Client, command: &str| {
        client.request("workspace/executeCommand", json!({ "command": command }));
        client.notification("osscode/languageConfiguration")
    };
    let told = run(&mut client, "words.configure");
    assert_eq!(told["extension"], "native-osscode-host.words");
    assert_eq!(told["language"], "dollar");
    assert_eq!(told["configuration"]["comments"]["lineComment"], "#");
    let gone = run(&mut client, "words.forget");
    assert_eq!(
        (&gone["item"], &gone["configuration"]),
        (&told["item"], &Value::Null)
    );
    client.finish();
}

/// What a browser gets at `url`, or sends there.
fn http(method: &str, url: &str, body: &str) -> (u16, String) {
    let (host, path) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    write!(
        stream,
        "{method} /{path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (
        head.split(' ').nth(1).unwrap().parse().unwrap(),
        body.into(),
    )
}

fn run_webviews(client: &mut Client, what: &str) -> Value {
    let params = json!({ "command": "webviews.run", "arguments": [what] });
    client.request("workspace/executeCommand", params)["result"].clone()
}

/// What the extension received, once it received something.
fn received(client: &mut Client) -> Value {
    for _ in 0..200 {
        let received = run_webviews(client, "received");
        if received != json!([]) {
            return received;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the extension received nothing");
}

/// The document at `url`, once it has `text`.
fn document_with(url: &str, text: &str) -> String {
    for _ in 0..200 {
        let (status, document) = http("GET", &format!("{url}content"), "");
        assert_eq!(status, 200);
        if document.contains(text) {
            return document;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the document never had {text}");
}

#[test]
fn any_client_that_opens_documents_shows_webviews_in_the_browser() {
    let capabilities = json!({ "window": { "showDocument": { "support": true } } });
    let mut client = Client::start_with_capabilities("webviews", "webviews", capabilities);
    run_webviews(&mut client, "open");
    let shown = client.notification("window/showDocument");
    assert_eq!(shown["external"], true);
    let url = shown["uri"].as_str().unwrap().to_string();
    let document = document_with(&url, "A panel");
    // The files the document names are where it says.
    let style = document.split("rel=\"stylesheet\" href=\"").nth(1).unwrap();
    let style = style.split('"').next().unwrap();
    assert!(style.starts_with(&url), "{style}");
    assert!(http("GET", style, "").1.contains("letter-spacing"));
    // The manifest is not in the folder the panel may read.
    let manifest = style.replace("media/page.css", "package.json");
    assert_eq!(http("GET", &manifest, "").0, 404);

    http("POST", &format!("{url}message"), r#"{"a":1}"#);
    assert_eq!(received(&mut client), json!([{ "a": 1 }]));
    http(
        "POST",
        &format!("{url}link"),
        "command:webviews.followed?%5B%22a%20link%22%5D",
    );
    assert_eq!(received(&mut client), json!([{ "followed": "a link" }]));
    http("POST", &format!("{url}link"), "https://example.com/");
    let opened = client.notification("window/showDocument");
    assert_eq!(opened["uri"], "https://example.com/");

    // The command VS Code makes for a view, which the server advertises.
    let params = json!({ "command": "webviews.view.focus" });
    let focused = client.request("workspace/executeCommand", params);
    assert_eq!(focused["error"], Value::Null, "{focused}");
    let shown = client.notification("window/showDocument");
    document_with(shown["uri"].as_str().unwrap(), "A view");
    client.finish();
}

#[test]
fn a_client_with_a_web_engine_gets_webviews_to_show() {
    let capabilities =
        json!({ "experimental": { "osscode": { "trees": true, "webviews": true } } });
    let mut client = Client::start_with_capabilities("webviews-own", "webviews", capabilities);
    let view = client.notification("osscode/treeView");
    assert_eq!(
        (&view["view"], &view["state"]["webview"]),
        (&json!("webviews.view"), &json!(true))
    );
    assert_eq!(view["state"]["title"], "A view");

    let params = json!({ "extension": view["extension"], "view": view["view"] });
    let opened = client.request("osscode/webviewOpen", params);
    assert_eq!(opened["error"], Value::Null, "{opened}");
    let told = client.notification("osscode/webview");
    assert_eq!(told["state"]["view"], "webviews.view");
    assert_eq!(told["state"]["title"], "Drawn");
    let revealed = client.notification("osscode/webviewReveal");
    assert_eq!(revealed["webview"], told["webview"]);
    document_with(told["state"]["url"].as_str().unwrap(), "A view");

    client.notify(
        "osscode/didChangeWebview",
        json!({ "extension": told["extension"], "webview": told["webview"], "closed": true }),
    );
    let closed = client.notification("osscode/webview");
    assert_eq!(
        (&closed["webview"], &closed["state"]),
        (&told["webview"], &Value::Null)
    );

    run_webviews(&mut client, "open");
    let told = client.notification("osscode/webview");
    assert_eq!(told["state"]["viewType"], "demo");
    for visible in [false, true] {
        client.notify(
            "osscode/didChangeWebview",
            json!({
                "extension": told["extension"],
                "webview": told["webview"],
                "visible": visible,
            }),
        );
    }
    assert_eq!(
        run_webviews(&mut client, "states"),
        json!([[false, false], [true, false]])
    );
    client.finish();
}

const SUMS: &str = "# small\n1 + 1 = 2\n2 + 2 = 5\n";

/// A client with a file of tests open.
fn with_sums(name: &str, capabilities: Value) -> (Client, String) {
    let mut client = Client::start_with_capabilities(name, "testing", capabilities);
    let uri = "file:///w/a.sums".to_string();
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": {
            "uri": uri, "languageId": "plaintext", "version": 1, "text": SUMS
        } }),
    );
    (client, uri)
}

/// The titles of the lenses, once they are `expected`; then the lenses.
fn lenses_once(client: &mut Client, uri: &str, expected: &[&str]) -> Value {
    let mut titles = Vec::new();
    for _ in 0..200 {
        let params = json!({ "textDocument": { "uri": uri } });
        let lenses = client.request("textDocument/codeLens", params)["result"].clone();
        titles = lenses
            .as_array()
            .unwrap()
            .iter()
            .map(|lens| lens["command"]["title"].as_str().unwrap().to_string())
            .collect();
        if titles == expected {
            return lenses;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the lenses stay {titles:?}");
}

#[test]
fn any_client_runs_tests_by_their_lenses() {
    let capabilities = json!({
        "window": { "workDoneProgress": true },
        "workspace": { "codeLens": { "refreshSupport": true } },
    });
    let (mut client, uri) = with_sums("testing", capabilities);
    let lenses = lenses_once(
        &mut client,
        &uri,
        &["▶ Run tests", "▶ Run test", "▶ Run test"],
    );
    client.notification("workspace/codeLens/refresh");
    assert_eq!(lenses[2]["range"]["start"]["line"], 2);

    let run = lenses[0]["command"].clone();
    let ran = client.request("workspace/executeCommand", run);
    assert_eq!(ran["result"], true, "{ran}");
    let begin = client.notification("$/progress");
    assert_eq!(begin["value"]["title"], "Tests: Run");
    assert_eq!(begin["value"]["cancellable"], true);
    let said = client.notification("window/showMessage");
    assert_eq!(said["type"], 1);
    assert_eq!(
        said["message"],
        "native-osscode-host.testing: Run: 2/2 done, 1 failed"
    );
    lenses_once(
        &mut client,
        &uri,
        &["▶ Run tests", "✓ Run test", "✗ Run test"],
    );
    let failed = loop {
        let published = client.notification("textDocument/publishDiagnostics");
        if published["diagnostics"] != json!([]) {
            break published;
        }
    };
    assert_eq!(failed["uri"], uri);
    let failure = &failed["diagnostics"][0];
    assert_eq!(failure["message"], "Wrong sum\nexpected: 4\nactual: 5");
    assert_eq!(failure["source"], "Sums");
    assert_eq!(failure["range"]["start"]["line"], 2);

    // The test is not there any more: nor is its failure.
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{ "text": "# small\n1 + 1 = 2\n1 + 1 = wait\n" }],
        }),
    );
    let fixed = client.notification("textDocument/publishDiagnostics");
    assert_eq!(fixed["diagnostics"], json!([]));

    // A run that does not end is cancelled as any progress is.
    lenses_once(
        &mut client,
        &uri,
        &["▶ Run tests", "✓ Run test", "▶ Run test"],
    );
    let all = json!({ "command": "osscode.tests.runAll" });
    client.request("workspace/executeCommand", all);
    lenses_once(
        &mut client,
        &uri,
        &["▶ Run tests", "✓ Run test", "… Run test"],
    );
    let token = loop {
        let progress = client.notification("$/progress");
        if progress["value"]["kind"] == "begin" {
            break progress["token"].clone();
        }
    };
    client.notify("window/workDoneProgress/cancel", json!({ "token": token }));
    lenses_once(
        &mut client,
        &uri,
        &["▶ Run tests", "✓ Run test", "▶ Run test"],
    );
    client.finish();
}

#[test]
fn a_client_with_a_list_of_tests_gets_them() {
    let capabilities = json!({ "experimental": { "osscode": { "tests": true } } });
    let (mut client, uri) = with_sums("testing-own", capabilities);
    let controller = client.notification("osscode/testController");
    assert_eq!(controller["controller"], "sums");
    let tests = loop {
        let tests = client.notification("osscode/tests");
        if tests["tests"].as_array().unwrap().len() == 4 {
            break tests["tests"].clone();
        }
    };
    assert_eq!(tests[0]["label"], "a.sums");
    assert_eq!(tests[1]["parent"], tests[0]["test"]);
    assert_eq!(tests[3]["range"]["start"]["line"], 2);
    // It shows them: no lens.
    let params = json!({ "textDocument": { "uri": uri } });
    let lenses = client.request("textDocument/codeLens", params);
    assert_eq!(lenses["result"], json!([]));

    let of = |more: Value| {
        let mut params = json!({
            "extension": controller["extension"],
            "controller": "sums",
        });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    let include = of(json!({ "include": [tests[3]["test"]] }));
    let started = client.request("osscode/testRun", include);
    let run = started["result"]["run"].clone();
    assert!(run.is_string(), "{started}");
    let mut seen = Vec::new();
    loop {
        let told = client.notification("osscode/testRun");
        assert_eq!(told["run"], run);
        let event = &told["event"];
        if event["state"] == "failed" {
            assert_eq!(event["test"], tests[3]["test"]);
            assert_eq!(event["messages"][0]["expected"], "4");
        }
        seen.push(
            event["state"]
                .as_str()
                .or(event["kind"].as_str())
                .unwrap()
                .to_string(),
        );
        if event["kind"] == "end" {
            break;
        }
    }
    assert_eq!(
        seen,
        ["begin", "queued", "running", "output", "failed", "end"]
    );
    let wrong = client.request("osscode/testRun", json!({ "extension": "no.body" }));
    assert!(wrong["error"].is_object(), "{wrong}");

    let include = of(json!({ "test": tests[0]["test"] }));
    client.notify("osscode/testResolve", include);
    client.notify("osscode/testRefresh", of(json!({})));
    let params = json!({ "command": "testing.run", "arguments": ["handled"] });
    let handled = client.request("workspace/executeCommand", params);
    assert_eq!(
        handled["result"],
        json!([["Run", ["2 + 2 = 5"], []], "a.sums", "refresh"])
    );
    client.finish();
}

/// The params of the client's own request `method` from the server, and how to
/// answer it.
fn asked(client: &mut Client, method: &str) -> (Value, Value) {
    loop {
        if let Some(at) = client.pending.iter().position(|m| m["method"] == method) {
            let message = client.pending.remove(at);
            return (message["id"].clone(), message["params"].clone());
        }
        let message = client.messages.recv_timeout(Duration::from_secs(30));
        client.pending.push(message.expect("the server asks"));
    }
}

/// Connects to a session as a debugger's client; what it was launched with.
fn launched(address: &Value) -> Value {
    let port = address["port"].as_u64().unwrap() as u16;
    let host = address["host"].as_str().unwrap();
    let mut stream = std::net::TcpStream::connect((host, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let launch = json!({ "type": "request", "seq": 1, "command": "launch", "arguments": {} });
    write_message(&mut stream, &launch).unwrap();
    let mut reader = std::io::BufReader::new(stream);
    loop {
        let message = read_message(&mut reader).unwrap().unwrap();
        if message["event"] == "output" {
            return serde_json::from_str(message["body"]["output"].as_str().unwrap()).unwrap();
        }
    }
}

fn start_debugging(client: &mut Client, configuration: Value) -> Value {
    let params = json!({ "command": "osscode.debug.start", "arguments": [configuration] });
    client.request("workspace/executeCommand", params)
}

#[test]
fn any_client_gets_the_address_of_a_debug_session() {
    let mut client = Client::start_fixture("debugging", "debugging");
    let configuration =
        json!({ "type": "STEPS", "request": "launch", "name": "Mine", "program": "a" });
    let address = start_debugging(&mut client, configuration)["result"].clone();
    assert_eq!(address["configuration"]["resolved"], "w");
    assert_eq!(launched(&address)["args"]["program"], "a");

    // Nothing but the file the person is in.
    client.open("file:///w/b.txt", "plaintext", "one\n");
    client.notify(
        "osscode/didChangeActiveEditor",
        json!({ "active": "file:///w/b.txt" }),
    );
    let address = start_debugging(&mut client, json!({ "__osscode": { "empty": true } }));
    assert_eq!(
        launched(&address["result"])["args"]["program"],
        "/w/b.txt",
        "{address}"
    );

    let params = json!({ "command": "osscode.debug.configurations", "arguments": ["steps"] });
    let proposed = client.request("workspace/executeCommand", params)["result"].clone();
    let names: Vec<_> = proposed.as_array().unwrap().iter().collect();
    assert_eq!(names.len(), 3, "{proposed}");

    for (configuration, expected) in [
        (json!({ "type": "cobol" }), "no extension debugs"),
        (json!("Mine"), "is an object"),
        (
            json!({ "type": "steps", "request": "launch", "program": "${input:x}" }),
            "'x' is not defined",
        ),
    ] {
        let answer = start_debugging(&mut client, configuration);
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(expected), "{answer}");
    }
    let given_up = json!({ "type": "steps", "request": "launch", "cancel": "early" });
    assert_eq!(
        start_debugging(&mut client, given_up)["result"],
        Value::Null
    );
    client.finish();
}

#[test]
fn a_client_that_debugs_starts_the_sessions_of_extensions() {
    let mut client = Client::start_with_capabilities(
        "debugging-own",
        "debugging",
        json!({ "experimental": { "osscode": { "debug": true } } }),
    );
    let debuggers = client.notification("osscode/debuggers")["debuggers"].clone();
    assert_eq!(
        debuggers[0],
        json!({
            "type": "steps",
            "label": "Steps",
            "extension": "native-osscode-host.debugging",
            "languages": ["plaintext"],
        })
    );
    let configuration = json!({ "type": "steps", "request": "launch", "name": "Theirs" });
    client.next_id += 1;
    let id = client.next_id;
    client.send(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "workspace/executeCommand",
        "params": {
            "command": "debugging.run",
            "arguments": ["start", configuration, { "noDebug": true }],
        },
    }));
    let (question, params) = asked(&mut client, "osscode/startDebugging");
    assert_eq!(params["extension"], "native-osscode-host.debugging");
    assert_eq!(params["configuration"]["name"], "Theirs");
    // The client gives back all it was given.
    let address = start_debugging(&mut client, params["configuration"].clone());
    let configuration = launched(&address["result"])["args"].clone();
    assert_eq!(configuration["noDebug"], true);
    assert_eq!(configuration["__osscode"], Value::Null);
    client.send(json!({ "jsonrpc": "2.0", "id": question, "result": true }));
    loop {
        if let Some(at) = client.pending.iter().position(|m| m["id"] == id) {
            assert_eq!(client.pending[at]["result"], true);
            break;
        }
        let message = client.messages.recv_timeout(Duration::from_secs(30));
        client.pending.push(message.expect("the command ends"));
    }
    client.finish();
}

#[test]
fn source_control_is_a_tree_view_with_its_menus() {
    let mut client = Client::start_with_capabilities(
        "scm",
        "scm",
        json!({ "experimental": { "osscode": { "trees": true } } }),
    );
    let state = tree_view(&mut client, "osscode.scm", |state| {
        state["badge"]["value"] == 2
    });
    assert_eq!(state["container"], json!({ "id": "scm" }));
    assert_eq!(state["title"], "Source Control");

    let of = json!({ "extension": "native-osscode-host.scm", "view": "osscode.scm" });
    let mut level = Vec::new();
    let mut seen = Vec::new();
    for deeper in 0..3 {
        let mut params = of.clone();
        if deeper > 0 {
            let last: &Value = level.last().unwrap();
            params["item"] = last["handle"].clone();
        }
        let found = client.request("osscode/treeChildren", params)["result"].clone();
        level = found.as_array().unwrap_or(&Vec::new()).clone();
        seen.extend(level.iter().cloned());
    }
    let mut menus = Vec::new();
    for item in &seen {
        let mut params = of.clone();
        params["item"] = item["handle"].clone();
        params["context"] = item["context"].clone();
        let menu = client.request("osscode/treeMenu", params)["result"].clone();
        let titles: Vec<_> = menu
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["title"].as_str().unwrap().to_string())
            .collect();
        menus.push((
            item["label"].as_str().unwrap().to_string(),
            titles.join(","),
        ));
    }
    let expected = [
        ("Pen", "Pull"),
        ("Message", ""),
        ("Commit", ""),
        ("Changes", "Stage All"),
        ("a.txt", "Stage"),
        ("b.txt", "Open"),
    ];
    assert_eq!(
        menus,
        expected.map(|(label, menu)| (label.to_string(), menu.to_string()))
    );
    client.finish();
}

/// `--permissions`: the runtime holds the extension to its limits, and the
/// server the edits it asks the editor to make.
fn a_limited_extension_stays_within_its_permissions(tag: &str, network: bool, runtime: &[&OsStr]) {
    let directory = extension_of(tag, "permissions");
    let work = directory.join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(directory.join("secret"), "secret").unwrap();
    let rules = directory.join("rules.json");
    std::fs::write(
        &rules,
        json!({
            "default": "all",
            "Native-OSSCode-Host.Permissions": { "write": [work], "network": network },
        })
        .to_string(),
    )
    .unwrap();
    let mut arguments = vec![OsStr::new("--permissions"), rules.as_os_str()];
    arguments.extend(runtime);
    let mut client = Client::spawn_given(&directory, &arguments);
    client.apply_edits = true;
    client.request(
        "initialize",
        json!({ "capabilities": { "workspace": { "applyEdit": true } } }),
    );
    client.notify("initialized", json!({}));
    let mut attempt = |what: &str, path: PathBuf| {
        let answer = client.request(
            "workspace/executeCommand",
            json!({ "command": "permissions.try", "arguments": [what, path] }),
        );
        answer["result"].clone()
    };
    assert_eq!(attempt("edit", work.join("new")), json!({ "done": true }));
    assert_eq!(
        attempt("edit", directory.join("new")),
        json!({ "done": false })
    );
    let written = attempt("write", work.join("file"));
    assert_eq!(written, json!({ "done": null }));
    let refused = attempt("write", directory.join("file"));
    assert!(refused.get("refused").is_some(), "{refused}");
    let refused = attempt("run", PathBuf::new());
    assert!(refused.get("refused").is_some(), "{refused}");
}

#[test]
fn a_limited_extension_stays_within_its_permissions_in_node() {
    // Not every Node can deny the network.
    a_limited_extension_stays_within_its_permissions("permissions-node", true, &[]);
}

#[test]
fn a_limited_extension_stays_within_its_permissions_in_deno() {
    if Command::new("deno").arg("--version").output().is_err() {
        eprintln!("skipped: no deno");
        return;
    }
    let script = host_root().join("runtimes/deno/host.js");
    let runtime = [
        OsStr::new("--deno"),
        OsStr::new("--runtime"),
        script.as_os_str(),
    ];
    a_limited_extension_stays_within_its_permissions("permissions-deno", false, &runtime);
}

/// Extensions never start with more than what was meant.
#[test]
fn rules_that_are_not_understood_stop_the_server() {
    let directory = extension_of("permissions-bad", "permissions");
    let rules = directory.join("rules.json");
    std::fs::write(&rules, r#"{ "default": { "reed": [] } }"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_native-osscode-lsp"))
        .arg("--runtime")
        .arg(host_root().join("runtimes/node/host.js"))
        .arg("--permissions")
        .arg(&rules)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(error.contains("reed"), "{error}");
    std::fs::remove_dir_all(&directory).ok();
}
