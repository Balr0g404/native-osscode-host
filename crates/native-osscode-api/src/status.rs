//! What extensions say of their work: the items of the status bar
//! (`window.createStatusBarItem`) and the progress of a task
//! (`window.withProgress`).

use crate::decoration::DecorationColor;
use native_osscode_workspace::language::MarkupContent;

/// An item of the status bar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusItem {
    /// May hold VS Code's icons by name: `$(sync~spin) 3 errors`.
    pub text: String,
    /// What the item is about, for a list of them.
    pub name: Option<String>,
    pub tooltip: Option<MarkupContent>,
    pub color: Option<DecorationColor>,
    /// The id of a theme color: in VS Code, `statusBarItem.errorBackground`
    /// or `statusBarItem.warningBackground`.
    pub background: Option<String>,
    /// The command it runs when the person picks it, to know that it has
    /// one: `ExtensionHost::execute_status_item` runs it.
    pub command: Option<String>,
    /// On the left of the bar; else on the right.
    pub left: bool,
    /// The higher, the further to the left, within its side.
    pub priority: Option<f64>,
}

/// Where VS Code shows a progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgressLocation {
    /// In the status bar.
    Window,
    /// In a message, with a button to cancel if it can be.
    Notification,
    /// Over the source control view.
    SourceControl,
    /// Over the view with this id.
    View(String),
}

/// A task that takes more than a moment.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Begin {
        title: Option<String>,
        location: ProgressLocation,
        /// `ExtensionHost::cancel_progress` asks for its end.
        cancellable: bool,
        message: Option<String>,
        /// Done so far, 0 to 100, if the extension says.
        percentage: Option<f64>,
    },
    /// What there is to show now, in place of what there was.
    Report {
        message: Option<String>,
        percentage: Option<f64>,
    },
    End,
}

/// The status bar, and the progress of tasks. Each is named by a key the
/// extension never uses again.
pub trait StatusHost {
    /// The item is shown, as it is now; `None`: it is not any more.
    fn set_status_item(&self, key: &str, item: Option<&StatusItem>);
    fn progress(&self, key: &str, progress: &Progress);
}

/// A [`StatusHost`] that shows nothing: the default.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoStatus;

impl StatusHost for NoStatus {
    fn set_status_item(&self, _: &str, _: Option<&StatusItem>) {}
    fn progress(&self, _: &str, _: &Progress) {}
}
