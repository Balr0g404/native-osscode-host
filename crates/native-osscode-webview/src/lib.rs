//! Serves a webview — the HTML an extension draws itself — on an address of
//! this machine, so that any editor can show it: in a web engine of its own,
//! or, without one, in the person's browser.
//!
//! Each webview has a server, hence an origin, to itself: one cannot read
//! another's storage or call it. The address holds a random token, without
//! which nothing is answered: another program's page that finds the port
//! learns nothing. Only files under the folders the extension named
//! (`localResourceRoots`) are served, links out of them excluded.
//!
//! The page at [`WebviewServer::url`] holds the extension's document in a
//! frame, as VS Code's does (src/vs/workbench/contrib/webview/browser/pre/
//! index.html): the document's own content security policy then applies to it
//! and not to what carries its messages.

mod http;
mod page;
mod theme;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};

use native_osscode_api::webview::Webview;

pub use native_osscode_api::webview::CommandUris;
pub use theme::{Theme, ThemeKind};

/// Most messages, and bytes of them, kept for a page that is not there yet.
const MAX_WAITING: usize = 10_000;
const MAX_WAITING_BYTES: usize = 64 * 1024 * 1024;
/// How long a page may be away (it is reloading) before it is gone.
const GRACE: Duration = Duration::from_secs(3);

/// What a webview shows, and what it may do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Content {
    pub title: String,
    pub html: String,
    pub scripts: bool,
    pub forms: bool,
    pub command_uris: CommandUris,
    /// The folders it may load files from.
    pub roots: Vec<PathBuf>,
}

impl Content {
    pub fn new(webview: &Webview, html: String) -> Self {
        Self {
            title: webview.title.clone(),
            html,
            scripts: webview.scripts,
            forms: webview.forms,
            command_uris: webview.command_uris.clone(),
            roots: webview.roots.clone(),
        }
    }
}

/// What happens in the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// `acquireVsCodeApi().postMessage`: JSON.
    Message(String),
    /// A `command:` link that the webview may have was followed.
    Command {
        command: String,
        arguments: Vec<Value>,
    },
    /// Another link was followed. Only `http`, `https` and `mailto` ones are
    /// told.
    Link(String),
    /// A page shows the webview, when none did.
    Shown,
    /// No page shows it any more: the browser's tab was closed.
    Gone,
}

struct State {
    content: Content,
    theme: Theme,
    /// Changes when the document is to be loaded again.
    generation: u64,
    /// `acquireVsCodeApi().setState`: JSON.
    saved: Option<String>,
    /// What each page is still to be told.
    pages: HashMap<u64, VecDeque<String>>,
    next_page: u64,
    /// Messages for the first page that comes.
    waiting: VecDeque<String>,
    waiting_bytes: usize,
    shown: bool,
}

struct Shared {
    token: String,
    port: u16,
    state: Mutex<State>,
    told: Condvar,
    closed: AtomicBool,
    connections: AtomicUsize,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/{}/", self.port, self.token)
    }

    /// Tells every page.
    fn tell(&self, state: &mut State, event: &Value) {
        for page in state.pages.values_mut() {
            page.push_back(event.to_string());
        }
        self.told.notify_all();
    }
}

fn load_event(state: &State) -> Value {
    json!({
        "kind": "load",
        "generation": state.generation,
        "title": state.content.title,
        "scripts": state.content.scripts,
        "forms": state.content.forms,
        "theme": state.theme.to_json(),
    })
}

/// A webview's server. It stops when this is dropped.
pub struct WebviewServer {
    shared: Arc<Shared>,
}

impl WebviewServer {
    /// Serves `content`. `on_event` is called from the server's threads.
    pub fn start(
        content: Content,
        theme: Theme,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
        let shared = Arc::new(Shared {
            token: random.iter().map(|byte| format!("{byte:02x}")).collect(),
            port: listener.local_addr()?.port(),
            state: Mutex::new(State {
                content,
                theme,
                generation: 1,
                saved: None,
                pages: HashMap::new(),
                next_page: 0,
                waiting: VecDeque::new(),
                waiting_bytes: 0,
                shown: false,
            }),
            told: Condvar::new(),
            closed: AtomicBool::new(false),
            connections: AtomicUsize::new(0),
            on_event: Box::new(on_event),
        });
        let accepting = shared.clone();
        std::thread::Builder::new()
            .name("webview".into())
            .spawn(move || http::accept(&accepting, &listener))?;
        Ok(Self { shared })
    }

    /// The page to show. Whoever has it can read what the webview shows: it
    /// is for the person's own editor or browser.
    pub fn url(&self) -> String {
        self.shared.url()
    }

    /// The webview shows this from now on. The document is loaded again if
    /// more than its title changed, as in VS Code.
    pub fn set(&self, content: Content) {
        let mut state = self.shared.state();
        if state.content == content {
            return;
        }
        let reload = Content {
            title: content.title.clone(),
            ..state.content.clone()
        } != content;
        state.content = content;
        let event = if reload {
            state.generation += 1;
            load_event(&state)
        } else {
            json!({ "kind": "title", "title": state.content.title })
        };
        self.shared.tell(&mut state, &event);
    }

    pub fn set_theme(&self, theme: Theme) {
        let mut state = self.shared.state();
        let event = json!({ "kind": "theme", "theme": theme.to_json() });
        state.theme = theme;
        self.shared.tell(&mut state, &event);
    }

    /// `webview.postMessage`, of a JSON text. A page that is not there yet
    /// gets it when it comes.
    pub fn post(&self, message: &str) {
        // A line break in JSON is only space, but ends an event.
        let message = page::localize(&message.replace(['\n', '\r'], " "), &self.shared.url());
        let event = format!("{{\"kind\":\"message\",\"data\":{message}}}");
        let mut state = self.shared.state();
        if state.pages.is_empty() {
            if state.waiting.len() < MAX_WAITING
                && state.waiting_bytes + event.len() <= MAX_WAITING_BYTES
            {
                state.waiting_bytes += event.len();
                state.waiting.push_back(event);
            }
            return;
        }
        for page in state.pages.values_mut() {
            page.push_back(event.clone());
        }
        self.shared.told.notify_all();
    }

    /// Whether a page shows it now.
    pub fn is_shown(&self) -> bool {
        !self.shared.state().pages.is_empty()
    }
}

impl Drop for WebviewServer {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state();
            self.shared.tell(&mut state, &json!({ "kind": "closed" }));
            self.shared.closed.store(true, Ordering::SeqCst);
        }
        self.shared.told.notify_all();
        // Wakes the thread that waits for connections.
        let address = SocketAddr::from(([127, 0, 0, 1], self.shared.port));
        TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok();
    }
}
