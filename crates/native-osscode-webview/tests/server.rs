//! The server as a browser sees it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use native_osscode_webview::{CommandUris, Content, Event, Theme, WebviewServer};
use serde_json::{json, Value};

const LONG: Duration = Duration::from_secs(20);

struct Page {
    server: WebviewServer,
    events: Receiver<Event>,
}

impl Page {
    fn new(content: Content) -> Self {
        let (sender, events) = channel();
        let server = WebviewServer::start(content, Theme::default(), move |event| {
            sender.send(event).ok();
        })
        .unwrap();
        Self { server, events }
    }

    /// The port, and the path that holds the token.
    fn address(&self) -> (String, String) {
        let url = self.server.url();
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        (host.to_string(), format!("/{path}"))
    }

    fn send(&self, method: &str, path: &str, host: &str, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(self.address().0).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    /// The status, the head and the body of what is at `path` of the page.
    fn request(&self, method: &str, path: &str, body: &str) -> (u16, String, String) {
        let (host, base) = self.address();
        let mut stream = self.send(method, &format!("{base}{path}"), &host, body);
        read(&mut stream)
    }

    fn get(&self, path: &str) -> (u16, String, String) {
        self.request("GET", path, "")
    }

    fn listen(&self) -> Listener {
        let (host, base) = self.address();
        let mut reader = BufReader::new(self.send("GET", &format!("{base}events"), &host, ""));
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        Listener(reader)
    }

    fn event(&self) -> Event {
        self.events.recv_timeout(LONG).expect("an event")
    }
}

fn read(stream: &mut TcpStream) -> (u16, String, String) {
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_string(), body.to_string())
}

struct Listener(BufReader<TcpStream>);

