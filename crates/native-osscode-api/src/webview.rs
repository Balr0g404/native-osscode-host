//! Webviews: what extensions draw themselves, in HTML.
//!
//! An editor with a web engine shows them in it; any other can open them in
//! the person's browser. The crate `native-osscode-webview` serves them for
//! both.

use std::path::PathBuf;

/// Which `command:` links a webview may have (`enableCommandUris`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CommandUris {
    #[default]
    None,
    All,
    Only(Vec<String>),
}

impl CommandUris {
    pub fn allow(&self, command: &str) -> bool {
        match self {
            CommandUris::None => false,
            CommandUris::All => true,
            CommandUris::Only(commands) => commands.iter().any(|each| each == command),
        }
    }
}

/// A webview's properties, without its document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Webview {
    /// What kind it is, for its extension.
    pub view_type: String,
    pub title: String,
    /// The id of the view it fills (`contributes.views`); `None`: it is a
    /// panel, which goes where documents do.
    pub view: Option<String>,
    /// Its document may run scripts (`enableScripts`).
    pub scripts: bool,
    pub forms: bool,
    pub command_uris: CommandUris,
    /// The folders it may load files from (`localResourceRoots`).
    pub roots: Vec<PathBuf>,
}

/// The webviews extensions have. Each is named by a key its extension never
/// uses again.
pub trait WebviewHost {
    /// The webview is there, with these properties; `None`: it is closed.
    fn set_webview(&self, key: &str, webview: Option<&Webview>);
    /// Its document, in place of the one before.
    fn set_webview_html(&self, key: &str, html: &str);
    /// `webview.postMessage`: JSON, for the document.
    fn post_to_webview(&self, key: &str, message: &str);
    /// The extension wants it seen.
    fn reveal_webview(&self, key: &str, preserve_focus: bool);
}

/// A [`WebviewHost`] that shows nothing: the default.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoWebviews;

impl WebviewHost for NoWebviews {
    fn set_webview(&self, _: &str, _: Option<&Webview>) {}
    fn set_webview_html(&self, _: &str, _: &str) {}
    fn post_to_webview(&self, _: &str, _: &str) {}
    fn reveal_webview(&self, _: &str, _: bool) {}
}
