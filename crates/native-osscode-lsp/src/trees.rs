//! Tree views, as `osscode/treeView` and the messages around it
//! (docs/EDITOR-PROTOCOL.md, "Tree views"): LSP has nothing for them.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use native_osscode_api::tree::{
    TreeEvent, TreeIcon, TreeItem, TreeItemState, TreeReveal, TreeView,
};
use native_osscode_api::workspace::Uri;
use native_osscode_manifest::menus::{setting_defaults, Icon, MenuAction, MenuEntry, Menus};
use native_osscode_manifest::when::When;
use native_osscode_manifest::Manifest;
use serde_json::{json, Map, Value};

use crate::contexts::Contexts;
use crate::convert::markup_json;

/// Views kept at once, all extensions together.
const MAX_VIEWS: usize = 1024;

/// The tree views there are, by extension and view id, and what decides
/// whether they and the entries of their menus are shown.
#[derive(Default)]
pub(crate) struct Trees {
    views: BTreeMap<(String, String), Known>,
    /// extension → its folder and its menus.
    menus: HashMap<String, (PathBuf, Menus)>,
    contexts: Contexts,
}

/// A view its extension's manifest declares, one the extension made, or both.
#[derive(Default)]
struct Known {
    declared: Option<Declared>,
    state: Option<TreeView>,
}

struct Declared {
    /// The extension draws it: it is no tree.
    webview: bool,
    name: String,
    container: Value,
    when: Option<When>,
    /// Whether `when` held the last time the clients were told.
    visible: bool,
}

impl Trees {
    /// What an extension's manifest says of its views and their menus. What
    /// to tell the clients.
    pub(crate) fn declare(
        &mut self,
        extension: &str,
        directory: &Path,
        manifest: &Manifest,
    ) -> Vec<Value> {
        self.contexts
            .set_defaults(extension, setting_defaults(manifest));
        self.menus.insert(
            extension.to_string(),
            (directory.to_path_buf(), Menus::new(manifest)),
        );
        for view in &manifest.views() {
            // One that cannot be read is no condition, as in VS Code.
            let when = view.when.as_deref().and_then(When::parse);
            let declared = Declared {
                webview: view.webview,
                name: view.name.clone(),
                container: json!({
                    "id": view.container.id,
                    "title": view.container.title,
                    "icon": view
                        .container
                        .icon
                        .as_ref()
                        .and_then(|icon| Icon::parse(&icon.as_str().into()))
                        .map(|icon| icon_json(directory, &icon)),
                }),
                visible: self.holds(&when),
                when,
            };
            if let Some(known) = self.entry(extension, &view.id) {
                known.declared = Some(declared);
            }
        }
        self.of(extension)
    }

    fn holds(&self, when: &Option<When>) -> bool {
        when.as_ref()
            .is_none_or(|when| when.holds(&|key| self.contexts.get(key)))
    }

    /// Changes what conditions read. What to tell the clients: the views
    /// that are shown from now on, or are not any more.
    pub(crate) fn change(&mut self, change: impl FnOnce(&mut Contexts)) -> Vec<Value> {
        let Self {
            views, contexts, ..
        } = self;
        change(contexts);
        let mut changed = Vec::new();
        for ((extension, view), known) in views {
            let Some(Declared {
                when: Some(when),
                visible,
                ..
            }) = &mut known.declared
            else {
                continue;
            };
            let holds = when.holds(&|key| contexts.get(key));
            if holds != *visible {
                *visible = holds;
                changed.push(view_json(extension, view, known));
            }
        }
        changed
    }

    /// The menu of a view's title, or of one of its items, given what the
    /// item says it is (`TreeItem::context`).
    pub(crate) fn menu(&self, extension: &str, view: &str, of: TreeMenu<'_>) -> Vec<MenuEntry> {
        let Some((_, menus)) = self.menus.get(extension) else {
            return Vec::new();
        };
        if view == SOURCE_CONTROL {
            return self.source_control_menu(menus, of);
        }
        let (place, item, selected) = match of {
            TreeMenu::Title => ("view/title", None, 0),
            TreeMenu::Item { context, selected } => ("view/item/context", context, selected),
        };
        menus.entries(place, &|key| match key {
            "view" => Some(view.into()),
            "viewItem" => item.map(Value::from),
            "listMultiSelection" => Some((selected > 1).into()),
            "listDoubleSelection" => Some((selected == 2).into()),
            _ => self.contexts.get(key),
        })
    }

