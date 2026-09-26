//! `contributes.snippets` (`snippetsService.ts`) and snippet files
//! (`snippetsFile.ts`).

use crate::glob::Glob;
use crate::js::{is_falsy_or_whitespace, truthy};
use crate::LoadError;
use native_osscode_manifest::parse_jsonc_to;
use native_osscode_theme::files::{read, resolve, Json, Object};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// One snippet, with one prefix (a snippet with several prefixes becomes
/// several, as in VS Code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub name: String,
    /// Empty when not declared.
    pub prefix: String,
    /// TextMate snippet syntax (`$1`, `${2:default}`, ...), as written.
    pub body: String,
    pub description: Option<String>,
    /// Languages it applies to; empty for all.
    pub scopes: Vec<String>,
    /// File name patterns it is limited to, and excluded from.
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub is_file_template: bool,
    /// `<file path relative to the extension>/<name>`.
    pub identifier: String,
}

impl Snippet {
    /// `isFileIncluded`: whether the snippet may be offered in the file at
    /// `path`. A pattern containing `/` is matched against the whole path,
    /// otherwise against the file name.
    pub fn applies_to_file(&self, path: &str) -> bool {
        let path = path.replace('\\', "/");
        let filename = path.rsplit('/').next().unwrap_or_default();
        let matches = |pattern: &String| {
            let target = if pattern.contains('/') {
                path.as_str()
            } else {
                filename
            };
            Glob::new(pattern).is_some_and(|glob| glob.matches(target))
        };
        let patterns = |list: &Option<Vec<String>>| {
            list.iter()
                .flatten()
                .filter(|pattern| !pattern.is_empty())
                .cloned()
                .collect::<Vec<_>>()
        };
        if patterns(&self.exclude).iter().any(matches) {
            return false;
        }
        match &self.include {
            Some(_) => patterns(&self.include).iter().any(matches),
            None => true,
        }
    }
}

/// A snippet file an extension contributes, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetFile {
    /// Relative to the extension folder.
    pub path: PathBuf,
    /// The languages of its contributions (`defaultScopes`); `None` for a
    /// `.code-snippets` file contributed without a language, whose
    /// snippets say their own `scope`.
    pub languages: Option<Vec<String>>,
    pub snippets: Vec<Snippet>,
}

/// Why a `contributes.snippets` entry is ignored (`toValidSnippet`, except
/// for the registered-language check, which only the editor can make).
fn check(contribution: &Value) -> Result<&str, String> {
    let path = contribution.get("path");
    if is_falsy_or_whitespace(path) {
        return Err(format!(
            "Expected string in `contributes.snippets.path`. Provided value: {}",
            path.map_or("undefined".to_string(), Value::to_string)
        ));
    }
    let path = path.and_then(Value::as_str).unwrap_or_default();
    if is_falsy_or_whitespace(contribution.get("language")) && !path.ends_with(".code-snippets") {
        return Err(format!(
            "When omitting the language, the value of `contributes.snippets.path` must be a \
             `.code-snippets`-file. Provided value: {path}"
        ));
    }
    Ok(path)
}

/// The prefixes of a snippet (`Iterable.wrap(prefix || '')`), or `Err` when
/// VS Code throws on it (`prefix.toLowerCase()`), which fails the whole
/// file.
fn prefixes(prefix: Option<&Json>, name: &str) -> Result<Vec<String>, String> {
    let fail = || Err(format!("snippet `{name}`: a prefix must be a string"));
    match prefix {
        None => Ok(vec![String::new()]),
        Some(value) if !value.truthy() => Ok(vec![String::new()]),
        Some(Json::String(prefix)) => Ok(vec![prefix.clone()]),
        Some(Json::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string).ok_or(()))
            .collect::<Result<_, _>>()
            .or_else(|()| fail()),
        Some(_) => fail(),
    }
}

/// `include`/`exclude`: an array (its strings) or a single string.
fn patterns(value: Option<&Json>) -> Option<Vec<String>> {
    match value.filter(|value| value.truthy())? {
        Json::Array(items) => Some(
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect(),
        ),
        Json::String(pattern) => Some(vec![pattern.clone()]),
        _ => None,
    }
}

/// `Array.prototype.join`.
fn join(items: &[Json], separator: &str) -> String {
    items
        .iter()
        .map(|item| match item {
            Json::Null => String::new(),
            other => other.js_string(),
        })
        .collect::<Vec<_>>()
        .join(separator)
}

struct Parser<'a> {
    default_scopes: Option<&'a [String]>,
    file: &'a str,
    snippets: Vec<Snippet>,
}

