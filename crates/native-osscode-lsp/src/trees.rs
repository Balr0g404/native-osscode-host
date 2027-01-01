//! Tree views, as `osscode/treeView` and the messages around it
//! (docs/EDITOR-PROTOCOL.md, "Tree views"): LSP has nothing for them.

use std::collections::BTreeMap;
use std::path::Path;

use native_osscode_api::tree::{
    TreeEvent, TreeIcon, TreeItem, TreeItemState, TreeReveal, TreeView,
};
use native_osscode_api::workspace::Uri;
use native_osscode_manifest::ViewContribution;
use serde_json::{json, Map, Value};

use crate::convert::markup_json;

/// Views kept at once, all extensions together.
const MAX_VIEWS: usize = 1024;

/// The tree views there are, by extension and view id.
#[derive(Default)]
pub(crate) struct Trees(BTreeMap<(String, String), Known>);

/// A view its extension's manifest declares, one the extension made, or both.
#[derive(Default)]
struct Known {
    declared: Option<Value>,
    state: Option<TreeView>,
}

impl Trees {
    /// The views of an extension's manifest, drawn by the editor: those the
    /// extension draws itself (webviews) are left out. What to tell the
    /// clients, for each.
    pub(crate) fn declare(
        &mut self,
        extension: &str,
        directory: &Path,
        views: &[ViewContribution],
    ) -> Vec<Value> {
        for view in views.iter().filter(|view| !view.webview) {
            if let Some(known) = self.entry(extension, &view.id) {
                known.declared = Some(json!({
                    "name": view.name,
                    "when": view.when,
                    "container": {
                        "id": view.container.id,
                        "title": view.container.title,
                        "icon": view.container.icon.as_deref().map(|icon| container_icon(directory, icon)),
                    },
                }));
            }
        }
        self.of(extension)
    }

    fn entry(&mut self, extension: &str, view: &str) -> Option<&mut Known> {
        let key = (extension.to_string(), view.to_string());
        if self.0.len() >= MAX_VIEWS && !self.0.contains_key(&key) {
            return None;
        }
        Some(self.0.entry(key).or_default())
    }

    /// The extension made this view or changed it: what to tell the clients,
    /// and whether its items are to be asked for, as it had none before.
    pub(crate) fn update(
        &mut self,
        extension: &str,
        view: &str,
        state: &TreeView,
    ) -> Option<(Value, bool)> {
        let known = self.entry(extension, view)?;
        let first = known.state.replace(state.clone()).is_none();
        Some((view_json(extension, view, known), first))
    }

    /// The extension disposed of this view. One of its manifest stays, with
    /// no items.
    pub(crate) fn remove(&mut self, extension: &str, view: &str) -> Option<Value> {
        let key = (extension.to_string(), view.to_string());
        let known = self.0.get_mut(&key)?;
        known.state = None;
        if known.declared.is_some() {
            return Some(view_json(extension, view, known));
        }
        self.0.remove(&key);
        Some(gone_json(extension, view))
    }

    /// The extension stopped: what to tell the clients.
    pub(crate) fn forget(&mut self, extension: &str) -> Vec<Value> {
        let mut gone = Vec::new();
        self.0.retain(|(owner, view), _| {
            if owner == extension {
                gone.push(gone_json(owner, view));
            }
            owner != extension
        });
        gone
    }

    fn of(&self, extension: &str) -> Vec<Value> {
        let all = self.0.iter();
        all.filter(|((owner, _), _)| owner == extension)
            .map(|((owner, view), known)| view_json(owner, view, known))
            .collect()
    }

    pub(crate) fn all(&self) -> Vec<Value> {
        let all = self.0.iter();
        all.map(|((owner, view), known)| view_json(owner, view, known))
            .collect()
    }
}

/// `$(name)`, or the path of an image in the extension's folder.
fn container_icon(directory: &Path, icon: &str) -> Value {
    if let Some(id) = icon
        .strip_prefix("$(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return json!({ "theme": id });
    }
    let path = directory.join(icon.trim_start_matches("./"));
    let uri = Uri::file(&path.to_string_lossy(), cfg!(windows)).to_string();
    json!({ "light": uri, "dark": uri })
}

/// The fields that have a value.
fn object(fields: impl IntoIterator<Item = (&'static str, Option<Value>)>) -> Map<String, Value> {
    fields
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.filter(|v| !v.is_null())?)))
        .collect()
}

fn gone_json(extension: &str, view: &str) -> Value {
    json!({ "extension": extension, "view": view, "state": null })
}

