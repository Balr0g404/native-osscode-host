//! `EditorHost` API (PLAN.md §20): the surface an IDE implements so that
//! native-osscode-host can reflect what VS Code extensions do. It contains
//! no Zed, GPUI or OS-specific types, so any editor (Zed, Lapce, the Rust
//! `TestEditor`, ...) can implement it.
//!
//! Methods take `&self`: the host calls them from its extension-runtime side,
//! off the editor's critical path (PLAN.md §3), and implementations are
//! expected to forward to their UI thread (or record, for tests).
//!
//! Only the areas the protocol covers today exist. `workspace()`,
//! `documents()` and `languages()` arrive with M10 (Workspace/Documents)
//! and M11 (Languages/Diagnostics).

/// `vscode.commands`.
pub trait CommandHost {
    /// An extension registered `command`; the editor should make it
    /// invokable (command palette, keybindings, ...).
    fn register_command(&self, command: &str);
}

/// Severity of a `vscode.window.show*Message` notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageSeverity {
    Information,
    Warning,
    Error,
}

/// `vscode.window`.
pub trait WindowHost {
    /// `showInformationMessage` / `showWarningMessage` / `showErrorMessage`.
    fn show_message(&self, severity: MessageSeverity, message: &str);
}

/// Everything an editor exposes to extensions.
pub trait EditorHost {
    fn commands(&self) -> &dyn CommandHost;
    fn window(&self) -> &dyn WindowHost;
}
