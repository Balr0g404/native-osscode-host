//! The host's language types ⇄ LSP's JSON. Columns are UTF-16 units on both
//! sides (LSP's default, VS Code's only), so positions pass through as they
//! are.

use native_osscode_api::workspace::features::{
    CodeLens, DocumentHighlight, DocumentLink, DocumentSymbol, FoldingRange, FoldingRangeKind,
    HighlightKind, InlayHint, InlayHintKind, ParameterLabel, PrepareRename, SignatureHelp,
    WorkspaceSymbol,
};
use native_osscode_api::workspace::language::{
    CodeAction, CompletionItem, CompletionList, Diagnostic, DiagnosticSeverity, DiagnosticTag,
    Hover, Location, MarkupContent,
};
use native_osscode_api::workspace::{
    FileOperation, Position, Range, Selection, TextEdit, Uri, WorkspaceEdit,
};
use serde_json::{json, Map, Value};

/// Most of each thing sent to the client from what a runtime answered: a
/// runtime is not trusted with the client's memory.
pub const MAX_COMPLETION_ITEMS: usize = 10_000;
pub const MAX_LOCATIONS: usize = 1_000;
pub const MAX_EDITS: usize = 10_000;
pub const MAX_DIAGNOSTICS_PER_URI: usize = 5_000;
pub const MAX_URIS_WITH_DIAGNOSTICS: usize = 5_000;
const MAX_HOVER_PARTS: usize = 100;
pub const MAX_SYMBOLS: usize = 10_000;
pub const MAX_SELECTION_POSITIONS: usize = 100;
const MAX_SYMBOL_DEPTH: usize = 32;
pub const MAX_FOLDING_RANGES: usize = 10_000;
pub const MAX_LINKS: usize = 10_000;
pub const MAX_INLAY_HINTS: usize = 10_000;
pub const MAX_CODE_LENSES: usize = 5_000;
const MAX_SIGNATURES: usize = 100;
/// LSP's last symbol kind (TypeParameter).
const MAX_SYMBOL_KIND: u32 = 26;
/// LSP's last completion item kind (TypeParameter).
const MAX_COMPLETION_KIND: u32 = 25;

pub fn position_from(value: &Value) -> Option<Position> {
    let number = |key: &str| {
        value
            .get(key)?
            .as_u64()
            .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
    };
    Some(Position::new(number("line")?, number("character")?))
}

pub fn range_from(value: &Value) -> Option<Range> {
    Some(Range::new(
        position_from(value.get("start")?)?,
        position_from(value.get("end")?)?,
    ))
}

/// The cursors of an editor: all of them, or none when one is malformed.
pub fn selections_from(value: &Value) -> Option<Vec<Selection>> {
    let position = |selection: &Value, key| position_from(selection.get(key)?);
    value
        .as_array()?
        .iter()
        .map(|selection| {
            Some(Selection::new(
                position(selection, "anchor")?,
                position(selection, "active")?,
            ))
        })
        .collect()
}

pub fn position_json(position: Position) -> Value {
    json!({ "line": position.line, "character": position.character })
}

pub fn range_json(range: Range) -> Value {
    json!({ "start": position_json(range.start), "end": position_json(range.end) })
}

/// How a document's uri is written to the client: the text the client used
/// for it, or the normalized form.
pub type UriText<'a> = &'a dyn Fn(&Uri) -> String;

pub fn text_edits_json(edits: &[TextEdit]) -> Value {
    Value::Array(edits.iter().take(MAX_EDITS).map(text_edit_json).collect())
}

pub fn text_edit_json(edit: &TextEdit) -> Value {
    json!({ "range": range_json(edit.range), "newText": edit.new_text })
}

pub fn markup_json(content: &MarkupContent) -> Value {
    json!({
        "kind": if content.markdown { "markdown" } else { "plaintext" },
        "value": content.value,
    })
}

