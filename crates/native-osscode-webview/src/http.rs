//! As much HTTP as a page needs: one request per connection.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{load_event, page, Event, Shared, GRACE};

const MAX_CONNECTIONS: usize = 128;
const MAX_HEAD: u64 = 16 * 1024;
const MAX_BODY: u64 = 64 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
/// How often a page that is told nothing is checked to be there.
const CHECK: Duration = Duration::from_millis(500);

pub(crate) fn accept(shared: &Arc<Shared>, listener: &TcpListener) {
    for stream in listener.incoming() {
        if shared.closed.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else {
            // Out of file descriptors, say: do not spin.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if shared.connections.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            shared.connections.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let connection = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("webview page".into())
            .spawn(move || {
                // The other end left, or does not speak HTTP.
                answer(&connection, stream).ok();
                connection.connections.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            shared.connections.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

struct Request {
    method: String,
    /// After the token, without the query.
    path: String,
    body: Vec<u8>,
}

/// `None`: not for this webview.
fn read(shared: &Shared, stream: &TcpStream) -> io::Result<Option<Request>> {
    let mut reader = BufReader::new(stream.take(MAX_HEAD));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return Ok(None);
    };
    let (method, target) = (method.to_string(), target.to_string());
    let (mut length, mut host) = (0u64, String::new());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Ok(None);
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(u64::MAX),
            "host" => host = value.trim().to_string(),
            _ => {}
        }
    }
    // A name that was made to lead here (DNS rebinding) is not ours.
    let port = shared.port;
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return Ok(None);
    }
    let path = target.split(['?', '#']).next().unwrap_or_default();
    let Some(path) = path
        .strip_prefix('/')
        .and_then(|path| path.strip_prefix(shared.token.as_str()))
        .and_then(|path| path.strip_prefix('/'))
    else {
        return Ok(None);
    };
    if length > MAX_BODY {
        return Ok(None);
    }
    let mut body = Vec::new();
    let already = reader.buffer().to_vec();
    drop(reader);
    body.extend_from_slice(&already[..already.len().min(length as usize)]);
    let mut stream = stream;
    (&mut stream)
        .take(length - body.len() as u64)
        .read_to_end(&mut body)?;
    if body.len() as u64 != length {
        return Ok(None);
    }
    Ok(Some(Request {
        method,
        path: path.to_string(),
        body,
    }))
}

/// Nothing says where a link was followed from: the address is a secret.
const HEADERS: &str = "Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
                       X-Content-Type-Options: nosniff\r\nConnection: close\r\n";

fn head(mut stream: &TcpStream, status: &str, kind: &str, more: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{HEADERS}{more}\r\n"
    )
}

fn respond(mut stream: &TcpStream, status: &str, kind: &str, body: &[u8]) -> io::Result<()> {
    let length = format!("Content-Length: {}\r\n", body.len());
    head(stream, status, kind, &length)?;
    stream.write_all(body)
}

fn not_found(stream: &TcpStream) -> io::Result<()> {
    respond(stream, "404 Not Found", "text/plain", b"not found")
}

fn answer(shared: &Arc<Shared>, stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.set_nodelay(true)?;
    let Some(request) = read(shared, &stream)? else {
        return not_found(&stream);
    };
    let html = "text/html; charset=utf-8";
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "") => {
            let (page, policy) = page::outer(&shared.token);
            let length = format!(
                "Content-Security-Policy: {policy}\r\nContent-Length: {}\r\n",
                page.len()
            );
            head(&stream, "200 OK", html, &length)?;
            (&stream).write_all(page.as_bytes())
        }
        ("GET", "content") => {
            let document = {
                let state = shared.state();
                page::document(
                    &state.content,
                    &state.theme,
                    state.saved.as_deref(),
                    &shared.url(),
                )
            };
            respond(&stream, "200 OK", html, document.as_bytes())
        }
        ("GET", "events") => events(shared, &stream),
        ("GET", path) => match path.strip_prefix("file/") {
            Some(path) => file(shared, &stream, path),
            None => not_found(&stream),
        },
        ("POST", path @ ("message" | "state" | "link")) => {
            let Ok(text) = String::from_utf8(request.body) else {
                return not_found(&stream);
            };
            posted(shared, path, text);
            respond(&stream, "200 OK", "text/plain", b"")
        }
        _ => not_found(&stream),
    }
}

fn posted(shared: &Shared, path: &str, text: String) {
    if path == "link" {
        if let Some(event) = link(shared, &text) {
            (shared.on_event)(event);
        }
        return;
    }
    // Goes on as it is: into a line of a protocol, or a script.
    if serde_json::from_str::<serde::de::IgnoredAny>(&text).is_err() {
        return;
    }
    if path == "state" {
        shared.state().saved = Some(text);
    } else {
        (shared.on_event)(Event::Message(text));
    }
}