impl Parser<'_> {
    /// `_parseSnippet`. `Err` when VS Code would throw (a `null` snippet, a
    /// prefix that is not a string).
    fn parse(&mut self, name: &str, snippet: &Json) -> Result<(), String> {
        if matches!(snippet, Json::Null) {
            return Err(format!("snippet `{name}` is null"));
        }
        let field = |key: &str| snippet.get(key);
        // Destructuring anything but an object finds no body.
        let body = match field("body") {
            Some(Json::Array(lines)) => join(lines, "\n"),
            Some(Json::String(body)) => body.clone(),
            _ => return Ok(()),
        };
        let prefixes = prefixes(field("prefix"), name)?;
        let description = match field("description") {
            Some(Json::Array(lines)) => Some(join(lines, "\n")),
            Some(Json::String(description)) => Some(description.clone()),
            _ => None,
        };
        let scopes = match (self.default_scopes, field("scope")) {
            (Some(scopes), _) => scopes.to_vec(),
            (None, Some(Json::String(scope))) => scope
                .split(',')
                .map(str::trim)
                .filter(|scope| !scope.is_empty())
                .map(str::to_string)
                .collect(),
            (None, _) => Vec::new(),
        };
        let include = patterns(field("include"));
        let exclude = patterns(field("exclude"));
        let is_file_template = field("isFileTemplate").is_some_and(Json::truthy);
        for prefix in prefixes {
            self.snippets.push(Snippet {
                name: name.to_string(),
                prefix,
                body: body.clone(),
                description: description.clone(),
                scopes: scopes.clone(),
                include: include.clone(),
                exclude: exclude.clone(),
                is_file_template,
                identifier: format!("{}/{name}", self.file),
            });
        }
        Ok(())
    }

    /// `load`: top-level snippets, or snippets grouped one level deeper
    /// (the old per-language layout), in the file's key order.
    fn parse_file(&mut self, data: &Object) -> Result<(), String> {
        for (name, entry) in data.iter() {
            // `isJsonSerializedSnippet`: an object with a truthy body.
            let is_snippet =
                matches!(entry, Json::Object(_)) && entry.get("body").is_some_and(Json::truthy);
            if is_snippet {
                self.parse(name, entry)?;
            } else if matches!(entry, Json::Null) {
                // `Object.entries(null)` throws.
                return Err(format!("`{name}` is null"));
            } else {
                for (name, snippet) in entry.entries() {
                    self.parse(&name, &snippet)?;
                }
            }
        }
        Ok(())
    }
}

impl SnippetFile {
    /// Parses a snippet file's text. `languages` are its contributions'
    /// languages (see [`SnippetFile::languages`]); `file` its path relative
    /// to the extension, for identifiers. A file that is not an object has
    /// no snippets; `Err` when VS Code fails to load the file.
    ///
    /// VS Code's JSON parser recovers from syntax errors and keeps what it
    /// could read; here a syntax error fails the file.
    pub fn parse(
        text: &str,
        languages: Option<&[String]>,
        file: &str,
    ) -> Result<Vec<Snippet>, String> {
        let data: Json = parse_jsonc_to(text).map_err(|error| error.to_string())?;
        let mut parser = Parser {
            default_scopes: languages,
            file,
            snippets: Vec::new(),
        };
        if let Json::Object(data) = &data {
            parser.parse_file(data)?;
        }
        Ok(parser.snippets)
    }

    /// Every `contributes.snippets` entry of the extension in
    /// `extension_dir`, grouped by file as `_initExtensionSnippets` does: a
    /// file contributed for several languages is read once, for all of
    /// them. Returns the files, and each ignored entry's index with why.
    pub fn load_all(
        extension_dir: &Path,
        contributions: &[Value],
    ) -> (Vec<SnippetFile>, Vec<(usize, LoadError)>) {
        let mut files: Vec<(PathBuf, Option<Vec<String>>, usize)> = Vec::new();
        let mut errors = Vec::new();
        for (index, contribution) in contributions.iter().enumerate() {
            let invalid = |message| LoadError::Invalid {
                path: PathBuf::from("package.json"),
                message,
            };
            let path = match check(contribution) {
                Ok(path) => path,
                Err(message) => {
                    errors.push((index, invalid(message)));
                    continue;
                }
            };
            let relative = match resolve(extension_dir, Path::new(""), path) {
                Ok(relative) => relative,
                Err(error) => {
                    errors.push((index, error));
                    continue;
                }
            };
            // `validContribution.language ? [language] : undefined`; a
            // non-string language never equals a language id.
            let language = contribution
                .get("language")
                .filter(|language| truthy(language))
                .map(|language| match language {
                    Value::String(language) => language.clone(),
                    other => other.to_string(),
                });
            match files.iter_mut().find(|(path, ..)| *path == relative) {
                Some((_, scopes, _)) => match scopes {
                    // Another contribution of the same file adds its
                    // language (even none, which matches nothing)...
                    Some(scopes) => scopes.push(language.unwrap_or_default()),
                    // ...but a file first contributed without a language
                    // then applies to every language.
                    None => *scopes = Some(Vec::new()),
                },
                None => files.push((relative, language.map(|language| vec![language]), index)),
            }
        }
        let mut loaded = Vec::new();
        for (path, languages, index) in files {
            let file = path.to_string_lossy().replace('\\', "/");
            let result = read(extension_dir, &path).and_then(|bytes| {
                SnippetFile::parse(
                    &String::from_utf8_lossy(&bytes),
                    languages.as_deref(),
                    &file,
                )
                .map_err(|message| LoadError::Syntax {
                    path: path.clone(),
                    message,
                })
            });
            match result {
                Ok(snippets) => loaded.push(SnippetFile {
                    path,
                    languages,
                    snippets,
                }),
                Err(error) => errors.push((index, error)),
            }
        }
        (loaded, errors)
    }