/// One hover from the answers of every provider: their contents one after
/// the other, as VS Code shows them. `null` when there are none.
pub fn hover_json(hovers: &[Hover]) -> Value {
    let contents: Vec<&MarkupContent> = hovers
        .iter()
        .flat_map(|hover| &hover.contents)
        .take(MAX_HOVER_PARTS)
        .collect();
    if contents.is_empty() {
        return Value::Null;
    }
    // Plain text is escaped by being fenced: Markdown would read its
    // asterisks and underscores.
    let value = contents
        .iter()
        .map(|content| {
            if content.markdown {
                content.value.clone()
            } else {
                // A fence longer than any run of backticks in the text.
                let longest = content
                    .value
                    .split(|character| character != '`')
                    .map(str::len)
                    .max()
                    .unwrap_or(0);
                let fence = "`".repeat(longest.max(2) + 1);
                format!("{fence}text\n{}\n{fence}", content.value)
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n---\n\n");
    let mut hover = Map::new();
    hover.insert(
        "contents".into(),
        json!({ "kind": "markdown", "value": value }),
    );
    if let Some(range) = hovers.iter().find_map(|hover| hover.range) {
        hover.insert("range".into(), range_json(range));
    }
    Value::Object(hover)
}

pub fn completion_json(list: &CompletionList) -> Value {
    let items: Vec<Value> = list
        .items
        .iter()
        .take(MAX_COMPLETION_ITEMS)
        .map(|item| {
            let mut entry = Map::new();
            entry.insert("label".into(), json!(item.label));
            // VS Code's kinds start at 0 (Text), LSP's at 1.
            if let Some(kind) = item.kind.map(|kind| u32::from(kind) + 1) {
                if kind <= MAX_COMPLETION_KIND {
                    entry.insert("kind".into(), json!(kind));
                }
            }
            if let Some(detail) = &item.detail {
                entry.insert("detail".into(), json!(detail));
            }
            if let Some(documentation) = &item.documentation {
                entry.insert("documentation".into(), markup_json(documentation));
            }
            if let Some(edit) = &item.text_edit {
                entry.insert("textEdit".into(), text_edit_json(edit));
            } else if let Some(text) = &item.insert_text {
                entry.insert("insertText".into(), json!(text));
            }
            if item.insert_text_is_snippet {
                // LSP: 2 is a snippet, 1 (the default) plain text.
                entry.insert("insertTextFormat".into(), json!(2));
            }
            if let Some(text) = &item.filter_text {
                entry.insert("filterText".into(), json!(text));
            }
            if let Some(text) = &item.sort_text {
                entry.insert("sortText".into(), json!(text));
            }
            if !item.additional_text_edits.is_empty() {
                entry.insert(
                    "additionalTextEdits".into(),
                    text_edits_json(&item.additional_text_edits),
                );
            }
            if let Some((provider, token)) = item.resolve {
                // The client sends it back with `completionItem/resolve`;
                // the server adds the extension it belongs to.
                entry.insert("data".into(), json!({ "p": provider, "t": token }));
            }
            Value::Object(entry)
        })
        .collect();
    json!({ "isIncomplete": list.is_incomplete || list.items.len() > MAX_COMPLETION_ITEMS, "items": items })
}

/// The `(extension, provider, token)` a completion item of ours carries in
/// its `data`.
pub fn completion_handle(item: &Value) -> Option<(String, u64, u64)> {
    let data = item.get("data")?;
    Some((
        data.get("h")?.as_str()?.to_string(),
        data.get("p")?.as_u64()?,
        data.get("t")?.as_u64()?,
    ))
}

/// `item` (as the client sent it back) with what the resolve added.
pub fn merge_resolved_completion(item: &Value, resolved: &CompletionItem) -> Value {
    let mut merged = item.clone();
    let list = CompletionList {
        items: vec![CompletionItem {
            resolve: None,
            ..resolved.clone()
        }],
        is_incomplete: false,
    };
    let json = completion_json(&list);
    let (Some(target), Some(source)) = (merged.as_object_mut(), json["items"][0].as_object())
    else {
        return merged;
    };
    for key in ["detail", "documentation", "additionalTextEdits"] {
        if let Some(value) = source.get(key) {
            target.insert(key.to_string(), value.clone());
        }
    }
    // An item resolved into an edit it did not have keeps the client's.
    for key in ["textEdit", "insertText", "insertTextFormat"] {
        if !target.contains_key(key) {
            if let Some(value) = source.get(key) {
                target.insert(key.to_string(), value.clone());
            }
        }
    }
    merged
}

pub fn locations_json(locations: &[Location], uri_text: UriText) -> Value {
    Value::Array(
        locations
            .iter()
            .take(MAX_LOCATIONS)
            .map(|location| json!({ "uri": uri_text(&location.uri), "range": range_json(location.range) }))
            .collect(),
    )
}

pub fn diagnostic_json(diagnostic: &Diagnostic) -> Value {
    let mut entry = Map::new();
    entry.insert("range".into(), range_json(diagnostic.range));
    entry.insert("message".into(), json!(diagnostic.message));
    entry.insert(
        "severity".into(),
        json!(match diagnostic.severity {
            DiagnosticSeverity::Error => 1,
            DiagnosticSeverity::Warning => 2,
            DiagnosticSeverity::Information => 3,
            DiagnosticSeverity::Hint => 4,
        }),
    );
    if let Some(source) = &diagnostic.source {
        entry.insert("source".into(), json!(source));
    }
    if let Some(code) = &diagnostic.code {
        entry.insert("code".into(), json!(code));
    }
    if !diagnostic.tags.is_empty() {
        let tags: Vec<u8> = diagnostic
            .tags
            .iter()
            .map(|tag| match tag {
                DiagnosticTag::Unnecessary => 1,
                DiagnosticTag::Deprecated => 2,
            })
            .collect();
        entry.insert("tags".into(), json!(tags));
    }
    Value::Object(entry)
}

/// The file operations a client makes as part of a workspace edit
/// (`workspace.workspaceEdit.resourceOperations` of its capabilities). They
/// only exist in `documentChanges`, which Neovim applies without saying so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileOperations {
    pub create: bool,
    pub rename: bool,
    pub delete: bool,
}

impl FileOperations {
    pub fn of(capabilities: &Value) -> Self {
        let kinds = &capabilities["workspace"]["workspaceEdit"]["resourceOperations"];
        let supports = |kind: &str| {
            kinds
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|known| known == kind))
        };
        Self {
            create: supports("create"),
            rename: supports("rename"),
            delete: supports("delete"),
        }
    }
}

