//! What the language server bridge adds to an extension's answer.
//!
//! Starts `native-osscode-lsp` with the test extension (fixtures/language-features,
//! which answers hover, completion and formatting at once), opens a document,
//! and times round trips over stdio: the cost of the bridge (framing, the hub,
//! the runtime's message loop, the extension's trivial work).
//!
//! ```text
//! cargo run --release -p native-osscode-benchmarks --bin lsp_latency -- [--n 500] [--lsp PATH]
//! ```
//!
//! `--lsp` defaults to the `native-osscode-lsp` next to this binary: build it
//! first (`cargo build --release -p native-osscode-lsp`).

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn write(out: &mut impl Write, message: &Value) {
    let body = message.to_string();
    write!(out, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    out.flush().unwrap();
}

fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value.parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length?];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

struct Client {
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    next: u64,
}

impl Client {
    /// One request and its answer; other messages (notifications) are skipped.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        write(
            &mut self.stdin,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        );
        loop {
            let message = read(&mut self.stdout).expect("the server answers");
            if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
                return message;
            }
        }
    }
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

fn main() {
    let mut count = 500;
    let mut lsp: Option<PathBuf> = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--n" => count = arguments.next().and_then(|n| n.parse().ok()).unwrap_or(500),
            "--lsp" => lsp = arguments.next().map(PathBuf::from),
            _ => {}
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let lsp = lsp.unwrap_or_else(|| {
        std::env::current_exe()
            .unwrap()
            .with_file_name("native-osscode-lsp")
    });

    // The fixture, activated at startup (`*`), in a folder of its own.
    let extension = std::env::temp_dir().join(format!("lsp-latency-{}", std::process::id()));
    std::fs::create_dir_all(&extension).unwrap();
    for name in ["extension.js", "package.json"] {
        std::fs::copy(
            root.join("fixtures/language-features").join(name),
            extension.join(name),
        )
        .unwrap();
    }
    let manifest = std::fs::read_to_string(extension.join("package.json"))
        .unwrap()
        .replace("onCommand:languageFeatures.lint", "*");
    std::fs::write(extension.join("package.json"), manifest).unwrap();

    let started = Instant::now();
    let mut child = Command::new(&lsp)
        .arg("--runtime")
        .arg(root.join("runtimes/node/host.js"))
        .arg("--extension")
        .arg(&extension)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|error| panic!("{}: {error} (build it first)", lsp.display()));
    let mut client = Client {
        stdin: child.stdin.take().unwrap(),
        stdout: BufReader::new(child.stdout.take().unwrap()),
        next: 0,
    };
    client.request(
        "initialize",
        json!({ "rootUri": "file:///w", "capabilities": {}, "workspaceFolders": [{ "uri": "file:///w", "name": "w" }] }),
    );
    write(
        &mut client.stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    );
    let document = "file:///w/a.txt";
    write(
        &mut client.stdin,
        &json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": { "textDocument": {
            "uri": document, "languageId": "plaintext", "version": 1, "text": "hello world" } } }),
    );
    // The first answer includes starting the runtime and the extension.
    client.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": document }, "position": { "line": 0, "character": 1 } }),
    );
    println!(
        "first answer (runtime and extension started): {:.0?}",
        started.elapsed()
    );

    let at =
        json!({ "textDocument": { "uri": document }, "position": { "line": 0, "character": 2 } });
    let cases: Vec<(&str, &str, Value)> = vec![
        ("hover", "textDocument/hover", at.clone()),
        ("completion", "textDocument/completion", at.clone()),
        ("definition", "textDocument/definition", at.clone()),
        (
            "formatting",
            "textDocument/formatting",
            json!({ "textDocument": { "uri": document }, "options": { "tabSize": 2, "insertSpaces": true } }),
        ),
    ];
    println!("\n{count} round trips each, in microseconds\n");
    println!(
        "{:<12} {:>8} {:>8} {:>8} {:>8}",
        "request", "p50", "p95", "p99", "max"
    );
    for (name, method, params) in cases {
        for _ in 0..20 {
            client.request(method, params.clone());
        }
        let mut times = Vec::with_capacity(count);
        for _ in 0..count {
            let begun = Instant::now();
            client.request(method, params.clone());
            times.push(begun.elapsed());
        }
        times.sort();
        let us = |d: Duration| d.as_micros();
        println!(
            "{name:<12} {:>8} {:>8} {:>8} {:>8}",
            us(percentile(&times, 0.5)),
            us(percentile(&times, 0.95)),
            us(percentile(&times, 0.99)),
            us(*times.last().unwrap()),
        );
    }
    client.request("shutdown", Value::Null);
    write(
        &mut client.stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit" }),
    );
    child.wait().ok();
    std::fs::remove_dir_all(extension).ok();
}
