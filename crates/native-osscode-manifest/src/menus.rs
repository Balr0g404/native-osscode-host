//! `contributes.menus`: what an extension adds to the editor's menus, and
//! which of it is shown where (`menusExtensionPoint.ts` and `menuService.ts`
//! in src/vs/workbench and src/vs/platform/actions/common).

use crate::when::When;
use crate::{entries, text, Manifest};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

/// Menus within menus; deeper ones are left out. They may name each other.
const MAX_SUBMENUS: usize = 4;

/// The menus of an extension, their conditions read once.
#[derive(Debug, Clone, Default)]
pub struct Menus {
    /// By place: `view/title`, `view/item/context`, the id of a submenu...
    places: HashMap<String, Vec<Item>>,
    commands: HashMap<String, Command>,
    submenus: HashMap<String, Submenu>,
}

#[derive(Debug, Clone)]
struct Item {
    target: Target,
    when: Option<When>,
    group: Option<String>,
    order: f64,
}

#[derive(Debug, Clone)]
enum Target {
    Command(String),
    Submenu(String),
}

#[derive(Debug, Clone)]
struct Command {
    title: String,
    icon: Option<Icon>,
    enablement: Option<When>,
}

#[derive(Debug, Clone)]
struct Submenu {
    title: String,
    icon: Option<Icon>,
}

/// An icon of a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icon {
    /// `$(name)`: one of VS Code's.
    Theme(String),
    /// Images, for light and dark themes: paths in the extension's folder.
    Files { light: String, dark: String },
}

impl Icon {
    pub fn parse(value: &Value) -> Option<Self> {
        let path =
            |value: &Value| Some(value.as_str().filter(|path| !path.is_empty())?.to_string());
        if let Some(icon) = path(value) {
            let name = icon.strip_prefix("$(").and_then(|n| n.strip_suffix(')'));
            return Some(match name {
                Some(name) => Self::Theme(name.to_string()),
                None => Self::Files {
                    light: icon.clone(),
                    dark: icon,
                },
            });
        }
        let (light, dark) = (path(&value["light"]), path(&value["dark"]));
        Some(Self::Files {
            light: light.clone().or_else(|| dark.clone())?,
            dark: dark.or(light)?,
        })
    }
}

/// An entry of a menu that is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuEntry {
    pub title: String,
    pub icon: Option<Icon>,
    /// Entries of different groups are separated. `navigation` is the first
    /// one, in a title bar drawn as buttons; `inline` is drawn on the item.
    pub group: Option<String>,
    pub action: MenuAction,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MenuAction {
    Command {
        command: String,
        /// Otherwise it is shown, but cannot be run.
        enabled: bool,
    },
    Submenu(Vec<MenuEntry>),
}

impl Menus {
    pub fn new(manifest: &Manifest) -> Self {
        let point = |name: &str| manifest.contributes.get(name);
        let when = |value: Option<&Value>| value.and_then(Value::as_str).and_then(When::parse);
        let commands = entries(point("commands"))
            .into_iter()
            .filter_map(|entry| {
                Some((
                    entry.get("command")?.as_str()?.to_string(),
                    Command {
                        title: text(entry.get("shortTitle"))
                            .or_else(|| text(entry.get("title")))
                            .unwrap_or_default(),
                        icon: entry.get("icon").and_then(Icon::parse),
                        enablement: when(entry.get("enablement")),
                    },
                ))
            })
            .collect();
        let submenus = entries(point("submenus"))
            .into_iter()
            .filter_map(|entry| {
                Some((
                    entry.get("id")?.as_str()?.to_string(),
                    Submenu {
                        title: text(entry.get("label"))?,
                        icon: entry.get("icon").and_then(Icon::parse),
                    },
                ))
            })
            .collect();
        let places = point("menus")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(place, items)| {
                let items = entries(Some(items)).into_iter().filter_map(|entry| {
                    let named = |key: &str| Some(entry.get(key)?.as_str()?.to_string());
                    let (group, order) = group_and_order(named("group"));
                    Some(Item {
                        target: named("command")
                            .map(Target::Command)
                            .or_else(|| named("submenu").map(Target::Submenu))?,
                        when: when(entry.get("when")),
                        group,
                        order,
                    })
                });
                (place.clone(), items.collect())
            })
            .collect();
        Self {
            places,
            commands,
            submenus,
        }
    }

    /// What the menu at `place` shows, in order, with `context` giving the
    /// value of each key of the conditions. Commands the extension does not
    /// declare are left out, as VS Code refuses them.
    pub fn entries(&self, place: &str, context: &dyn Fn(&str) -> Option<Value>) -> Vec<MenuEntry> {
        self.entries_within(place, context, 0)
    }

    fn entries_within(
        &self,
        place: &str,
        context: &dyn Fn(&str) -> Option<Value>,
        depth: usize,
    ) -> Vec<MenuEntry> {
        let holds = |when: &Option<When>| when.as_ref().is_none_or(|when| when.holds(context));
        let mut shown: Vec<(f64, MenuEntry)> = Vec::new();
        for item in self.places.get(place).into_iter().flatten() {
            if !holds(&item.when) {
                continue;
            }
            let (title, icon, action) = match &item.target {
                Target::Command(id) => {
                    let Some(command) = self.commands.get(id) else {
                        continue;
                    };
                    let action = MenuAction::Command {
                        command: id.clone(),
                        enabled: holds(&command.enablement),
                    };
                    (&command.title, &command.icon, action)
                }
                Target::Submenu(id) => {
                    let Some(submenu) = self.submenus.get(id).filter(|_| depth < MAX_SUBMENUS)
                    else {
                        continue;
                    };
                    let entries = self.entries_within(id, context, depth + 1);
                    // An empty one is not shown.
                    if entries.is_empty() {
                        continue;
                    }
                    (&submenu.title, &submenu.icon, MenuAction::Submenu(entries))
                }
            };
            let entry = MenuEntry {
                title: title.clone(),
                icon: icon.clone(),
                group: item.group.clone(),
                action,
            };
            shown.push((item.order, entry));
        }
        shown.sort_by(|(order, a), (other, b)| {
            by_group(a.group.as_deref(), b.group.as_deref())
                .then(order.total_cmp(other))
                .then_with(|| a.title.cmp(&b.title))
        });
        shown.into_iter().map(|(_, entry)| entry).collect()
    }
}

