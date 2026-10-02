//! `EditorHost` API (PLAN.md §20): the surface an IDE implements so that
//! native-osscode-host can reflect what VS Code extensions do. It contains
//! no Zed, GPUI or OS-specific types, so any editor (Zed, Lapce, the Rust
//! `TestEditor`, ...) can implement it.
//!
//! Methods take `&self`: the host calls them from its extension-runtime side,
//! off the editor's critical path (PLAN.md §3), and implementations are
//! expected to forward to their UI thread (or record, for tests).
//!
//! Only the areas the protocol covers today exist, plus
//! [`EditorHost::contributions`] for what extensions declare without code
//! (themes, languages, grammars, snippets — PLAN.md §18, M9), whose types
//! come from the editor-agnostic `native-osscode-theme` and
//! `native-osscode-languages` crates, and [`EditorHost::workspace`] for
//! what extensions ask of the workspace (M10; its data types come from
//! `native-osscode-workspace`) and [`EditorHost::languages`] for the
//! diagnostics extensions report (M11). What the editor tells extensions — documents
//! opened, changed, saved, closed — goes the other way, through
//! `ExtensionHost`. Asking extensions for completions, hover,
//! definitions and formatting is the other direction too:
//! `ExtensionHost::provide_*`. `documents()` is still to come.

pub use native_osscode_languages as languages;
pub use native_osscode_theme as theme;
pub use native_osscode_workspace as workspace;

use native_osscode_languages::{Grammar, LanguageContribution, SnippetFile};
use native_osscode_theme::color_theme::ColorTheme;
use native_osscode_theme::editor_theme::EditorTheme;
use native_osscode_theme::file_icon_theme::FileIconTheme;
use native_osscode_theme::product_icon_theme::ProductIconTheme;
use native_osscode_workspace::language::Diagnostic;
use native_osscode_workspace::{DocumentEvent, Uri, WorkspaceEdit};
use std::path::Path;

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
    /// `OutputChannel.append` / `appendLine`: text an extension logs to
    /// its named output channel. Ignored unless overridden.
    fn append_output(&self, _channel: &str, _text: &str) {}
}

/// `vscode.workspace`, as far as extensions act on it. (Reading it — folders,
/// open documents — is `native_osscode_workspace::DocumentStore`, which the
/// editor feeds and `ExtensionHost` mirrors into the runtime.)
pub trait WorkspaceHost {
    /// `workspace.applyEdit`: apply `edit` — the text edits to documents
    /// (open or not) and the file operations — and say whether it all
    /// went through. An edit is applied entirely or not at all.
    fn apply_edit(&self, edit: &WorkspaceEdit) -> EditOutcome;
}

/// The result of [`WorkspaceHost::apply_edit`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditOutcome {
    pub applied: bool,
    /// The changes the edit made to open documents. Handing them back here
    /// has the host tell the extension *before* it learns the outcome, so
    /// that once `applyEdit` resolves the extension's documents are up to
    /// date. An editor that applies edits asynchronously returns none and
    /// reports the changes itself later; `applyEdit` then resolves first.
    pub events: Vec<DocumentEvent>,
}

impl EditOutcome {
    pub fn refused() -> Self {
        Self::default()
    }
}

/// A [`WorkspaceHost`] that refuses every edit: the default for an editor
/// that does not let extensions change documents.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoWorkspace;

impl WorkspaceHost for NoWorkspace {
    fn apply_edit(&self, _: &WorkspaceEdit) -> EditOutcome {
        EditOutcome::refused()
    }
}

/// `vscode.languages`, as far as extensions push to the editor. (The
/// providers — completion, hover, definition, formatting — are the other
/// way around: the editor asks `ExtensionHost`.)
pub trait LanguageHost {
    /// `DiagnosticCollection.set(uri, diagnostics)`: from now on, what
    /// `collection` reports for `uri` is exactly `diagnostics` (possibly
    /// none). The editor merges collections; each replaces only its own.
    fn set_diagnostics(&self, collection: &str, uri: &Uri, diagnostics: &[Diagnostic]);
    /// `delete(uri)` when `uri` is given; otherwise `clear()` or
    /// `dispose()`: `collection` reports nothing at all.
    fn clear_diagnostics(&self, collection: &str, uri: Option<&Uri>);
}