    /// The snippets offered in a document of `language` (`_scopeSelect`):
    /// those for every language, and those whose scopes name it — then
    /// again for each shorter dotted form of the id (`a.b` → `a`).
    pub fn select(&self, language: &str) -> Vec<&Snippet> {
        let mut selected = Vec::new();
        let mut selector = language;
        loop {
            for snippet in &self.snippets {
                if snippet.scopes.is_empty() || snippet.scopes.iter().any(|scope| scope == selector)
                {
                    selected.push(snippet);
                }
            }
            match selector.rfind('.') {
                Some(at) => selector = &selector[..at],
                None => return selected,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
        SnippetFile::parse(text, None, "s.code-snippets").map(|snippets| {
            snippets
                .into_iter()
                .map(|snippet| (snippet.name, snippet.prefix))
                .collect()
        })
    }

    fn pair(name: &str, prefix: &str) -> (String, String) {
        (name.to_string(), prefix.to_string())
    }

    #[test]
    fn prefixes_and_bodies_follow_vscode() {
        let text = r#"{
            "none": { "body": "x" },
            "falsy": { "prefix": 0, "body": "x" },
            "several": { "prefix": ["a", "b"], "body": "x" },
            "no prefix at all": { "prefix": [], "body": "x" },
            "no body": { "prefix": "p", "body": 5 }
        }"#;
        assert_eq!(
            parse(text).unwrap(),
            [
                pair("none", ""),
                pair("falsy", ""),
                pair("several", "a"),
                pair("several", "b")
            ]
        );
        let body = SnippetFile::parse(
            r#"{ "s": { "body": ["a", null, 1, true, ["b", "c"]] } }"#,
            None,
            "f",
        )
        .unwrap();
        assert_eq!(body[0].body, "a\n\n1\ntrue\nb,c");
    }

    #[test]
    fn what_makes_vscode_throw_fails_the_file() {
        assert!(parse(r#"{ "s": { "prefix": 5, "body": "x" } }"#).is_err());
        assert!(parse(r#"{ "s": { "prefix": ["a", 1], "body": "x" } }"#).is_err());
        assert!(parse(r#"{ "group": null }"#).is_err());
        assert!(parse(r#"{ "group": { "s": null } }"#).is_err());
        assert!(parse("{ not json").is_err());
    }

    #[test]
    fn groups_and_odd_values() {
        let text = r#"{
            "group": { "one": { "prefix": "1", "body": "x" }, "junk": "text" },
            "listed": [{ "prefix": "2", "body": "y" }],
            "text": "ab",
            "number": 5
        }"#;
        assert_eq!(parse(text).unwrap(), [pair("one", "1"), pair("0", "2")]);
        assert_eq!(parse("[1, 2]").unwrap(), [], "not an object: no snippets");
    }

    #[test]
    fn dotted_languages_fall_back_to_their_prefix() {
        let snippets = SnippetFile {
            path: PathBuf::from("s.code-snippets"),
            languages: None,
            snippets: SnippetFile::parse(
                r#"{ "a": { "body": "x", "scope": "jinja" }, "b": { "body": "y", "scope": "jinja.html" } }"#,
                None,
                "s.code-snippets",
            )
            .unwrap(),
        };
        let names: Vec<&str> = snippets
            .select("jinja.html")
            .iter()
            .map(|snippet| snippet.name.as_str())
            .collect();
        assert_eq!(names, ["b", "a"]);
    }
}