/// A workspace edit: the text edits per document (`changes`), or a list of
/// steps (`documentChanges`) when it also creates, renames or deletes files.
/// `None` when the client does not make one of those: an edit that would only
/// half happen is not offered.
pub fn workspace_edit_json(
    edit: &WorkspaceEdit,
    supported: FileOperations,
    uri_text: UriText,
) -> Option<Value> {
    if !edit.file_operations().is_empty() {
        return steps_json(edit, supported, uri_text);
    }
    let mut changes = Map::new();
    for (uri, edits) in edit.entries() {
        let entry = changes
            .entry(uri_text(uri))
            .or_insert_with(|| Value::Array(Vec::new()));
        if let (Value::Array(existing), Value::Array(more)) = (entry, text_edits_json(edits)) {
            existing.extend(more);
        }
    }
    Some(json!({ "changes": changes }))
}

fn steps_json(edit: &WorkspaceEdit, supported: FileOperations, uri_text: UriText) -> Option<Value> {
    let text = |uri: &Uri, edits: Value| {
        json!({
            "textDocument": { "uri": uri_text(uri), "version": null },
            "edits": edits,
        })
    };
    let mut operations = Vec::new();
    // Documents that are no longer there under this name afterwards.
    let mut gone = Vec::new();
    for operation in edit.file_operations().iter().take(MAX_EDITS) {
        match operation {
            FileOperation::Create {
                uri,
                overwrite,
                ignore_if_exists,
                contents,
            } if supported.create => {
                operations.push(json!({
                    "kind": "create",
                    "uri": uri_text(uri),
                    "options": { "overwrite": overwrite, "ignoreIfExists": ignore_if_exists },
                }));
                if let Some(contents) = contents.as_ref().filter(|text| !text.is_empty()) {
                    // In a file that was there, the text would be added to it.
                    if *ignore_if_exists && !overwrite {
                        return None;
                    }
                    let start = Position::new(0, 0);
                    let insert = TextEdit::insert(start, contents.clone());
                    operations.push(text(uri, text_edits_json(&[insert])));
                }
            }
            FileOperation::Rename {
                old_uri,
                new_uri,
                overwrite,
                ignore_if_exists,
            } if supported.rename => {
                gone.push(old_uri);
                operations.push(json!({
                    "kind": "rename",
                    "oldUri": uri_text(old_uri),
                    "newUri": uri_text(new_uri),
                    "options": { "overwrite": overwrite, "ignoreIfExists": ignore_if_exists },
                }));
            }
            FileOperation::Delete {
                uri,
                recursive,
                ignore_if_not_exists,
            } if supported.delete => {
                gone.push(uri);
                operations.push(json!({
                    "kind": "delete",
                    "uri": uri_text(uri),
                    "options": {
                        "recursive": recursive,
                        "ignoreIfNotExists": ignore_if_not_exists,
                    },
                }));
            }
            _ => return None,
        }
    }
    // The order between texts and files is not kept by the runtime: what is
    // written in a file that goes away comes before, the rest after.
    let (before, after): (Vec<_>, Vec<_>) = edit
        .entries()
        .iter()
        .partition(|(uri, _)| gone.contains(&uri));
    let texts = |entries: Vec<&(Uri, Vec<TextEdit>)>| -> Vec<Value> {
        entries
            .into_iter()
            .map(|(uri, edits)| text(uri, text_edits_json(edits)))
            .collect()
    };
    let mut steps = texts(before);
    steps.extend(operations);
    steps.extend(texts(after));
    Some(json!({ "documentChanges": steps }))
}

