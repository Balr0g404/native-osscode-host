//! The host's language types ⇄ LSP's JSON. Columns are UTF-16 units on both
//! sides (LSP's default, VS Code's only), so positions pass through as they
//! are.

use native_osscode_api::workspace::language::{
    CodeAction, CompletionList, Diagnostic, DiagnosticSeverity, DiagnosticTag, Hover, Location,
    MarkupContent,
};
use native_osscode_api::workspace::{Position, Range, TextEdit, Uri, WorkspaceEdit};
use serde_json::{json, Map, Value};

/// Most of each thing sent to the client from what a runtime answered: a
/// runtime is not trusted with the client's memory.
pub const MAX_COMPLETION_ITEMS: usize = 10_000;
pub const MAX_LOCATIONS: usize = 1_000;
pub const MAX_EDITS: usize = 10_000;
pub const MAX_DIAGNOSTICS_PER_URI: usize = 5_000;
pub const MAX_URIS_WITH_DIAGNOSTICS: usize = 5_000;
const MAX_HOVER_PARTS: usize = 100;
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

fn markup_json(content: &MarkupContent) -> Value {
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
            if let Some(text) = &item.filter_text {
                entry.insert("filterText".into(), json!(text));
            }
            if let Some(text) = &item.sort_text {
                entry.insert("sortText".into(), json!(text));
            }
            Value::Object(entry)
        })
        .collect();
    json!({ "isIncomplete": list.is_incomplete || list.items.len() > MAX_COMPLETION_ITEMS, "items": items })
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

/// The text edits of a workspace edit, per document (`changes`); `None` when
/// the edit also creates, renames or deletes files, which this server does
/// not forward: an action that would only half happen is not offered.
pub fn workspace_edit_json(edit: &WorkspaceEdit, uri_text: UriText) -> Option<Value> {
    if !edit.file_operations().is_empty() {
        return None;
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

pub fn code_action_json(action: &CodeAction, uri_text: UriText) -> Option<Value> {
    let mut entry = Map::new();
    entry.insert("title".into(), json!(action.title));
    if let Some(kind) = &action.kind {
        entry.insert("kind".into(), json!(kind));
    }
    if let Some(edit) = &action.edit {
        entry.insert("edit".into(), workspace_edit_json(edit, uri_text)?);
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
}
