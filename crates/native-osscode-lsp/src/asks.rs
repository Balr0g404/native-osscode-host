//! The questions extensions ask the person (`showInputBox`, `showQuickPick`,
//! a message with buttons, a file dialog, the clipboard...), as an LSP client
//! is asked them: the server request `osscode/ask`. The schema is written down
//! in `docs/EDITOR-PROTOCOL.md`; this is its implementation.

use native_osscode_api::workspace::Uri;
use native_osscode_api::{Answer, Ask, DialogFilter, MessageSeverity, QuickPickItem};
use serde_json::{json, Map, Value};

use crate::convert::position_json;

/// How much of a text field is sent: an extension could try to flood a client.
const MAX_TEXT: usize = 64 * 1024;
/// Most items of a quick pick sent.
const MAX_ITEMS: usize = 5000;
/// Most text sent in all the items of one question: a long list of long labels
/// is cut where the budget ends.
const MAX_LIST_BYTES: usize = 1024 * 1024;

fn clip(text: &str) -> &str {
    if text.len() <= MAX_TEXT {
        return text;
    }
    let mut end = MAX_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn optional(map: &mut Map<String, Value>, key: &str, value: &Option<String>) {
    if let Some(value) = value {
        map.insert(key.into(), json!(clip(value)));
    }
}

fn uri_string(uri: &Uri) -> String {
    uri.to_string()
}

fn filters(filters: &[DialogFilter]) -> Value {
    Value::Array(
        filters
            .iter()
            .map(|filter| json!({ "name": filter.name, "extensions": filter.extensions }))
            .collect(),
    )
}

fn item(item: &QuickPickItem) -> Value {
    let mut map = Map::new();
    map.insert("label".into(), json!(clip(&item.label)));
    optional(&mut map, "description", &item.description);
    optional(&mut map, "detail", &item.detail);
    map.insert("picked".into(), json!(item.picked));
    map.insert("separator".into(), json!(item.separator));
    Value::Object(map)
}

/// What kind of answer a question wants: the key of the client's result.
fn answer_kind(ask: &Ask) -> &'static str {
    match ask {
        Ask::QuickPick { .. } | Ask::Message { .. } => "choices",
        Ask::OpenDialog { .. } | Ask::SaveDialog { .. } | Ask::SaveDocumentAs { .. } => "uris",
        Ask::ShowDocument { .. }
        | Ask::Select { .. }
        | Ask::OpenExternal { .. }
        | Ask::ClipboardWrite { .. }
        | Ask::SaveDocuments { .. }
        | Ask::UpdateWorkspaceFolders { .. }
        | Ask::StartDebugging { .. }
        | Ask::SetLanguage { .. } => "done",
        Ask::InputBox { .. } | Ask::ClipboardRead | Ask::ExecuteCommand { .. } => "text",
        // The hub answers it (`HubEditor::ask`).
        Ask::Commands => "commands",
    }
}