pub fn code_action_json(
    action: &CodeAction,
    supported: FileOperations,
    uri_text: UriText,
) -> Option<Value> {
    let mut entry = Map::new();
    entry.insert("title".into(), json!(action.title));
    if let Some(kind) = &action.kind {
        entry.insert("kind".into(), json!(kind));
    }
    if let Some(edit) = &action.edit {
        entry.insert(
            "edit".into(),
            workspace_edit_json(edit, supported, uri_text)?,
        );
    }
    if let Some(command) = &action.command {
        entry.insert(
            "command".into(),
            json!({
                "title": command.title,
                "command": command.command,
                "arguments": command.arguments,
            }),
        );
    }
    if action.is_preferred {
        entry.insert("isPreferred".into(), json!(true));
    }
    Some(Value::Object(entry))
}

pub fn highlights_json(highlights: &[DocumentHighlight]) -> Value {
    Value::Array(
        highlights
            .iter()
            .take(MAX_LOCATIONS)
            .map(|highlight| {
                json!({
                    "range": range_json(highlight.range),
                    "kind": match highlight.kind {
                        HighlightKind::Text => 1,
                        HighlightKind::Read => 2,
                        HighlightKind::Write => 3,
                    },
                })
            })
            .collect(),
    )
}

/// VS Code's symbol kinds start at 0 (File), LSP's at 1.
fn symbol_kind(kind: u8) -> u32 {
    (u32::from(kind) + 1).min(MAX_SYMBOL_KIND)
}

fn document_symbol_json(symbol: &DocumentSymbol, depth: usize, budget: &mut usize) -> Value {
    *budget = budget.saturating_sub(1);
    let mut entry = Map::new();
    entry.insert("name".into(), json!(symbol.name));
    if let Some(detail) = &symbol.detail {
        entry.insert("detail".into(), json!(detail));
    }
    entry.insert("kind".into(), json!(symbol_kind(symbol.kind)));
    if !symbol.tags.is_empty() {
        entry.insert("tags".into(), json!(symbol.tags));
    }
    // LSP requires the selection range to be inside the range; clients
    // reject the whole answer otherwise.
    let inside = symbol.range.start <= symbol.selection_range.start
        && symbol.selection_range.end <= symbol.range.end;
    entry.insert("range".into(), range_json(symbol.range));
    entry.insert(
        "selectionRange".into(),
        range_json(if inside {
            symbol.selection_range
        } else {
            symbol.range
        }),
    );
    let mut children = Vec::new();
    if depth < MAX_SYMBOL_DEPTH {
        for child in &symbol.children {
            if *budget == 0 {
                break;
            }
            children.push(document_symbol_json(child, depth + 1, budget));
        }
    }
    entry.insert("children".into(), Value::Array(children));
    Value::Object(entry)
}