/// What following `uri` does. `command:id?["an argument"]` runs a command
/// (`openerService.ts` in src/vs/editor/browser/services).
fn link(shared: &Shared, uri: &str) -> Option<Event> {
    let (scheme, rest) = uri.split_once(':')?;
    match scheme.to_ascii_lowercase().as_str() {
        "command" => {
            let (command, query) = rest.split_once('?').unwrap_or((rest, ""));
            let command = percent_decode(command)?;
            if !shared.state().content.command_uris.allow(&command) {
                return None;
            }
            let arguments = match serde_json::from_str(&percent_decode(query)?) {
                Ok(Value::Array(arguments)) => arguments,
                Ok(argument) => vec![argument],
                Err(_) => Vec::new(),
            };
            Some(Event::Command { command, arguments })
        }
        "http" | "https" if uri.starts_with(&shared.url()) => None,
        "http" | "https" | "mailto" => Some(Event::Link(uri.to_string())),
        _ => None,
    }
}

/// The page's ear: an event stream, until it leaves.
fn events(shared: &Arc<Shared>, stream: &TcpStream) -> io::Result<()> {
    head(stream, "200 OK", "text/event-stream", "")?;
    let (page, first) = {
        let mut state = shared.state();
        let page = state.next_page;
        state.next_page += 1;
        let mut queue = std::mem::take(&mut state.waiting);
        state.waiting_bytes = 0;
        queue.push_front(load_event(&state).to_string());
        state.pages.insert(page, queue);
        (page, !std::mem::replace(&mut state.shown, true))
    };
    if first {
        (shared.on_event)(Event::Shown);
    }
    let result = tell(shared, stream, page);
    shared.state().pages.remove(&page);
    // Gone, or only loading again?
    let left = Instant::now();
    loop {
        if shared.closed.load(Ordering::SeqCst) {
            return result;
        }
        let mut state = shared.state();
        if !state.pages.is_empty() || !state.shown {
            return result;
        }
        if left.elapsed() >= GRACE {
            state.shown = false;
            drop(state);
            (shared.on_event)(Event::Gone);
            return result;
        }
        drop(state);
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn tell(shared: &Shared, mut stream: &TcpStream, page: u64) -> io::Result<()> {
    loop {
        let mut state = shared.state();
        let next = state.pages.get_mut(&page).and_then(|page| page.pop_front());
        let Some(event) = next else {
            if shared.closed.load(Ordering::SeqCst) {
                return Ok(());
            }
            let (state, waited) = shared
                .told
                .wait_timeout(state, CHECK)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            drop(state);
            if waited.timed_out() && has_left(stream) {
                return Ok(());
            }
            continue;
        };
        drop(state);
        stream.write_all(format!("data: {event}\n\n").as_bytes())?;
    }
}

fn has_left(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let left = match stream.peek(&mut [0]) {
        Ok(read) => read == 0,
        Err(error) => error.kind() != io::ErrorKind::WouldBlock,
    };
    stream.set_nonblocking(false).is_err() || left
}

pub(crate) fn percent_decode(text: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            let digits = std::str::from_utf8(&digits).ok()?;
            decoded.push(u8::from_str_radix(digits, 16).ok()?);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

/// The file at `path` if it is under one of `roots`, all links followed.
fn allowed(roots: &[PathBuf], path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    let inside = roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| path.starts_with(root));
    (inside && path.is_file()).then_some(path)
}

fn file(shared: &Shared, stream: &TcpStream, path: &str) -> io::Result<()> {
    let roots = shared.state().content.roots.clone();
    let path = percent_decode(path).map(|path| {
        // `/home/me/a.js`, or `/c:/Users/me/a.js`.
        if cfg!(windows) {
            path
        } else {
            format!("/{path}")
        }
    });
    let Some(path) = path.and_then(|path| allowed(&roots, Path::new(&path))) else {
        return not_found(stream);
    };
    let mut file = File::open(&path)?;
    let size = file.metadata()?.len();
    let length = format!("Content-Length: {size}\r\n");
    head(stream, "200 OK", media_type(&path), &length)?;
    let mut stream = stream;
    io::copy(&mut (&mut file).take(size), &mut stream)?;
    Ok(())
}

fn media_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "text/xml; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_escapes_are_read() {
        assert_eq!(percent_decode("a%20b%C3%A9").as_deref(), Some("a b\u{e9}"));
        for broken in ["%", "%2", "%zz", "%ff"] {
            assert_eq!(percent_decode(broken), None, "{broken}");
        }
    }
}
