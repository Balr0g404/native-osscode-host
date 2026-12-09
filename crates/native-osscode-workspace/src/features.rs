//! The data of the language features beyond completion, hover, definition
//! and formatting (M13): what references, symbols, folding, rename,
//! signature help, code lenses, inlay hints, colors, semantic tokens and the
//! hierarchies provide. Plain data, like `language.rs`: numbers that VS Code
//! gives enums (`SymbolKind`, `InlayHintKind`, ...) stay VS Code's numbers,
//! for the editor to map to its own icons and styles.

use crate::edit::TextEdit;
use crate::language::{Command, Location, MarkupContent};
use crate::position::{Position, Range};
use crate::uri::Uri;

/// `DocumentHighlightKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HighlightKind {
    #[default]
    Text,
    Read,
    Write,
}

impl HighlightKind {
    pub fn from_number(number: u8) -> Self {
        match number {
            1 => Self::Read,
            2 => Self::Write,
            _ => Self::Text,
        }
    }
}

/// `DocumentHighlight`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentHighlight {
    pub range: Range,
    pub kind: HighlightKind,
}

/// `DocumentSymbol`; a flat `SymbolInformation` is one without children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    pub detail: Option<String>,
    /// `SymbolKind`: File = 0 … TypeParameter = 25.
    pub kind: u8,
    /// `SymbolTag`: Deprecated = 1.
    pub tags: Vec<u8>,
    pub range: Range,
    pub selection_range: Range,
    pub children: Vec<DocumentSymbol>,
}

/// `WorkspaceSymbol` / `SymbolInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: u8,
    pub tags: Vec<u8>,
    pub container_name: Option<String>,
    pub location: Location,
}

/// `FoldingRangeKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldingRangeKind {
    Comment,
    Imports,
    Region,
}

/// `FoldingRange`: whole lines, `start_line <= end_line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldingRange {
    pub start_line: u32,
    pub end_line: u32,
    pub kind: Option<FoldingRangeKind>,
}

/// `DocumentLink`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLink {
    pub range: Range,
    pub target: Option<Uri>,
    pub tooltip: Option<String>,
}

/// What `prepareRename` found renamable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareRename {
    pub range: Range,
    pub placeholder: Option<String>,
}

/// A parameter's label in a signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParameterLabel {
    Text(String),
    /// UTF-16 offsets `[start, end)` into the signature's label.
    Offsets(u32, u32),
}

/// `ParameterInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterInformation {
    pub label: ParameterLabel,
    pub documentation: Option<MarkupContent>,
}

/// `SignatureInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureInformation {
    pub label: String,
    pub documentation: Option<MarkupContent>,
    pub parameters: Vec<ParameterInformation>,
    pub active_parameter: Option<u32>,
}

/// `SignatureHelp`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignatureHelp {
    pub signatures: Vec<SignatureInformation>,
    pub active_signature: u32,
    pub active_parameter: u32,
}

/// `CodeLens`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLens {
    pub range: Range,
    pub command: Option<Command>,
}

/// `InlayHintKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlayHintKind {
    Type,
    Parameter,
}

/// `InlayHint`; a label made of parts is joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub position: Position,
    pub label: String,
    pub kind: Option<InlayHintKind>,
    pub tooltip: Option<MarkupContent>,
    pub padding_left: bool,
    pub padding_right: bool,
    pub text_edits: Vec<TextEdit>,
}

/// `InlineCompletionItem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineCompletion {
    pub insert_text: String,
    /// What the text replaces; the cursor position when absent.
    pub range: Option<Range>,
    pub filter_text: Option<String>,
    pub command: Option<Command>,
}

/// `InlineValue`: what a debugger shows next to the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineValue {
    Text {
        range: Range,
        text: String,
    },
    VariableLookup {
        range: Range,
        variable_name: Option<String>,
        case_sensitive: bool,
    },
    EvaluatableExpression {
        range: Range,
        expression: Option<String>,
    },
}

/// Where the debugger stopped, for `InlineValuesProvider`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineValueContext {
    pub frame_id: i64,
    pub stopped_location: Range,
}

/// `LinkedEditingRanges`: ranges edited together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedEditingRanges {
    pub ranges: Vec<Range>,
    pub word_pattern: Option<String>,
}

/// `Color`: components from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

/// `ColorInformation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorInformation {
    /// The provider that found it, which also writes it
    /// (`provideColorPresentations`).
    pub provider_id: u64,
    pub range: Range,
    pub color: Color,
}

/// `ColorPresentation`: one way to write a color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorPresentation {
    pub label: String,
    pub text_edit: Option<TextEdit>,
    pub additional_text_edits: Vec<TextEdit>,
}

/// `SemanticTokensLegend`: what the numbers in [`SemanticTokens`] mean.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticTokensLegend {
    pub token_types: Vec<String>,
    pub token_modifiers: Vec<String>,
}

/// One decoded semantic token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticToken {
    pub line: u32,
    /// UTF-16 column.
    pub start: u32,
    pub length: u32,
    /// Index into the legend's `token_types`.
    pub token_type: u32,
    /// Bit set over the legend's `token_modifiers`.
    pub modifiers: u32,
}

/// `SemanticTokens`, as the LSP encodes them: five numbers per token —
/// line and start relative to the previous token, length, type, modifiers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticTokens {
    pub result_id: Option<String>,
    pub data: Vec<u32>,
    /// What the numbers in `data` mean: the answering provider's legend.
    pub legend: SemanticTokensLegend,
}

impl SemanticTokens {
    /// The tokens with absolute positions. A trailing partial token is
    /// ignored, and positions saturate rather than overflow: the data comes
    /// from an extension.
    pub fn decode(&self) -> Vec<SemanticToken> {
        let (mut line, mut start) = (0u32, 0u32);
        self.data
            .chunks_exact(5)
            .map(|token| {
                let (delta_line, delta_start) = (token[0], token[1]);
                line = line.saturating_add(delta_line);
                start = if delta_line == 0 {
                    start.saturating_add(delta_start)
                } else {
                    delta_start
                };
                SemanticToken {
                    line,
                    start,
                    length: token[2],
                    token_type: token[3],
                    modifiers: token[4],
                }
            })
            .collect()
    }
}

/// A `CallHierarchyItem` or `TypeHierarchyItem`. Hand it back to the host
/// to ask for its calls, supertypes or subtypes: `provider_id` and `handle`
/// name the extension's own object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HierarchyItem {
    pub provider_id: u64,
    pub handle: u64,
    pub name: String,
    pub kind: u8,
    pub tags: Vec<u8>,
    pub detail: Option<String>,
    pub uri: Uri,
    pub range: Range,
    pub selection_range: Range,
}

/// `CallHierarchyIncomingCall`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingCall {
    pub from: HierarchyItem,
    pub from_ranges: Vec<Range>,
}

/// `CallHierarchyOutgoingCall`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingCall {
    pub to: HierarchyItem,
    pub from_ranges: Vec<Range>,
}
