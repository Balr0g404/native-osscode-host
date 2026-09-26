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
//! `native-osscode-languages` crates. `workspace()`, `documents()` and
//! `languages()` arrive with M10 (Workspace/Documents) and M11
//! (Languages/Diagnostics).

pub use native_osscode_languages as languages;
pub use native_osscode_theme as theme;

use native_osscode_languages::{Grammar, LanguageContribution, SnippetFile};
use native_osscode_theme::color_theme::ColorTheme;
use native_osscode_theme::editor_theme::EditorTheme;
use native_osscode_theme::file_icon_theme::FileIconTheme;
use native_osscode_theme::product_icon_theme::ProductIconTheme;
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
    /// Where declarative contributions go; ignored unless overridden.
    fn contributions(&self) -> &dyn ContributionHost {
        &NoContributions
    }
}