/// The params of `osscode/ask` for `ask`, asked on behalf of `extension`.
pub(crate) fn ask_params(extension: &str, ask: &Ask) -> Value {
    let mut map = Map::new();
    map.insert("extension".into(), json!(extension));
    map.insert("answer".into(), json!(answer_kind(ask)));
    let kind = match ask {
        Ask::QuickPick {
            items,
            can_pick_many,
            title,
            placeholder,
        } => {
            let mut budget = MAX_LIST_BYTES;
            let sent: Vec<Value> = items
                .iter()
                .take(MAX_ITEMS)
                .map(item)
                .take_while(|item| {
                    let size = item.to_string().len();
                    let fits = size <= budget;
                    budget = budget.saturating_sub(size);
                    fits
                })
                .collect();
            map.insert("items".into(), Value::Array(sent));
            map.insert("can_pick_many".into(), json!(can_pick_many));
            optional(&mut map, "title", title);
            optional(&mut map, "placeholder", placeholder);
            "quick_pick"
        }
        Ask::OpenDialog {
            can_select_files,
            can_select_folders,
            can_select_many,
            default_uri,
            title,
            open_label,
            filters: wanted,
        } => {
            map.insert("can_select_files".into(), json!(can_select_files));
            map.insert("can_select_folders".into(), json!(can_select_folders));
            map.insert("can_select_many".into(), json!(can_select_many));
            if let Some(uri) = default_uri {
                map.insert("default_uri".into(), json!(uri_string(uri)));
            }
            optional(&mut map, "title", title);
            optional(&mut map, "open_label", open_label);
            map.insert("filters".into(), filters(wanted));
            "open_dialog"
        }
        Ask::SaveDialog {
            default_uri,
            title,
            save_label,
            filters: wanted,
        } => {
            if let Some(uri) = default_uri {
                map.insert("default_uri".into(), json!(uri_string(uri)));
            }
            optional(&mut map, "title", title);
            optional(&mut map, "save_label", save_label);
            map.insert("filters".into(), filters(wanted));
            "save_dialog"
        }
        Ask::ShowDocument {
            uri,
            selection,
            preserve_focus,
            preview,
        } => {
            map.insert("uri".into(), json!(uri_string(uri)));
            if let Some(range) = selection {
                map.insert(
                    "selection".into(),
                    json!({
                        "start": { "line": range.start.line, "character": range.start.character },
                        "end": { "line": range.end.line, "character": range.end.character },
                    }),
                );
            }
            map.insert("preserve_focus".into(), json!(preserve_focus));
            map.insert("preview".into(), json!(preview));
            "show_document"
        }
        Ask::Select { uri, selections } => {
            map.insert("uri".into(), json!(uri_string(uri)));
            let selections = selections.iter().map(|selection| {
                json!({
                    "anchor": position_json(selection.anchor),
                    "active": position_json(selection.active),
                })
            });
            map.insert("selections".into(), selections.collect());
            "select"
        }
        Ask::OpenExternal { uri } => {
            map.insert("uri".into(), json!(uri_string(uri)));
            "open_external"
        }
        Ask::InputBox {
            title,
            prompt,
            value,
            placeholder,
            password,
            validation_message,
        } => {
            optional(&mut map, "title", title);
            optional(&mut map, "prompt", prompt);
            optional(&mut map, "value", value);
            optional(&mut map, "placeholder", placeholder);
            map.insert("password".into(), json!(password));
            optional(&mut map, "validation_message", validation_message);
            "input_box"
        }
        Ask::Message {
            severity,
            message,
            detail,
            modal,
            items,
        } => {
            map.insert(
                "severity".into(),
                json!(match severity {
                    MessageSeverity::Information => "information",
                    MessageSeverity::Warning => "warning",
                    MessageSeverity::Error => "error",
                }),
            );
            map.insert("message".into(), json!(clip(message)));
            optional(&mut map, "detail", detail);
            map.insert("modal".into(), json!(modal));
            map.insert(
                "items".into(),
                Value::Array(
                    items
                        .iter()
                        .take(MAX_ITEMS)
                        .map(|item| json!(clip(item)))
                        .collect(),
                ),
            );
            "message"
        }
        Ask::ClipboardRead => "clipboard_read",
        Ask::ClipboardWrite { text } => {
            map.insert("text".into(), json!(clip(text)));
            "clipboard_write"
        }
        Ask::SaveDocuments {
            uri,
            include_untitled,
        } => {
            if let Some(uri) = uri {
                map.insert("uri".into(), json!(uri_string(uri)));
            }
            map.insert("include_untitled".into(), json!(include_untitled));
            "save_documents"
        }
        Ask::SaveDocumentAs { uri } => {
            map.insert("uri".into(), json!(uri_string(uri)));
            "save_document_as"
        }
        Ask::UpdateWorkspaceFolders {
            start,
            delete_count,
            add,
        } => {
            map.insert("start".into(), json!(start));
            if let Some(count) = delete_count {
                map.insert("delete_count".into(), json!(count));
            }
            map.insert(
                "add".into(),
                Value::Array(
                    add.iter()
                        .map(|(uri, name)| json!({ "uri": uri_string(uri), "name": name.as_deref().map(clip) }))
                        .collect(),
                ),
            );
            "update_workspace_folders"
        }
        Ask::SetLanguage { uri, language_id } => {
            map.insert("uri".into(), json!(uri_string(uri)));
            map.insert("language_id".into(), json!(clip(language_id)));
            "set_language"
        }
        Ask::ExecuteCommand { command, arguments } => {
            map.insert("command".into(), json!(clip(command)));
            map.insert("arguments".into(), json!(arguments));
            "execute_command"
        }
        // The hub asks a client that debugs.
        Ask::StartDebugging { .. } => "start_debugging",
        Ask::Commands => "commands",
    };
    map.insert("kind".into(), json!(kind));
    Value::Object(map)
}

