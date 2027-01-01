//! What the `when` clauses of extensions read: the keys extensions set
//! (`setContext`), the settings (`config.`...) and what the editor is doing.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

/// Keys extensions may set, all together.
const MAX_KEYS: usize = 4096;

#[derive(Default)]
pub(crate) struct Contexts {
    /// key → the extension that set it, and its value.
    keys: HashMap<String, (String, Value)>,
    /// As the client gave them: nested, with dotted names, or both.
    settings: Value,
    /// extension → its settings' values when nothing sets them.
    defaults: HashMap<String, BTreeMap<String, Value>>,
    folders: usize,
    untrusted: bool,
}

impl Contexts {
    /// `setContext`; without a value, the key is not set any more.
    pub(crate) fn set(&mut self, extension: &str, key: &str, value: Option<Value>) {
        match value {
            Some(value) if self.keys.len() < MAX_KEYS || self.keys.contains_key(key) => {
                self.keys
                    .insert(key.to_string(), (extension.to_string(), value));
            }
            Some(_) => {}
            None => {
                self.keys.remove(key);
            }
        }
    }

    pub(crate) fn set_settings(&mut self, settings: &Value) {
        self.settings = settings.clone();
    }

    pub(crate) fn set_defaults(&mut self, extension: &str, defaults: BTreeMap<String, Value>) {
        self.defaults.insert(extension.to_string(), defaults);
    }

    pub(crate) fn set_folders(&mut self, count: usize) {
        self.folders = count;
    }

    pub(crate) fn set_trusted(&mut self, trusted: bool) {
        self.untrusted = !trusted;
    }

    pub(crate) fn forget(&mut self, extension: &str) {
        self.keys.retain(|_, (owner, _)| owner != extension);
        self.defaults.remove(extension);
    }

    pub(crate) fn get(&self, key: &str) -> Option<Value> {
        if let Some((_, value)) = self.keys.get(key) {
            return Some(value.clone());
        }
        if let Some(name) = key.strip_prefix("config.") {
            return setting(&self.settings, name)
                .or_else(|| self.defaults.values().find_map(|all| all.get(name)))
                .cloned();
        }
        match key {
            "workspaceFolderCount" => Some(self.folders.into()),
            "workbenchState" => Some(
                match self.folders {
                    0 => "empty",
                    1 => "folder",
                    _ => "workspace",
                }
                .into(),
            ),
            "isWorkspaceTrusted" => Some((!self.untrusted).into()),
            _ => None,
        }
    }
}

/// `a.b.c` in `{ "a.b.c": .. }`, `{ "a": { "b": { "c": .. } } }` or a mix.
fn setting<'a>(settings: &'a Value, name: &str) -> Option<&'a Value> {
    settings.get(name).or_else(|| {
        name.match_indices('.')
            .find_map(|(at, _)| setting(settings.get(&name[..at])?, &name[at + 1..]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_settings_and_defaults_are_found() {
        let mut contexts = Contexts::default();
        contexts.set_defaults("e", BTreeMap::from([("a.b.c".into(), json!(1))]));
        assert_eq!(contexts.get("config.a.b.c"), Some(json!(1)));
        for settings in [
            json!({ "a.b.c": 2 }),
            json!({ "a": { "b": { "c": 2 } } }),
            json!({ "a.b": { "c": 2 } }),
            json!({ "a": { "b.c": 2 } }),
        ] {
            contexts.set_settings(&settings);
            assert_eq!(contexts.get("config.a.b.c"), Some(json!(2)), "{settings}");
        }
        contexts.set("e", "ready", Some(json!("yes")));
        assert_eq!(contexts.get("ready"), Some(json!("yes")));
        contexts.set("e", "ready", None);
        assert_eq!(contexts.get("ready"), None);
        assert_eq!(contexts.get("workbenchState"), Some(json!("empty")));

        for each in 0..MAX_KEYS + 1 {
            contexts.set("e", &each.to_string(), Some(json!(true)));
        }
        assert_eq!(contexts.get(&MAX_KEYS.to_string()), None);
        contexts.set("e", "0", Some(json!(false)));
        assert_eq!(contexts.get("0"), Some(json!(false)));
        contexts.forget("e");
        assert_eq!(contexts.get("0"), None);
    }
}