impl Listener {
    fn next(&mut self) -> Value {
        loop {
            let mut line = String::new();
            assert_ne!(self.0.read_line(&mut line).unwrap(), 0, "the stream ended");
            if let Some(data) = line.strip_prefix("data: ") {
                return serde_json::from_str(data).unwrap();
            }
        }
    }
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("webview-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&folder).ok();
    std::fs::create_dir_all(folder.join("media")).unwrap();
    std::fs::write(folder.join("media/a b.js"), "let a;").unwrap();
    std::fs::write(folder.join("secret.txt"), "secret").unwrap();
    folder
}

/// As `Uri` writes a path.
fn file_path(path: &std::path::Path) -> String {
    let path = path
        .to_str()
        .unwrap()
        .replace('\\', "/")
        .replace(' ', "%20");
    format!("file/{}", path.trim_start_matches('/').replace(':', "%3A"))
}

#[test]
fn the_document_is_served_with_what_it_needs() {
    let page = Page::new(Content {
        html: "<html><head><meta http-equiv='Content-Security-Policy' content=\"default-src \
               'none'\"></head><body>hi</body></html>"
            .into(),
        scripts: true,
        ..Content::default()
    });
    let (status, head, outer) = page.get("");
    assert_eq!(status, 200);
    assert!(head.contains("Content-Security-Policy: default-src 'none'"));
    assert!(head.contains("Referrer-Policy: no-referrer"));
    assert!(!outer.contains("{{"));

    page.request("POST", "state", r#"{"n":1}"#);
    let (_, _, document) = page.get("content?1");
    assert!(document.starts_with("<!DOCTYPE html>"));
    assert!(document.contains(r#"let state = {"n":1}"#));
    assert!(document.contains("--vscode-editor-background: #1f1f1f"));
    let ours = document.find("acquireVsCodeApi").unwrap();
    assert!(ours < document.find("Content-Security-Policy").unwrap());

    page.server.set(Content {
        html: "<p>still</p>".into(),
        ..Content::default()
    });
    assert!(!page.get("content").2.contains("<script"));
}

#[test]
fn nothing_is_answered_without_the_token_or_under_another_name() {
    let page = Page::new(Content::default());
    let (host, base) = page.address();
    let status = |path: &str, host: &str| read(&mut page.send("GET", path, host, "")).0;
    assert_eq!(status(&base, &host), 200);
    for path in ["/", "/content", "/0000/content", &base[..base.len() - 2]] {
        assert_eq!(status(path, &host), 404, "{path}");
    }
    assert_eq!(status(&base, "evil.example"), 404);
    let other = Page::new(Content::default());
    assert_ne!(other.address().1, base);
    assert_eq!(page.request("PUT", "", "").0, 404);
}

#[test]
fn only_files_under_the_roots_are_served() {
    let folder = folder("files");
    let page = Page::new(Content {
        roots: vec![folder.join("media")],
        ..Content::default()
    });
    let status = |path: &str| page.get(path).0;
    let (ok, head, body) = page.get(&file_path(&folder.join("media/a b.js")));
    assert_eq!((ok, body.as_str()), (200, "let a;"));
    assert!(head.contains("Content-Type: text/javascript"));

    assert_eq!(status(&file_path(&folder.join("secret.txt"))), 404);
    assert_eq!(status(&file_path(&folder.join("media/../secret.txt"))), 404);
    let escaped = format!("{}/%2E%2E/secret.txt", file_path(&folder.join("media")));
    assert_eq!(status(&escaped), 404);
    assert_eq!(status(&file_path(&folder.join("media"))), 404, "a folder");
    assert_eq!(status("file/%00"), 404);
    #[cfg(unix)]
    {
        let link = folder.join("media/link.txt");
        std::os::unix::fs::symlink(folder.join("secret.txt"), &link).unwrap();
        assert_eq!(status(&file_path(&link)), 404, "a link out of the root");
    }
    std::fs::remove_dir_all(folder).ok();
}

#[test]
fn messages_go_both_ways() {
    let page = Page::new(Content {
        title: "One".into(),
        ..Content::default()
    });
    // Before there is a page, and with a file's address in it.
    page.server.post("{\n\"early\": true}");
    page.server
        .post(r#"["https://file%2B.vscode-resource.vscode-cdn.net/a.png"]"#);
    assert!(!page.server.is_shown());
    let mut listener = page.listen();
    assert_eq!(page.event(), Event::Shown);
    let load = listener.next();
    assert_eq!(
        (&load["kind"], &load["title"]),
        (&json!("load"), &json!("One"))
    );
    assert_eq!(listener.next()["data"], json!({ "early": true }));
    assert_eq!(
        listener.next()["data"][0],
        format!("{}file/a.png", page.server.url())
    );

    page.server.post("1");
    assert_eq!(listener.next(), json!({ "kind": "message", "data": 1 }));
    page.server.set(Content {
        title: "Two".into(),
        ..Content::default()
    });
    assert_eq!(listener.next(), json!({ "kind": "title", "title": "Two" }));
    page.server.set(Content {
        html: "new".into(),
        ..Content::default()
    });
    assert_ne!(listener.next()["generation"], load["generation"]);

    page.request("POST", "message", r#"{"a":"é"}"#);
    assert_eq!(page.event(), Event::Message(r#"{"a":"é"}"#.into()));
    page.request("POST", "message", "no json");
    page.request("POST", "message", "2");
    assert_eq!(page.event(), Event::Message("2".into()));
}

#[test]
fn links_are_followed_if_they_may_be() {
    let page = Page::new(Content {
        command_uris: CommandUris::Only(vec!["a.b".into()]),
        ..Content::default()
    });
    let own = page.server.url();
    for refused in [
        "command:other",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "nothing",
        &own,
    ] {
        page.request("POST", "link", refused);
    }
    page.request("POST", "link", "command:a.b?%5B1%2C%22x%22%5D");
    assert_eq!(
        page.event(),
        Event::Command {
            command: "a.b".into(),
            arguments: vec![json!(1), json!("x")],
        }
    );
    page.request("POST", "link", "https://example.com/?a=1");
    assert_eq!(page.event(), Event::Link("https://example.com/?a=1".into()));
}

#[test]
fn a_page_that_leaves_is_gone_and_one_that_reloads_is_not() {
    let page = Page::new(Content::default());
    let listener = page.listen();
    assert_eq!(page.event(), Event::Shown);
    drop(listener);
    let listener = page.listen();
    std::thread::sleep(Duration::from_secs(4));
    assert!(page.events.try_recv().is_err(), "it only loaded again");
    drop(listener);
    assert_eq!(page.event(), Event::Gone);
}

#[test]
fn the_page_is_told_when_the_webview_is_closed() {
    let page = Page::new(Content::default());
    let mut listener = page.listen();
    listener.next();
    let (host, _) = page.address();
    drop(page);
    assert_eq!(listener.next(), json!({ "kind": "closed" }));
    std::thread::sleep(Duration::from_millis(200));
    assert!(TcpStream::connect(host).is_err(), "nothing listens");
}