fn view_json(extension: &str, view: &str, known: &Known) -> Value {
    let declared = |key: &str| {
        known
            .declared
            .as_ref()
            .map(|declared| declared[key].clone())
    };
    let state = known.state.clone().unwrap_or_default();
    json!({
        "extension": extension,
        "view": view,
        "state": object([
            (
                "title",
                state
                    .title
                    .map(Value::from)
                    .or_else(|| declared("name"))
                    .or_else(|| Some(view.into())),
            ),
            ("container", declared("container")),
            ("when", declared("when")),
            ("description", state.description.map(Value::from)),
            ("message", state.message.map(Value::from)),
            (
                "badge",
                state
                    .badge
                    .map(|badge| json!({ "value": badge.value, "tooltip": badge.tooltip })),
            ),
            ("can_select_many", Some(state.can_select_many.into())),
            ("show_collapse_all", Some(state.show_collapse_all.into())),
        ]),
    })
}

pub(crate) fn item_json(item: &TreeItem) -> Value {
    Value::Object(object([
        ("handle", Some(item.handle.as_str().into())),
        ("label", Some(item.label.as_str().into())),
        ("description", item.description.clone().map(Value::from)),
        ("tooltip", item.tooltip.as_ref().map(markup_json)),
        (
            "icon",
            item.icon.as_ref().map(|icon| match icon {
                TreeIcon::Theme { id, color } => Value::Object(object([
                    ("theme", Some(id.as_str().into())),
                    ("color", color.clone().map(Value::from)),
                ])),
                TreeIcon::Image { light, dark } => {
                    json!({ "light": light.to_string(), "dark": dark.to_string() })
                }
            }),
        ),
        (
            "resource",
            item.resource.as_ref().map(|uri| uri.to_string().into()),
        ),
        (
            "state",
            Some(
                match item.state {
                    TreeItemState::Leaf => "leaf",
                    TreeItemState::Collapsed => "collapsed",
                    TreeItemState::Expanded => "expanded",
                }
                .into(),
            ),
        ),
        ("context", item.context.clone().map(Value::from)),
        ("command", item.command.clone().map(Value::from)),
        ("checked", item.checked.map(Value::from)),
    ]))
}

pub(crate) fn items_json(items: &[TreeItem]) -> Value {
    items.iter().map(item_json).collect()
}

/// `osscode/treeChanged`'s params.
pub(crate) fn changed_json(extension: &str, view: &str, items: Option<&[TreeItem]>) -> Value {
    json!({ "extension": extension, "view": view, "items": items.map(items_json) })
}

/// `osscode/treeReveal`'s params.
pub(crate) fn reveal_json(extension: &str, view: &str, reveal: &TreeReveal) -> Value {
    json!({
        "extension": extension,
        "view": view,
        "path": items_json(&reveal.path),
        "select": reveal.select,
        "focus": reveal.focus,
        "expand": reveal.expand,
    })
}

/// What `osscode/didChangeTree` says the person did.
pub(crate) fn event_from(event: &Value) -> Option<TreeEvent> {
    let item = || Some(event["item"].as_str()?.to_string());
    Some(match event["kind"].as_str()? {
        "expanded" => TreeEvent::Expanded { item: item()? },
        "collapsed" => TreeEvent::Collapsed { item: item()? },
        "selected" => TreeEvent::Selected {
            items: handles(&event["items"])?,
        },
        "visible" => TreeEvent::Visible {
            visible: event["visible"].as_bool()?,
        },
        "checked" => TreeEvent::Checked {
            item: item()?,
            checked: event["checked"].as_bool()?,
        },
        _ => return None,
    })
}

/// A list of handles; `None` if anything in it is not one.
pub(crate) fn handles(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|handle| handle.as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_are_limited_and_known_ones_still_change() {
        let mut trees = Trees::default();
        for each in 0..MAX_VIEWS {
            let (_, first) = trees
                .update("e", &each.to_string(), &TreeView::default())
                .unwrap();
            assert!(first);
        }
        assert!(trees.update("e", "more", &TreeView::default()).is_none());
        let (_, first) = trees.update("e", "0", &TreeView::default()).unwrap();
        assert!(!first);
        assert_eq!(trees.forget("e").len(), MAX_VIEWS);
        assert!(trees.all().is_empty());
    }

    #[test]
    fn malformed_events_are_refused() {
        for event in [
            json!(null),
            json!({ "kind": "expanded" }),
            json!({ "kind": "selected", "items": ["a", 1] }),
            json!({ "kind": "checked", "item": "a" }),
            json!({ "kind": "other", "item": "a" }),
        ] {
            assert_eq!(event_from(&event), None, "{event}");
        }
        assert_eq!(
            event_from(&json!({ "kind": "collapsed", "item": "a" })),
            Some(TreeEvent::Collapsed { item: "a".into() })
        );
    }
}
