//! `EditorHost` API (docs/PLAN.md §20): the surface an IDE implements so that
//! native-osscode-host can reflect what VS Code extensions do. It contains
//! no Zed, GPUI or OS-specific types, so any editor (Zed, Lapce, the Rust
//! `TestEditor`, ...) can implement it.
//!
//! Methods take `&self`: the host calls them from its extension-runtime side,
//! off the editor's critical path (docs/PLAN.md §3), and implementations are
//! expected to forward to their UI thread (or record, for tests).
//!
//! Only the areas the protocol covers today exist, plus
//! [`EditorHost::contributions`] for what extensions declare without code
//! (themes, languages, grammars, snippets — docs/PLAN.md §18, M9), whose types
//! come from the editor-agnostic `native-osscode-theme` and
//! `native-osscode-languages` crates, and [`EditorHost::workspace`] for
//! what extensions ask of the workspace (M10; its data types come from
//! `native-osscode-workspace`) and [`EditorHost::languages`] for the
//! diagnostics extensions report (M11). What the editor tells extensions — documents
//! opened, changed, saved, closed — goes the other way, through
//! `ExtensionHost`. Asking extensions for completions, hover,
//! definitions and formatting is the other direction too:
//! `ExtensionHost::provide_*`. `documents()` is still to come.

pub mod decoration;
pub mod status;
pub mod testing;
pub mod tree;
pub mod webview;

pub use native_osscode_languages as languages;
pub use native_osscode_theme as theme;
pub use native_osscode_workspace as workspace;

use decoration::{DecorationHost, NoDecorations};
use native_osscode_languages::{Grammar, LanguageConfiguration, LanguageContribution, SnippetFile};
use native_osscode_theme::color_theme::ColorTheme;
use native_osscode_theme::editor_theme::EditorTheme;
use native_osscode_theme::file_icon_theme::FileIconTheme;
use native_osscode_theme::product_icon_theme::ProductIconTheme;
use native_osscode_workspace::language::{Diagnostic, ProviderKind};
use native_osscode_workspace::{DocumentEvent, Uri, WorkspaceEdit};
use status::{NoStatus, StatusHost};
use std::path::Path;
use testing::{NoTesting, TestingHost};
use tree::{NoTrees, TreeHost};
use webview::{NoWebviews, WebviewHost};

/// `vscode.commands`.
pub trait CommandHost {
    /// An extension registered `command`; the editor should make it
    /// invokable (command palette, keybindings, ...).
    fn register_command(&self, command: &str);

    /// An extension set a key its `when` clauses read (`setContext`), or
    /// (`None`) unset it. Keys are shared by all extensions.
    fn set_context(&self, _key: &str, _value: Option<&serde_json::Value>) {}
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
    /// What a provider of `kind` answers has changed (its code lenses,
    /// inlay hints, semantic tokens or folding ranges, or — with `uri` —
    /// the text of one virtual document): ask again for what is shown.
    /// Ignored unless overridden.
    fn provider_changed(&self, _kind: ProviderKind, _uri: Option<&Uri>) {}
    /// `setLanguageConfiguration`: comments, brackets, indentation... of a
    /// language, over what its configuration files say
    /// ([`LanguageConfiguration::combine`], this one last). `None`: the
    /// registration named `key` is over. Ignored unless overridden.
    fn set_language_configuration(
        &self,
        _key: &str,
        _language: &str,
        _configuration: Option<&LanguageConfiguration>,
    ) {
    }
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

/// An item of a quick pick.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickPickItem {
    pub label: String,
    pub description: Option<String>,
    pub detail: Option<String>,
    /// Starts selected (`canPickMany`).
    pub picked: bool,
    /// A separator line, not a choice.
    pub separator: bool,
}

