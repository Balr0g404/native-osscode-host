//! Status bar items (`osscode/statusItem`, docs/EDITOR-PROTOCOL.md) and
//! progress, which LSP has (`$/progress`).

use std::collections::BTreeMap;

use native_osscode_api::decoration::DecorationColor;
use native_osscode_api::status::{Progress, StatusItem};
use serde_json::{json, Value};

use crate::convert::markup_json;

/// Items kept at once, all extensions together.
const MAX_ITEMS: usize = 1024;

/// The items there are, by extension and key.
#[derive(Default)]
pub(crate) struct StatusItems(BTreeMap<(String, String), Value>);

impl StatusItems {
    /// What to tell the clients, if anything.
    pub(crate) fn set(
        &mut self,
        extension: &str,
        key: &str,
        item: Option<&StatusItem>,
    ) -> Option<Value> {
        let id = (extension.to_string(), key.to_string());
        match item {
            Some(item) => {
                if self.0.len() >= MAX_ITEMS && !self.0.contains_key(&id) {
                    return None;
                }
                let params = params(extension, key, item_json(item));
                self.0.insert(id, params.clone());
                Some(params)
            }
            None => {
                self.0.remove(&id)?;
                Some(params(extension, key, Value::Null))
            }
        }
    }

    /// The extension stopped: what to tell the clients.
    pub(crate) fn forget(&mut self, extension: &str) -> Vec<Value> {
        let mut gone = Vec::new();
        self.0.retain(|(owner, key), _| {
            if owner == extension {
                gone.push(params(owner, key, Value::Null));
            }
            owner != extension
        });
        gone
    }

    pub(crate) fn all(&self) -> Vec<Value> {
        self.0.values().cloned().collect()
    }
}

fn params(extension: &str, key: &str, state: Value) -> Value {
    json!({ "extension": extension, "item": key, "state": state })
}

fn item_json(item: &StatusItem) -> Value {
    let mut state = json!({
        "text": item.text,
        "alignment": if item.left { "left" } else { "right" },
        "priority": item.priority.unwrap_or(0.0),
    });
    let optional = [
        ("name", item.name.clone().map(Value::from)),
        ("tooltip", item.tooltip.as_ref().map(markup_json)),
        (
            "color",
            item.color.as_ref().map(|color| match color {
                DecorationColor::Value(color) => json!(color.to_string()),
                DecorationColor::Theme(id) => json!({ "theme": id }),
            }),
        ),
        (
            "background",
            item.background.as_ref().map(|id| json!({ "theme": id })),
        ),
        ("command", item.command.clone().map(Value::from)),
    ];
    for (name, value) in optional {
        if let Some(value) = value {
            state[name] = value;
        }
    }
    state
}

/// The token of a progress. An extension's id has no `/`.
pub(crate) fn token(extension: &str, key: &str) -> String {
    format!("osscode/{extension}/{key}")
}

/// The extension and the key of a token.
pub(crate) fn read_token(token: &Value) -> Option<(&str, &str)> {
    token.as_str()?.strip_prefix("osscode/")?.split_once('/')
}

/// The `value` of `$/progress`. A progress without a title has its
/// extension's id: LSP wants one.
pub(crate) fn progress_json(extension: &str, progress: &Progress) -> Value {
    let whole = |percentage: &Option<f64>| percentage.map(|percentage| percentage as u32);
    let mut value = match progress {
        Progress::Begin {
            title,
            cancellable,
            message,
            percentage,
            ..
        } => json!({
            "kind": "begin",
            "title": title.as_deref().unwrap_or(extension),
            "cancellable": cancellable,
            "message": message,
            "percentage": whole(percentage),
        }),
        Progress::Report {
            message,
            percentage,
        } => json!({ "kind": "report", "message": message, "percentage": whole(percentage) }),
        Progress::End => json!({ "kind": "end" }),
    };
    if let Some(value) = value.as_object_mut() {
        value.retain(|_, value| !value.is_null());
    }
    value
}