    /// The menus of source control, whose view is made of `scm.cjs`'s items:
    /// their context is their kind, then what conditions read (`scmMenus.ts`
    /// in src/vs/workbench/contrib/scm/browser).
    fn source_control_menu(&self, menus: &Menus, of: TreeMenu<'_>) -> Vec<MenuEntry> {
        let TreeMenu::Item {
            context: Some(context),
            selected,
        } = of
        else {
            return Vec::new();
        };
        let mut parts = context.split('\n');
        let (kind, provider) = (parts.next(), parts.next());
        let root = parts.next().filter(|root| !root.is_empty());
        let (places, keys): (&[&str], [&str; 2]) = match kind {
            Some("scmProvider") => (
                &["scm/title", "scm/sourceControl"],
                ["scmProviderContext", ""],
            ),
            Some("scmResourceGroup") => (
                &["scm/resourceGroup/context"],
                ["scmResourceGroup", "scmResourceGroupState"],
            ),
            Some("scmResourceState") => (
                &["scm/resourceState/context"],
                ["scmResourceGroup", "scmResourceState"],
            ),
            _ => return Vec::new(),
        };
        let values: Vec<&str> = parts.collect();
        let lookup = |key: &str| match key {
            "scmProvider" => provider.map(Value::from),
            "scmProviderRootUri" => root.map(Value::from),
            "scmProviderHasRootUri" => Some(root.is_some().into()),
            "listMultiSelection" => Some((selected > 1).into()),
            "listDoubleSelection" => Some((selected == 2).into()),
            _ => match keys.iter().position(|each| *each == key) {
                Some(at) => values.get(at).copied().map(Value::from),
                None => self.contexts.get(key),
            },
        };
        places
            .iter()
            .flat_map(|place| menus.entries(place, &lookup))
            .collect()
    }

    pub(crate) fn menu_json(&self, extension: &str, entries: &[MenuEntry]) -> Value {
        let directory = self.menus.get(extension).map(|(directory, _)| directory);
        let directory = directory.map(PathBuf::as_path).unwrap_or(Path::new(""));
        entries
            .iter()
            .map(|entry| {
                let (command, enabled, entries) = match &entry.action {
                    MenuAction::Command { command, enabled } => {
                        (Some(command.as_str().into()), Some((*enabled).into()), None)
                    }
                    MenuAction::Submenu(entries) => {
                        (None, None, Some(self.menu_json(extension, entries)))
                    }
                };
                Value::Object(object([
                    ("title", Some(entry.title.as_str().into())),
                    (
                        "icon",
                        entry.icon.as_ref().map(|icon| icon_json(directory, icon)),
                    ),
                    ("group", entry.group.clone().map(Value::from)),
                    ("command", command),
                    ("enabled", enabled),
                    ("entries", entries),
                ]))
            })
            .collect()
    }

    fn entry(&mut self, extension: &str, view: &str) -> Option<&mut Known> {
        let key = (extension.to_string(), view.to_string());
        if self.views.len() >= MAX_VIEWS && !self.views.contains_key(&key) {
            return None;
        }
        Some(self.views.entry(key).or_default())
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
        let known = self.views.get_mut(&key)?;
        known.state = None;
        if known.declared.is_some() {
            return Some(view_json(extension, view, known));
        }
        self.views.remove(&key);
        Some(gone_json(extension, view))
    }

    /// The extension stopped: what to tell the clients.
    pub(crate) fn forget(&mut self, extension: &str) -> Vec<Value> {
        self.menus.remove(extension);
        let mut gone = Vec::new();
        self.views.retain(|(owner, view), _| {
            if owner == extension {
                gone.push(gone_json(owner, view));
            }
            owner != extension
        });
        gone.extend(self.change(|contexts| contexts.forget(extension)));
        gone
    }

    fn of(&self, extension: &str) -> Vec<Value> {
        let all = self.views.iter();
        all.filter(|((owner, _), _)| owner == extension)
            .map(|((owner, view), known)| view_json(owner, view, known))
            .collect()
    }

    /// The extension that draws the view with this id.
    pub(crate) fn drawn_by(&self, view: &str) -> Option<String> {
        self.views
            .iter()
            .find(|((_, id), known)| {
                id == view
                    && known
                        .declared
                        .as_ref()
                        .is_some_and(|declared| declared.webview)
            })
            .map(|((extension, _), _)| extension.clone())
    }

    pub(crate) fn all(&self) -> Vec<Value> {
        let all = self.views.iter();
        all.map(|((owner, view), known)| view_json(owner, view, known))
            .collect()
    }
}

/// The view of the source controls of an extension (`scm.cjs`).
const SOURCE_CONTROL: &str = "osscode.scm";

/// Which menu of a tree view.
#[derive(Debug, Clone, Copy)]
pub enum TreeMenu<'a> {
    Title,
    Item {
        /// The item's `context`.
        context: Option<&'a str>,
        /// How many items are selected.
        selected: usize,
    },
}

fn icon_json(directory: &Path, icon: &Icon) -> Value {
    let uri = |path: &str| {
        let path = directory.join(path.trim_start_matches("./"));
        Uri::file(&path.to_string_lossy(), cfg!(windows)).to_string()
    };
    match icon {
        Icon::Theme(id) => json!({ "theme": id }),
        Icon::Files { light, dark } => json!({ "light": uri(light), "dark": uri(dark) }),
    }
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
    let declared = known.declared.as_ref();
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
                    .or_else(|| Some(declared?.name.as_str().into()))
                    .or_else(|| Some(view.into())),
            ),
            (
                "container",
                declared
                    .map(|declared| declared.container.clone())
                    .or_else(|| (view == SOURCE_CONTROL).then(|| json!({ "id": "scm" }))),
            ),
            (
                "webview",
                declared
                    .is_some_and(|declared| declared.webview)
                    .then_some(true.into()),
            ),
            (
                "visible",
                Some(declared.is_none_or(|declared| declared.visible).into()),
            ),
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
