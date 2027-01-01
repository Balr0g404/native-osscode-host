//! Webviews over LSP (docs/EDITOR-PROTOCOL.md, "Webviews"). Each is served on
//! an address of this machine (`native-osscode-webview`), and the client gets
//! the address: to show it in a web engine of its own (`osscode/webview`), or
//! else to open it in the person's browser, which LSP has a request for
//! (`window/showDocument`): any client that answers it shows webviews.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use futures::executor::block_on;
use native_osscode_api::webview::Webview;
use native_osscode_api::workspace::Uri;
use native_osscode_api::Ask;
use native_osscode_core::HostError;
use native_osscode_manifest::ActivationEvent;
use native_osscode_webview::{Content, Event, Theme, WebviewServer};
use serde_json::{json, Value};

use crate::hub::{lock, Hosted, Hub};

/// Webviews there can be at once, all extensions together: each has a port
/// and a thread.
const MAX_WEBVIEWS: usize = 64;
/// How long a browser may take to open a page.
const OPENING: Duration = Duration::from_secs(10);

struct Open {
    webview: Webview,
    html: String,
    server: WebviewServer,
    /// When the client was asked to open it in the browser, if it was.
    browser: Option<Instant>,
}

impl Open {
    fn json(&self, extension: &str, key: &str) -> Value {
        let mut state = json!({
            "title": self.webview.title,
            "viewType": self.webview.view_type,
            "url": self.server.url(),
        });
        if let Some(view) = &self.webview.view {
            state["view"] = json!(view);
        }
        params(extension, key, state)
    }
}

fn params(extension: &str, key: &str, state: Value) -> Value {
    json!({ "extension": extension, "webview": key, "state": state })
}

/// The webviews there are, by extension and key.
#[derive(Default)]
pub(crate) struct Webviews(BTreeMap<(String, String), Open>);

impl Webviews {
    fn get(&mut self, extension: &str, key: &str) -> Option<&mut Open> {
        self.0.get_mut(&(extension.to_string(), key.to_string()))
    }

    pub(crate) fn all(&self) -> Vec<Value> {
        self.0
            .iter()
            .map(|((extension, key), open)| open.json(extension, key))
            .collect()
    }

    pub(crate) fn keys_of(&self, extension: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|(owner, _)| owner == extension)
            .map(|(_, key)| key.clone())
            .collect()
    }
}

impl Hosted {
    /// The person wants to see a view the extension draws: it starts if it
    /// did not yet, and makes the view.
    pub(crate) async fn open_webview_view(&self, view: &str) -> Result<(), HostError> {
        let event = ActivationEvent::OnView(view.to_string());
        if self.host.would_activate_on(&event) {
            let _one_at_a_time = self.activation.lock().await;
            self.host.activate_on(&event).await?;
        }
        self.host.resolve_webview_view(view).await
    }
}

impl Hub {
    /// A webview of extension `id` as it is now, or its end.
    pub fn set_webview(self: &Arc<Self>, id: &str, key: &str, webview: Option<&Webview>) {
        let Some(webview) = webview else {
            self.close_webview(id, key);
            return;
        };
        let name = (id.to_string(), key.to_string());
        let mut webviews = lock(&self.webviews);
        if let Some(open) = webviews.0.get_mut(&name) {
            let renamed = open.webview.title != webview.title;
            open.webview = webview.clone();
            open.server.set(Content::new(webview, open.html.clone()));
            if renamed {
                self.tell_webviews("osscode/webview", &open.json(id, key));
            }
            return;
        }
        if webviews.0.len() >= MAX_WEBVIEWS {
            drop(webviews);
            self.log(id, "too many webviews are open: this one is not shown");
            return;
        }
        let server = WebviewServer::start(
            Content::new(webview, String::new()),
            Theme::default(),
            self.webview_events(id, key),
        );
        let server = match server {
            Ok(server) => server,
            Err(error) => {
                drop(webviews);
                self.log(id, &format!("a webview cannot be served: {error}"));
                return;
            }
        };
        let mut open = Open {
            webview: webview.clone(),
            html: String::new(),
            server,
            browser: None,
        };
        if !self.tell_webviews("osscode/webview", &open.json(id, key))
            && self.open_in_browser(&open.server.url())
        {
            open.browser = Some(Instant::now());
        }
        webviews.0.insert(name, open);
    }

    pub(crate) fn close_webview(&self, id: &str, key: &str) {
        // Stopped out of the lock: it may take a moment.
        let closed = lock(&self.webviews)
            .0
            .remove(&(id.to_string(), key.to_string()));
        if closed.is_some() {
            self.tell_webviews("osscode/webview", &params(id, key, Value::Null));
        }
    }

    pub fn set_webview_html(&self, id: &str, key: &str, html: &str) {
        if let Some(open) = lock(&self.webviews).get(id, key) {
            open.html = html.to_string();
            open.server
                .set(Content::new(&open.webview, html.to_string()));
        }
    }

    /// A message to the document, as JSON.
    pub fn post_to_webview(&self, id: &str, key: &str, message: &str) {
        if let Some(open) = lock(&self.webviews).get(id, key) {
            open.server.post(message);
        }
    }

    pub fn reveal_webview(&self, id: &str, key: &str, preserve_focus: bool) {
        let mut webviews = lock(&self.webviews);
        let Some(open) = webviews.get(id, key) else {
            return;
        };
        let reveal = json!({
            "extension": id,
            "webview": key,
            "preserveFocus": preserve_focus,
        });
        if self.tell_webviews("osscode/webviewReveal", &reveal) {
            return;
        }
        // A tab cannot be brought to the front; one that is not there any
        // more can be opened again.
        let opening = open.browser.is_some_and(|since| since.elapsed() < OPENING);
        if !open.server.is_shown() && !opening && self.open_in_browser(&open.server.url()) {
            open.browser = Some(Instant::now());
        }
    }

    /// What its page does, for the extension.
    fn webview_events(
        self: &Arc<Self>,
        id: &str,
        key: &str,
    ) -> impl Fn(Event) + Send + Sync + 'static {
        let (hub, id, key): (Weak<Hub>, _, _) =
            (Arc::downgrade(self), id.to_string(), key.to_string());
        move |event| {
            let Some(hub) = hub.upgrade() else {
                return;
            };
            let Some(hosted) = hub.host_of(&id) else {
                return;
            };
            match event {
                Event::Message(message) => {
                    hosted.host.webview_message(&key, message).ok();
                }
                Event::Command { command, arguments } => {
                    let result = block_on(hub.execute_command(None, &command, &arguments));
                    match result {
                        Ok(Some(_)) => {}
                        Ok(None) => hub.log(&id, &format!("no extension registered {command}")),
                        Err(error) => hub.log(&id, &format!("{command}: {error}")),
                    }
                }
                Event::Link(uri) => hub.open_link(&id, &uri),
                Event::Shown => {
                    hosted.host.set_webview_state(&key, true, true).ok();
                }
                Event::Gone => {
                    // The tab was closed. A client that shows webviews itself
                    // says so, as it may only have hidden this one.
                    let in_browser = lock(&hub.webviews)
                        .get(&id, &key)
                        .is_some_and(|open| open.browser.is_some());
                    if in_browser {
                        hosted.host.close_webview(&key).ok();
                    }
                }
            }
        }
    }

    fn open_link(&self, extension: &str, uri: &str) {
        if self.open_in_browser(uri) {
            return;
        }
        if let Ok(target) = Uri::parse(uri) {
            self.ask(extension, &Ask::OpenExternal { uri: target });
        }
    }
}