/// A document's symbols as a tree, bounded in depth and in total.
pub fn document_symbols_json(symbols: &[DocumentSymbol]) -> Value {
    let mut budget = MAX_SYMBOLS;
    let mut out = Vec::new();
    for symbol in symbols {
        if budget == 0 {
            break;
        }
        out.push(document_symbol_json(symbol, 0, &mut budget));
    }
    Value::Array(out)
}

pub fn workspace_symbols_json(symbols: &[WorkspaceSymbol], uri_text: UriText) -> Value {
    Value::Array(
        symbols
            .iter()
            .take(MAX_SYMBOLS)
            .map(|symbol| {
                let mut entry = Map::new();
                entry.insert("name".into(), json!(symbol.name));
                entry.insert("kind".into(), json!(symbol_kind(symbol.kind)));
                if !symbol.tags.is_empty() {
                    entry.insert("tags".into(), json!(symbol.tags));
                }
                if let Some(container) = &symbol.container_name {
                    entry.insert("containerName".into(), json!(container));
                }
                entry.insert(
                    "location".into(),
                    json!({ "uri": uri_text(&symbol.location.uri), "range": range_json(symbol.location.range) }),
                );
                Value::Object(entry)
            })
            .collect(),
    )
}

pub fn folding_ranges_json(ranges: &[FoldingRange]) -> Value {
    Value::Array(
        ranges
            .iter()
            .take(MAX_FOLDING_RANGES)
            .map(|range| {
                let mut entry = Map::new();
                entry.insert("startLine".into(), json!(range.start_line));
                entry.insert("endLine".into(), json!(range.end_line));
                if let Some(kind) = range.kind {
                    entry.insert(
                        "kind".into(),
                        json!(match kind {
                            FoldingRangeKind::Comment => "comment",
                            FoldingRangeKind::Imports => "imports",
                            FoldingRangeKind::Region => "region",
                        }),
                    );
                }
                Value::Object(entry)
            })
            .collect(),
    )
}

/// The ranges around one position, innermost first, as LSP's chain of
/// parents: each range's parent is the next, larger one. With none, the empty
/// range at the position itself, which is what LSP asks for.
pub fn selection_range_json(chain: &[Range], position: Position) -> Value {
    let mut parent: Option<Value> = None;
    for range in chain.iter().rev() {
        let mut entry = Map::new();
        entry.insert("range".into(), range_json(*range));
        if let Some(parent) = parent.take() {
            entry.insert("parent".into(), parent);
        }
        parent = Some(Value::Object(entry));
    }
    parent.unwrap_or_else(|| json!({ "range": range_json(Range::new(position, position)) }))
}

/// Links that have their target: LSP clients cannot resolve the others here.
pub fn document_links_json(links: &[DocumentLink], uri_text: UriText) -> Value {
    Value::Array(
        links
            .iter()
            .filter_map(|link| {
                let target = link.target.as_ref()?;
                let mut entry = Map::new();
                entry.insert("range".into(), range_json(link.range));
                entry.insert("target".into(), json!(uri_text(target)));
                if let Some(tooltip) = &link.tooltip {
                    entry.insert("tooltip".into(), json!(tooltip));
                }
                Some(Value::Object(entry))
            })
            .take(MAX_LINKS)
            .collect(),
    )
}

pub fn prepare_rename_json(prepared: &PrepareRename) -> Value {
    match &prepared.placeholder {
        Some(placeholder) => {
            json!({ "range": range_json(prepared.range), "placeholder": placeholder })
        }
        None => json!({ "range": range_json(prepared.range) }),
    }
}