/// A file filter of an open or save dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Something an extension asks of the user or the desktop. The editor
/// answers with the matching [`Answer`], or dismisses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// `window.showQuickPick`, `window.createQuickPick`. Answered by
    /// [`Answer::Choices`].
    QuickPick {
        items: Vec<QuickPickItem>,
        can_pick_many: bool,
        title: Option<String>,
        placeholder: Option<String>,
    },
    /// `window.showOpenDialog`. Answered by [`Answer::Uris`].
    OpenDialog {
        can_select_files: bool,
        can_select_folders: bool,
        can_select_many: bool,
        default_uri: Option<Uri>,
        title: Option<String>,
        open_label: Option<String>,
        filters: Vec<DialogFilter>,
    },
    /// `window.showSaveDialog`. Answered by [`Answer::Uris`] (at most one).
    SaveDialog {
        default_uri: Option<Uri>,
        title: Option<String>,
        save_label: Option<String>,
        filters: Vec<DialogFilter>,
    },
    /// `window.showTextDocument`: show the document, selecting `selection`
    /// when given. Answered by [`Answer::Done`].
    ShowDocument {
        uri: Uri,
        selection: Option<native_osscode_workspace::Range>,
        preserve_focus: bool,
        preview: bool,
    },
    /// `TextEditor.selection = ...`, `selections = [...]`: move the cursors of
    /// the editor that shows the document, and bring the first one into view.
    /// The first is the main one; there is at least one. Answered by
    /// [`Answer::Done`].
    Select {
        uri: Uri,
        selections: Vec<native_osscode_workspace::Selection>,
    },
    /// `env.openExternal`: open the link in the desktop's handler. Answered
    /// by [`Answer::Done`].
    OpenExternal { uri: Uri },
    /// `window.showInputBox`. Answered by [`Answer::Text`].
    InputBox {
        title: Option<String>,
        prompt: Option<String>,
        value: Option<String>,
        placeholder: Option<String>,
        password: bool,
        /// Why the previous answer was refused, when this asks again.
        validation_message: Option<String>,
    },
    /// `window.showInformationMessage(message, ...items)` and the like, when
    /// there are items or the message is modal. Answered by
    /// [`Answer::Choices`] (the item chosen, or none).
    Message {
        severity: MessageSeverity,
        message: String,
        detail: Option<String>,
        modal: bool,
        items: Vec<String>,
    },
    /// `env.clipboard.readText`. Answered by [`Answer::Text`].
    ClipboardRead,
    /// `env.clipboard.writeText`. Answered by [`Answer::Done`].
    ClipboardWrite { text: String },
    /// `workspace.save` (`uri` set) and `saveAll`. Answered by
    /// [`Answer::Done`].
    SaveDocuments {
        uri: Option<Uri>,
        include_untitled: bool,
    },
    /// `workspace.saveAs`. Answered by [`Answer::Uris`] (at most one).
    SaveDocumentAs { uri: Uri },
    /// `workspace.updateWorkspaceFolders`. Answered by [`Answer::Done`].
    UpdateWorkspaceFolders {
        start: u32,
        delete_count: Option<u32>,
        add: Vec<(Uri, Option<String>)>,
    },
    /// `languages.setTextDocumentLanguage`. Answered by [`Answer::Done`].
    SetLanguage { uri: Uri, language_id: String },
    /// `commands.executeCommand` of a command the extension did not register:
    /// one of the editor's own (`workbench.action.files.save`...). Answered by
    /// [`Answer::Text`]: the JSON of what it returned (`null` for nothing), or
    /// `None` when there is no such command; by [`Answer::Failed`] when it
    /// failed. The command may be another extension's: an editor that runs
    /// several has it run there.
    ExecuteCommand {
        command: String,
        arguments: Vec<serde_json::Value>,
    },
    /// `commands.getCommands`. Answered by [`Answer::Commands`].
    Commands,
    /// `debug.startDebugging`: the editor has the extension of this
    /// configuration's `type` start the session
    /// (`ExtensionHost::start_debug_session`) and connects its debugger's
    /// client. Answered by [`Answer::Done`].
    StartDebugging {
        configuration: serde_json::Value,
        folder: Option<Uri>,
        /// The session this one belongs to, by its id.
        parent: Option<String>,
        /// Only run the program.
        no_debug: bool,
    },
}

/// The answer to an [`Ask`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Indices into the quick pick's items; empty when dismissed.
    Choices(Vec<usize>),
    /// Chosen files; empty when dismissed.
    Uris(Vec<Uri>),
    /// Whether it was done.
    Done(bool),
    /// What was typed or read; `None` when dismissed.
    Text(Option<String>),
    /// The ids of the commands there are, the asking extension's own or not.
    Commands(Vec<String>),
    /// The command failed, with this message: the extension gets the error.
    Failed(String),
}

