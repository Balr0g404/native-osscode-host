//! What each extension may do, from the file given to `--permissions`:
//!
//! ```json
//! {
//!   "default": { "read": ["."], "write": ["."] },
//!   "redhat.vscode-yaml": { "read": "all", "run": true, "network": true },
//!   "esbenp.prettier-vscode": "all"
//! }
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use native_osscode_api::workspace::{FileOperation, Uri, WorkspaceEdit};
use native_osscode_runtime::{Access, Permissions};
use serde_json::Value;

/// The permissions of each extension. The default limits none.
#[derive(Debug, Clone, Default)]
pub struct PermissionRules {
    /// `None`: everything.
    default: Option<Permissions>,
    /// By identifier, in lower case.
    extensions: HashMap<String, Option<Permissions>>,
}

impl PermissionRules {
    /// Reads the rules in `file`. Relative paths are from the folder this
    /// program was started in, which for most editors is the project's.
    pub fn load(file: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(file).map_err(|error| error.to_string())?;
        Self::parse(&text)
    }

    /// An error for anything that is not understood: a rule with a typing
    /// mistake must not be one that is silently not applied.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let rules = value.as_object().ok_or("not a JSON object")?;
        let mut default = None;
        let mut extensions = HashMap::new();
        for (id, rule) in rules {
            let rule = permissions(rule).map_err(|error| format!("{id:?}: {error}"))?;
            if id == "default" {
                default = Some(rule);
            } else if !id.contains('.') {
                return Err(format!("{id:?} is not `default` nor `publisher.name`"));
            } else if extensions.insert(id.to_lowercase(), rule).is_some() {
                return Err(format!("{id:?} is there twice"));
            }
        }
        Ok(Self {
            default: default.ok_or("no `default`: what may the other extensions do?")?,
            extensions,
        })
    }

    /// What the extension `id` may do; `None` for everything.
    pub fn of(&self, id: &str) -> Option<&Permissions> {
        self.extensions
            .get(&id.to_lowercase())
            .unwrap_or(&self.default)
            .as_ref()
    }
}

fn permissions(rule: &Value) -> Result<Option<Permissions>, String> {
    if rule == "all" {
        return Ok(None);
    }
    let rule = rule
        .as_object()
        .ok_or("neither \"all\" nor an object of permissions")?;
    let mut permissions = Permissions::default();
    for (name, value) in rule {
        match name.as_str() {
            "read" => permissions.read = access(name, value)?,
            "write" => permissions.write = access(name, value)?,
            "network" => permissions.network = allowed(name, value)?,
            "run" => permissions.run = allowed(name, value)?,
            _ => return Err(format!("{name:?} is no permission")),
        }
    }
    Ok(Some(permissions))
}

fn allowed(name: &str, value: &Value) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("{name:?} is neither true nor false"))
}

fn access(name: &str, value: &Value) -> Result<Access, String> {
    if value == "all" {
        return Ok(Access::All);
    }
    value
        .as_array()
        .and_then(|paths| {
            paths
                .iter()
                .map(|path| {
                    path.as_str()
                        .filter(|path| !path.is_empty())
                        .map(PathBuf::from)
                })
                .collect::<Option<Vec<_>>>()
        })
        .map(Access::Paths)
        .ok_or_else(|| format!("{name:?} is neither \"all\" nor a list of paths"))
}

/// Whether an extension held to `permissions` may ask for `edit`. The editor
/// makes it, so the runtime cannot tell.
pub(crate) fn may_apply(permissions: &Permissions, edit: &WorkspaceEdit) -> bool {
    let may = |uri: &Uri| match uri.scheme() {
        // Not a file yet: the person saves it where they want.
        "untitled" => true,
        "file" if uri.authority().is_empty() => {
            let path = uri.path();
            // `/c:/folder`.
            let path = if cfg!(windows) {
                path.trim_start_matches('/')
            } else {
                path
            };
            permissions.may_write(Path::new(path))
        }
        _ => false,
    };
    edit.entries().iter().all(|(uri, _)| may(uri))
        && edit
            .file_operations()
            .iter()
            .all(|operation| match operation {
                FileOperation::Create { uri, .. } | FileOperation::Delete { uri, .. } => may(uri),
                FileOperation::Rename {
                    old_uri, new_uri, ..
                } => may(old_uri) && may(new_uri),
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_by_extension_with_a_default() {
        let rules = PermissionRules::parse(
            r#"{
                "default": { "read": ["."] },
                "Publisher.Free": "all",
                "publisher.more": { "read": "all", "write": ["a", "b"], "network": true, "run": true }
            }"#,
        )
        .unwrap();
        assert_eq!(
            rules.of("someone.else"),
            Some(&Permissions {
                read: Access::Paths(vec![PathBuf::from(".")]),
                ..Permissions::default()
            })
        );
        assert_eq!(rules.of("publisher.free"), None);
        assert_eq!(
            rules.of("Publisher.More"),
            Some(&Permissions {
                read: Access::All,
                write: Access::Paths(vec![PathBuf::from("a"), PathBuf::from("b")]),
                network: true,
                run: true,
            })
        );
        assert_eq!(PermissionRules::default().of("someone.else"), None);
    }

    #[test]
    fn a_rule_that_is_not_understood_is_an_error() {
        for (text, reason) in [
            ("[]", "object"),
            ("{}", "default"),
            (r#"{ "default": "none" }"#, "default"),
            (r#"{ "default": { "reed": [] } }"#, "reed"),
            (r#"{ "default": { "read": "." } }"#, "read"),
            (r#"{ "default": { "read": [""] } }"#, "read"),
            (r#"{ "default": { "run": "yes" } }"#, "run"),
            (r#"{ "default": {}, "prettier": {} }"#, "prettier"),
            (r#"{ "default": {}, "a.b": {}, "A.b": {} }"#, "twice"),
        ] {
            let error = PermissionRules::parse(text).unwrap_err();
            assert!(error.contains(reason), "{text}: {error}");
        }
    }
}