pub fn signature_help_json(help: &SignatureHelp) -> Value {
    let signatures: Vec<Value> = help
        .signatures
        .iter()
        .take(MAX_SIGNATURES)
        .map(|signature| {
            let mut entry = Map::new();
            entry.insert("label".into(), json!(signature.label));
            if let Some(documentation) = &signature.documentation {
                entry.insert("documentation".into(), markup_json(documentation));
            }
            let parameters: Vec<Value> = signature
                .parameters
                .iter()
                .take(MAX_SIGNATURES)
                .map(|parameter| {
                    let mut parameter_entry = Map::new();
                    parameter_entry.insert(
                        "label".into(),
                        match &parameter.label {
                            ParameterLabel::Text(text) => json!(text),
                            ParameterLabel::Offsets(start, end) => json!([start, end]),
                        },
                    );
                    if let Some(documentation) = &parameter.documentation {
                        parameter_entry.insert("documentation".into(), markup_json(documentation));
                    }
                    Value::Object(parameter_entry)
                })
                .collect();
            entry.insert("parameters".into(), Value::Array(parameters));
            if let Some(active) = signature.active_parameter {
                entry.insert("activeParameter".into(), json!(active));
            }
            Value::Object(entry)
        })
        .collect();
    json!({
        "signatures": signatures,
        "activeSignature": help.active_signature,
        "activeParameter": help.active_parameter,
    })
}

/// Lenses that already carry their command: what LSP clients can show
/// without a resolve step.
pub fn code_lenses_json(lenses: &[CodeLens]) -> Value {
    Value::Array(
        lenses
            .iter()
            .filter_map(|lens| {
                let command = lens.command.as_ref()?;
                Some(json!({
                    "range": range_json(lens.range),
                    "command": { "title": command.title, "command": command.command, "arguments": command.arguments },
                }))
            })
            .take(MAX_CODE_LENSES)
            .collect(),
    )
}