/// A [`LanguageHost`] that ignores every diagnostic.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLanguages;

impl LanguageHost for NoLanguages {
    fn set_diagnostics(&self, _: &str, _: &Uri, _: &[Diagnostic]) {}
    fn clear_diagnostics(&self, _: &str, _: Option<&Uri>) {}
}

/// The extension a declarative contribution comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContributingExtension<'a> {
    /// `publisher.name`, as written.
    pub id: &'a str,
    /// Its folder, which the contributions' relative paths (icons, fonts,
    /// configuration files) start from.
    pub location: &'a Path,
}

/// What extensions declare in their manifest and the host loads natively,
/// without a JS runtime. Every contribution arrives already read and
/// validated the way VS Code does; the editor decides what to show.
///
/// Languages come first, so that a registry
/// ([`native_osscode_languages::LanguageRegistry`]) knows them when the
/// grammars and snippets that name them arrive. VS Code ignores a grammar
/// or snippets for a language nobody registers; only the editor, which
/// knows its own languages, can apply that rule.
pub trait ContributionHost {
    /// `contributes.languages`.
    fn add_language(&self, extension: ContributingExtension<'_>, language: &LanguageContribution);
    /// `contributes.grammars`: a TextMate grammar for the editor's
    /// tokenizer.
    fn add_grammar(&self, extension: ContributingExtension<'_>, grammar: &Grammar);
    /// `contributes.snippets`: one file, possibly for several languages.
    fn add_snippets(&self, extension: ContributingExtension<'_>, snippets: &SnippetFile);
    /// `contributes.themes`: the theme as VS Code applies it, and translated
    /// into editor slots.
    fn add_color_theme(
        &self,
        extension: ContributingExtension<'_>,
        theme: &ColorTheme,
        editor_theme: &EditorTheme,
    );
    /// `contributes.iconThemes`.
    fn add_file_icon_theme(&self, extension: ContributingExtension<'_>, theme: &FileIconTheme);
    /// `contributes.productIconThemes`.
    fn add_product_icon_theme(
        &self,
        extension: ContributingExtension<'_>,
        theme: &ProductIconTheme,
    );
}

/// A [`ContributionHost`] that ignores everything: the default for an
/// editor that shows no declarative contributions.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoContributions;

impl ContributionHost for NoContributions {
    fn add_language(&self, _: ContributingExtension<'_>, _: &LanguageContribution) {}
    fn add_grammar(&self, _: ContributingExtension<'_>, _: &Grammar) {}
    fn add_snippets(&self, _: ContributingExtension<'_>, _: &SnippetFile) {}
    fn add_color_theme(&self, _: ContributingExtension<'_>, _: &ColorTheme, _: &EditorTheme) {}
    fn add_file_icon_theme(&self, _: ContributingExtension<'_>, _: &FileIconTheme) {}
    fn add_product_icon_theme(&self, _: ContributingExtension<'_>, _: &ProductIconTheme) {}
}

/// Everything an editor exposes to extensions.
pub trait EditorHost {
    fn commands(&self) -> &dyn CommandHost;
    fn window(&self) -> &dyn WindowHost;
    /// What extensions ask of the workspace; refused unless overridden.
    fn workspace(&self) -> &dyn WorkspaceHost {
        &NoWorkspace
    }
    /// Where diagnostics go; ignored unless overridden.
    fn languages(&self) -> &dyn LanguageHost {
        &NoLanguages
    }
    /// Where declarative contributions go; ignored unless overridden.
    fn contributions(&self) -> &dyn ContributionHost {
        &NoContributions
    }
}