/// The client's `result` as an [`Answer`] to `ask`. A result of the wrong
/// shape, or none, is the dismissal that fits the question.
pub(crate) fn answer_from(ask: &Ask, result: Option<&Value>) -> Answer {
    let Some(result) = result else {
        return ask.dismissed();
    };
    let key = answer_kind(ask);
    let Some(value) = result.get(key) else {
        return ask.dismissed();
    };
    match key {
        "choices" => {
            let Some(list) = value.as_array() else {
                return ask.dismissed();
            };
            // Only the items that were sent, and not the separators, can be chosen.
            let chooseable = |index: usize| match ask {
                Ask::QuickPick { items, .. } => {
                    index < items.len().min(MAX_ITEMS) && !items[index].separator
                }
                Ask::Message { items, .. } => index < items.len(),
                _ => false,
            };
            let many = matches!(
                ask,
                Ask::QuickPick {
                    can_pick_many: true,
                    ..
                }
            );
            let mut chosen: Vec<usize> = list
                .iter()
                .filter_map(Value::as_u64)
                .map(|index| index as usize)
                .filter(|index| chooseable(*index))
                .collect();
            chosen.sort_unstable();
            chosen.dedup();
            if !many {
                chosen.truncate(1);
            }
            Answer::Choices(chosen)
        }
        "uris" => {
            let single = matches!(ask, Ask::SaveDialog { .. } | Ask::SaveDocumentAs { .. })
                || matches!(
                    ask,
                    Ask::OpenDialog {
                        can_select_many: false,
                        ..
                    }
                );
            let mut uris: Vec<Uri> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|text| Uri::parse(text).ok())
                .collect();
            if single {
                uris.truncate(1);
            }
            Answer::Uris(uris)
        }
        "done" => Answer::Done(value.as_bool() == Some(true)),
        _ => match value {
            Value::String(text) => Answer::Text(Some(text.clone())),
            _ => Answer::Text(None),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(many: bool) -> Ask {
        Ask::QuickPick {
            items: vec![QuickPickItem::default(); 3],
            can_pick_many: many,
            title: Some("t".into()),
            placeholder: None,
        }
    }

    #[test]
    fn a_quick_pick_is_described_for_the_client() {
        let params = ask_params("pub.ext", &pick(true));
        assert_eq!(params["kind"], "quick_pick");
        assert_eq!(params["answer"], "choices");
        assert_eq!(params["extension"], "pub.ext");
        assert_eq!(params["items"].as_array().unwrap().len(), 3);
        assert_eq!(params["can_pick_many"], true);
        assert_eq!(params["title"], "t");
        assert!(params.get("placeholder").is_none());
    }

    #[test]
    fn choices_outside_the_list_are_dropped_and_one_is_kept_when_one_is_asked() {
        let result = json!({ "choices": [2, 7, 0, 2] });
        assert_eq!(
            answer_from(&pick(true), Some(&result)),
            Answer::Choices(vec![0, 2])
        );
        assert_eq!(
            answer_from(&pick(false), Some(&result)),
            Answer::Choices(vec![0])
        );
    }

    #[test]
    fn what_cannot_be_read_is_a_dismissal_of_the_right_kind() {
        let input = Ask::InputBox {
            title: None,
            prompt: None,
            value: None,
            placeholder: None,
            password: false,
            validation_message: None,
        };
        for result in [
            None,
            Some(json!(null)),
            Some(json!({ "done": true })),
            Some(json!({ "text": 3 })),
        ] {
            assert_eq!(answer_from(&input, result.as_ref()), Answer::Text(None));
        }
        assert_eq!(
            answer_from(&input, Some(&json!({ "text": "hi" }))),
            Answer::Text(Some("hi".into()))
        );
        let save = Ask::SaveDocumentAs {
            uri: Uri::parse("file:///a").unwrap(),
        };
        assert_eq!(answer_from(&save, None), Answer::Uris(Vec::new()));
        let done = Ask::SetLanguage {
            uri: Uri::parse("file:///a").unwrap(),
            language_id: "x".into(),
        };
        assert_eq!(
            answer_from(&done, Some(&json!({ "done": "yes" }))),
            Answer::Done(false)
        );
        assert_eq!(
            answer_from(&done, Some(&json!({ "done": true }))),
            Answer::Done(true)
        );
    }

    #[test]
    fn a_separator_cannot_be_chosen_and_a_long_list_is_cut() {
        let mut items = vec![QuickPickItem::default(); 3];
        items[1].separator = true;
        let ask = Ask::QuickPick {
            items,
            can_pick_many: true,
            title: None,
            placeholder: None,
        };
        assert_eq!(
            answer_from(&ask, Some(&json!({ "choices": [0, 1, 2] }))),
            Answer::Choices(vec![0, 2])
        );
        let long = QuickPickItem {
            label: "x".repeat(MAX_TEXT),
            ..QuickPickItem::default()
        };
        let ask = Ask::QuickPick {
            items: vec![long; 100],
            can_pick_many: false,
            title: None,
            placeholder: None,
        };
        let sent = ask_params("e", &ask)["items"].as_array().unwrap().len();
        assert!((10..100).contains(&sent), "{sent}");
    }

    #[test]
    fn one_file_is_kept_for_a_save_dialog() {
        let ask = Ask::SaveDialog {
            default_uri: None,
            title: None,
            save_label: None,
            filters: vec![],
        };
        let result = json!({ "uris": ["file:///a", "file:///b", "not a uri"] });
        assert_eq!(
            answer_from(&ask, Some(&result)),
            Answer::Uris(vec![Uri::parse("file:///a").unwrap()])
        );
    }

    #[test]
    fn long_text_is_cut_on_a_character() {
        let long = "é".repeat(MAX_TEXT);
        let params = ask_params(
            "e",
            &Ask::Message {
                severity: MessageSeverity::Warning,
                message: long,
                detail: None,
                modal: true,
                items: vec!["Yes".into()],
            },
        );
        assert!(params["message"].as_str().unwrap().len() <= MAX_TEXT);
        assert_eq!(params["severity"], "warning");
        assert_eq!(params["items"], json!(["Yes"]));
    }
}