/// `group@order`.
fn group_and_order(group: Option<String>) -> (Option<String>, f64) {
    let Some(group) = group.filter(|group| !group.is_empty()) else {
        return (None, 0.0);
    };
    match group.rsplit_once('@') {
        Some((name, order)) if !name.is_empty() => {
            (Some(name.to_string()), order.trim().parse().unwrap_or(0.0))
        }
        _ => (Some(group), 0.0),
    }
}

/// `navigation` first, then by name, and what has no group last.
fn by_group(a: Option<&str>, b: Option<&str>) -> Ordering {
    let rank = |group: Option<&str>| match group {
        Some("navigation") => 0,
        Some(_) => 1,
        None => 2,
    };
    rank(a).cmp(&rank(b)).then_with(|| a.cmp(&b))
}

/// The value each setting of `contributes.configuration` has when nothing
/// sets it, by its name.
pub fn setting_defaults(manifest: &Manifest) -> BTreeMap<String, Value> {
    entries(manifest.contributes.get("configuration"))
        .into_iter()
        .filter_map(|section| section.get("properties")?.as_object())
        .flatten()
        .map(|(name, setting)| {
            // `getDefaultValue` of configurationRegistry.ts.
            let default = setting.get("default").cloned();
            let of_type = || match setting["type"].as_str() {
                Some("boolean") => Value::Bool(false),
                Some("integer" | "number") => Value::from(0),
                Some("string") => Value::from(""),
                Some("array") => Value::Array(Vec::new()),
                Some("object") => Value::Object(Default::default()),
                _ => Value::Null,
            };
            (name.clone(), default.unwrap_or_else(of_type))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest(contributes: Value) -> Manifest {
        Manifest::from_json(
            &json!({
                "name": "menus", "publisher": "a", "version": "1.0.0",
                "engines": { "vscode": "*" }, "main": "x", "activationEvents": [],
                "contributes": contributes,
            })
            .to_string(),
        )
        .unwrap()
    }

    fn titles(entries: &[MenuEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.title.as_str()).collect()
    }

    #[test]
    fn a_menu_shows_what_its_conditions_allow_in_order() {
        let menus = Menus::new(&manifest(json!({
            "commands": [
                { "command": "open", "title": "Open the file", "shortTitle": "Open", "icon": "$(go-to-file)" },
                { "command": "remove", "title": "Remove", "icon": { "dark": "d.svg" }, "enablement": "!busy" },
                { "command": "copy", "title": "Copy" },
                { "command": "add", "title": "Add" },
            ],
            "submenus": [{ "id": "more", "label": "More" }, { "id": "none", "label": "None" }],
            "menus": {
                "view/item/context": [
                    { "command": "copy" },
                    { "command": "remove", "group": "z@2", "when": "viewItem == file" },
                    { "command": "add", "group": "z@1", "when": "viewItem == folder" },
                    { "command": "open", "group": "navigation", "when": "not a condition" },
                    { "submenu": "more", "group": "a" },
                    { "submenu": "none", "group": "a" },
                    { "command": "undeclared" },
                ],
                "more": [{ "command": "copy" }, { "submenu": "more" }],
            },
        })));
        let of = |item: &'static str| {
            menus.entries("view/item/context", &move |key| match key {
                "viewItem" => Some(json!(item)),
                "busy" => Some(json!(true)),
                _ => None,
            })
        };
        let file = of("file");
        assert_eq!(titles(&file), ["Open", "More", "Remove", "Copy"]);
        assert_eq!(titles(&of("folder")), ["Open", "More", "Add", "Copy"]);
        assert_eq!(file[0].icon, Some(Icon::Theme("go-to-file".into())));
        assert_eq!(
            file[2].icon,
            Some(Icon::Files {
                light: "d.svg".into(),
                dark: "d.svg".into()
            })
        );
        assert_eq!(
            file[2].action,
            MenuAction::Command {
                command: "remove".into(),
                enabled: false
            }
        );
        // A menu that holds itself ends.
        let mut depth = 0;
        let mut within = &file[1];
        while let MenuAction::Submenu(entries) = &within.action {
            depth += 1;
            within = entries.last().unwrap();
        }
        assert_eq!(depth, MAX_SUBMENUS);
        assert!(menus.entries("view/title", &|_| None).is_empty());
    }

    #[test]
    fn settings_have_a_value_when_nothing_sets_them() {
        let defaults = setting_defaults(&manifest(json!({
            "configuration": [
                { "properties": { "a.on": { "type": "boolean", "default": true } } },
                { "properties": { "a.off": { "type": "boolean" }, "a.any": {} } },
            ],
        })));
        assert_eq!(defaults["a.on"], true);
        assert_eq!(defaults["a.off"], false);
        assert_eq!(defaults["a.any"], Value::Null);
    }
}