impl Ask {
    /// The answer of someone who dismisses the question: nothing chosen,
    /// not done.
    pub fn dismissed(&self) -> Answer {
        match self {
            Ask::QuickPick { .. } | Ask::Message { .. } => Answer::Choices(Vec::new()),
            Ask::OpenDialog { .. } | Ask::SaveDialog { .. } | Ask::SaveDocumentAs { .. } => {
                Answer::Uris(Vec::new())
            }
            Ask::ShowDocument { .. }
            | Ask::Select { .. }
            | Ask::OpenExternal { .. }
            | Ask::ClipboardWrite { .. }
            | Ask::SaveDocuments { .. }
            | Ask::UpdateWorkspaceFolders { .. }
            | Ask::StartDebugging { .. }
            | Ask::SetLanguage { .. } => Answer::Done(false),
            Ask::InputBox { .. } | Ask::ClipboardRead | Ask::ExecuteCommand { .. } => {
                Answer::Text(None)
            }
            Ask::Commands => Answer::Commands(Vec::new()),
        }
    }
}

/// What moved the cursors of an editor (`TextEditorSelectionChangeKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionChangeKind {
    Keyboard,
    Mouse,
    Command,
}

/// What an extension asks of the person at the keyboard (docs/PLAN.md §20).
pub trait PromptHost {
    /// An extension asks `ask`, identified by `ask_id`. Return the answer
    /// when it is known now; return `None` to answer later with
    /// `ExtensionHost::answer(ask_id, ..)` (a dialog the person is still
    /// looking at). The extension keeps running meanwhile.
    fn ask(&self, ask_id: u64, ask: &Ask) -> Option<Answer>;

    /// Whether this editor shows [`Ask::Message`] (a message with buttons).
    /// When it does not, the host shows the message as a plain notification,
    /// without its buttons, rather than lose it.
    fn shows_messages(&self) -> bool {
        false
    }
}

/// A [`PromptHost`] that dismisses every question: the default for an
/// editor without prompts.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPrompts;

impl PromptHost for NoPrompts {
    fn ask(&self, _: u64, ask: &Ask) -> Option<Answer> {
        Some(ask.dismissed())
    }
}

/// What a file operation does to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationKind {
    Create,
    Delete,
    Rename,
}

/// One file of a file operation: `old_uri` is set for a rename only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub old_uri: Option<Uri>,
    pub uri: Uri,
}

/// `TextDocumentSaveReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveReason {
    Manual,
    AfterDelay,
    FocusOut,
}

impl SaveReason {
    /// `TextDocumentSaveReason`'s number.
    pub fn number(self) -> u8 {
        match self {
            SaveReason::Manual => 1,
            SaveReason::AfterDelay => 2,
            SaveReason::FocusOut => 3,
        }
    }
}

/// A tab of an editor group (`window.tabGroups`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tab {
    pub label: String,
    /// The document a text tab shows.
    pub uri: Option<Uri>,
    pub active: bool,
    pub dirty: bool,
    pub pinned: bool,
    pub preview: bool,
}

/// A group of tabs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabGroup {
    pub active: bool,
    pub tabs: Vec<Tab>,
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
    /// Questions extensions ask the person; dismissed unless overridden.
    fn prompts(&self) -> &dyn PromptHost {
        &NoPrompts
    }
    /// What extensions draw over the text; ignored unless overridden.
    fn decorations(&self) -> &dyn DecorationHost {
        &NoDecorations
    }
    /// The panels extensions fill; ignored unless overridden.
    fn trees(&self) -> &dyn TreeHost {
        &NoTrees
    }
    /// Webviews; not shown unless overridden.
    fn webviews(&self) -> &dyn WebviewHost {
        &NoWebviews
    }
    /// Tests; ignored unless overridden.
    fn testing(&self) -> &dyn TestingHost {
        &NoTesting
    }
    /// The status bar and progress; ignored unless overridden.
    fn status(&self) -> &dyn StatusHost {
        &NoStatus
    }
    /// Where declarative contributions go; ignored unless overridden.
    fn contributions(&self) -> &dyn ContributionHost {
        &NoContributions
    }
}
