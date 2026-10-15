//! The data of `vscode.languages` (M11): diagnostics an extension reports,
//! and what its completion, hover, definition and formatting providers
//! answer. Plain data, with no behavior beyond constructors.

use crate::edit::TextEdit;
use crate::position::Range;
use crate::uri::Uri;

/// `vscode.DiagnosticSeverity`. VS Code numbers them Error = 0 … Hint = 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiagnosticSeverity {
    #[default]
    Error,
    Warning,
    Information,
    Hint,
}

impl DiagnosticSeverity {
    pub fn from_number(number: u8) -> Option<Self> {
        Some(match number {
            0 => Self::Error,
            1 => Self::Warning,
            2 => Self::Information,
            3 => Self::Hint,
            _ => return None,
        })
    }

    pub fn number(self) -> u8 {
        self as u8
    }
}

/// `vscode.DiagnosticTag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticTag {
    Unnecessary,
    Deprecated,
}

impl DiagnosticTag {
    /// VS Code numbers them Unnecessary = 1, Deprecated = 2.
    pub fn from_number(number: u8) -> Option<Self> {
        match number {
            1 => Some(Self::Unnecessary),
            2 => Some(Self::Deprecated),
            _ => None,
        }
    }

    pub fn number(self) -> u8 {
        match self {
            Self::Unnecessary => 1,
            Self::Deprecated => 2,
        }
    }
}

/// `vscode.Diagnostic`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    pub message: String,
    pub severity: DiagnosticSeverity,
    pub source: Option<String>,
    /// A code, stringified: numbers and `{ value, target }` objects both
    /// reach the editor as their value.
    pub code: Option<String>,
    pub tags: Vec<DiagnosticTag>,
}

/// `vscode.MarkdownString` or a plain string: `markdown` says which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkupContent {
    pub value: String,
    pub markdown: bool,
}

/// `vscode.CompletionItem`, as far as editors use it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompletionItem {
    pub label: String,
    /// `vscode.CompletionItemKind`, kept as VS Code's number (Text = 0 …
    /// TypeParameter = 24): editors map it to their own icons.
    pub kind: Option<u8>,
    pub detail: Option<String>,
    pub documentation: Option<MarkupContent>,
    /// Inserted instead of the label, when set.
    pub insert_text: Option<String>,
    /// The text inserted (`insert_text`, or the text of `text_edit`) is a
    /// snippet: `$1` and `${2:name}` are tab stops, not characters.
    pub insert_text_is_snippet: bool,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    /// Replaces the word under the cursor, when set; wins over
    /// `insert_text`.
    pub text_edit: Option<TextEdit>,
    /// Applied with the item, elsewhere in the document (an auto-import).
    pub additional_text_edits: Vec<TextEdit>,
    /// `(provider, token)` of the extension's `resolveCompletionItem`, when it
    /// has one: pass the item to `ExtensionHost::resolve_completion`.
    pub resolve: Option<(u64, u64)>,
}

/// What a completion provider answered, all providers merged.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompletionList {
    pub items: Vec<CompletionItem>,
    /// Typing more may give different items: ask again instead of
    /// filtering this list.
    pub is_incomplete: bool,
}

/// `vscode.Hover`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hover {
    pub contents: Vec<MarkupContent>,
    pub range: Option<Range>,
}

/// `vscode.Location` (a `LocationLink`'s target, too).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub uri: Uri,
    pub range: Range,
}

/// Which feature a provider offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Completion,
    Hover,
    Definition,
    /// `registerDocumentFormattingEditProvider`.
    Formatting,
    /// `registerDocumentRangeFormattingEditProvider`.
    RangeFormatting,
    /// `registerCodeActionsProvider`.
    CodeActions,
    Declaration,
    Implementation,
    TypeDefinition,
    References,
    DocumentHighlight,
    DocumentSymbol,
    WorkspaceSymbol,
    FoldingRange,
    SelectionRange,
    DocumentLink,
    Rename,
    SignatureHelp,
    OnTypeFormatting,
    CodeLens,
    InlayHints,
    InlineCompletion,
    InlineValues,
    LinkedEditingRange,
    Color,
    SemanticTokens,
    SemanticTokensRange,
    CallHierarchy,
    TypeHierarchy,
    /// `registerTextDocumentContentProvider`: virtual documents of a scheme.
    TextContent,
}

/// A command an editor runs, as `vscode.Command`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub command: String,
    pub title: String,
    /// JSON, as the extension gave them; pass them back to
    /// `ExtensionHost::execute_command_with`.
    pub arguments: Vec<serde_json::Value>,
}

/// `vscode.CodeAction`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    /// A dotted `CodeActionKind` value: `quickfix`, `source.fixAll`...
    pub kind: Option<String>,
    /// Applied first, when set.
    pub edit: Option<crate::WorkspaceEdit>,
    /// Run after the edit, when set.
    pub command: Option<Command>,
    pub is_preferred: bool,
}

/// Formatting options the editor passes to a formatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormattingOptions {
    pub tab_size: u32,
    pub insert_spaces: bool,
}

impl Default for FormattingOptions {
    fn default() -> Self {
        Self {
            tab_size: 4,
            insert_spaces: true,
        }
    }
}