pub fn inlay_hints_json(hints: &[InlayHint]) -> Value {
    Value::Array(
        hints
            .iter()
            .take(MAX_INLAY_HINTS)
            .map(|hint| {
                let mut entry = Map::new();
                entry.insert("position".into(), position_json(hint.position));
                entry.insert("label".into(), json!(hint.label));
                match hint.kind {
                    Some(InlayHintKind::Type) => {
                        entry.insert("kind".into(), json!(1));
                    }
                    Some(InlayHintKind::Parameter) => {
                        entry.insert("kind".into(), json!(2));
                    }
                    None => {}
                }
                if let Some(tooltip) = &hint.tooltip {
                    entry.insert("tooltip".into(), markup_json(tooltip));
                }
                if hint.padding_left {
                    entry.insert("paddingLeft".into(), json!(true));
                }
                if hint.padding_right {
                    entry.insert("paddingRight".into(), json!(true));
                }
                if !hint.text_edits.is_empty() {
                    entry.insert("textEdits".into(), text_edits_json(&hint.text_edits));
                }
                Value::Object(entry)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_osscode_api::workspace::language::CompletionItem;

    #[test]
    fn positions_and_ranges_read_and_write_back() {
        let range = range_from(&json!({
            "start": { "line": 1, "character": 2 },
            "end": { "line": 3, "character": 4 },
        }))
        .unwrap();
        assert_eq!(range_json(range)["end"]["character"], 4);
        assert!(
            range_from(&json!({ "start": { "line": -1, "character": 0 }, "end": {} })).is_none()
        );
        // Out of 32 bits: clamped, and validated later against the document.
        let huge = position_from(&json!({ "line": 99999999999u64, "character": 0 })).unwrap();
        assert_eq!(huge.line, u32::MAX);
    }

    #[test]
    fn completion_kinds_shift_by_one_and_edits_win_over_insert_text() {
        let list = CompletionList {
            is_incomplete: true,
            items: vec![CompletionItem {
                label: "a".into(),
                kind: Some(13),
                insert_text: Some("ignored".into()),
                text_edit: Some(TextEdit::replace(
                    Range::new(Position::new(0, 0), Position::new(0, 1)),
                    "a()",
                )),
                ..Default::default()
            }],
        };
        let json = completion_json(&list);
        assert_eq!(json["isIncomplete"], true);
        assert_eq!(
            json["items"][0]["kind"], 14,
            "Keyword is 13 in VS Code, 14 in LSP"
        );
        assert_eq!(json["items"][0]["textEdit"]["newText"], "a()");
        assert!(json["items"][0].get("insertText").is_none());
    }

    #[test]
    fn hovers_join_and_plain_text_is_fenced() {
        assert_eq!(hover_json(&[]), Value::Null);
        let hovers = [
            Hover {
                contents: vec![MarkupContent {
                    value: "*x*".into(),
                    markdown: false,
                }],
                range: None,
            },
            Hover {
                contents: vec![MarkupContent {
                    value: "**y**".into(),
                    markdown: true,
                }],
                range: None,
            },
        ];
        let value = hover_json(&hovers)["contents"]["value"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(value.starts_with("```text\n*x*\n```"), "{value}");
        assert!(value.ends_with("**y**"), "{value}");
    }

    #[test]
    fn plain_text_with_backticks_cannot_break_out_of_its_fence() {
        let hovers = [Hover {
            contents: vec![MarkupContent {
                value: "a ````` b\n```\n**bold**".into(),
                markdown: false,
            }],
            range: None,
        }];
        let value = hover_json(&hovers)["contents"]["value"]
            .as_str()
            .unwrap()
            .to_string();
        let fence = "``````";
        assert!(value.starts_with(&format!("{fence}text\n")), "{value}");
        assert!(value.ends_with(&format!("\n{fence}")), "{value}");
    }

    #[test]
    fn what_a_runtime_returns_is_bounded() {
        let list = CompletionList {
            is_incomplete: false,
            items: vec![
                CompletionItem {
                    label: "x".into(),
                    kind: Some(200),
                    ..Default::default()
                };
                MAX_COMPLETION_ITEMS + 5
            ],
        };
        let json = completion_json(&list);
        assert_eq!(
            json["items"].as_array().unwrap().len(),
            MAX_COMPLETION_ITEMS
        );
        assert_eq!(json["isIncomplete"], true, "cut lists say so");
        assert!(
            json["items"][0].get("kind").is_none(),
            "an out-of-range kind is dropped"
        );
        let edits =
            vec![
                TextEdit::replace(Range::new(Position::new(0, 0), Position::new(0, 0)), "x");
                MAX_EDITS + 1
            ];
        assert_eq!(text_edits_json(&edits).as_array().unwrap().len(), MAX_EDITS);
    }

    #[test]
    fn an_empty_selection_chain_is_the_empty_range_at_the_position() {
        let here = Position::new(3, 7);
        let json = selection_range_json(&[], here);
        assert_eq!(json["range"]["start"], json!({ "line": 3, "character": 7 }));
        assert_eq!(json["range"]["end"], json!({ "line": 3, "character": 7 }));
        let chain = [
            Range::new(Position::new(3, 7), Position::new(3, 9)),
            Range::new(Position::new(3, 0), Position::new(3, 80)),
        ];
        let json = selection_range_json(&chain, here);
        assert_eq!(json["range"]["end"]["character"], 9);
        assert_eq!(
            json["parent"]["range"]["end"]["character"], 80,
            "larger ranges are parents"
        );
    }

    #[test]
    fn a_symbol_whose_selection_is_outside_its_range_is_made_valid() {
        let symbol = DocumentSymbol {
            name: "s".into(),
            detail: None,
            kind: 4,
            tags: Vec::new(),
            range: Range::new(Position::new(1, 0), Position::new(2, 0)),
            selection_range: Range::new(Position::new(5, 0), Position::new(5, 3)),
            children: Vec::new(),
        };
        let json = document_symbols_json(&[symbol]);
        assert_eq!(json[0]["selectionRange"], json[0]["range"]);
    }
}
