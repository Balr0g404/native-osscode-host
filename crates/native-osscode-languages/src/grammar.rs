//! `contributes.grammars` (`TMGrammars.ts`, `validateGrammarExtensionPoint`
//! and `_validateGrammarDefinition` in `textMateTokenizationFeatureImpl.ts`).
//!
//! A grammar is handed to the editor as data — the TextMate grammar file,
//! parsed — for its own TextMate engine: tokenizing is not done here.

use crate::js::{describe, is_object, string_array, truthy, truthy_field};
use crate::LoadError;
use native_osscode_manifest::parse_jsonc;
use native_osscode_theme::files::{parse_xml_plist, read, resolve};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `tokenTypes` values (`StandardTokenType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenType {
    Other,
    Comment,
    String,
    Regex,
}

/// A valid grammar contribution and its grammar file.
#[derive(Debug, Clone, PartialEq)]
pub struct Grammar {
    /// The language it tokenizes; `None` for a grammar only included by
    /// others (or injected). VS Code also drops a language no extension
    /// (nor the editor) registers — which only the editor knows: see
    /// [`crate::LanguageRegistry::is_registered`].
    pub language: Option<String>,
    pub scope_name: String,
    /// The grammar file, relative to the extension folder.
    pub path: PathBuf,
    /// Scope name → language id; non-string values dropped. VS Code also
    /// drops unregistered languages.
    pub embedded_languages: BTreeMap<String, String>,
    /// Scope name → token type; unknown types dropped.
    pub token_types: BTreeMap<String, TokenType>,
    /// Scopes this grammar is injected into.
    pub inject_to: Option<Vec<String>>,
    /// `["*"]` unless declared as an array of strings.
    pub balanced_bracket_scopes: Vec<String>,
    /// `[]` unless declared as an array of strings.
    pub unbalanced_bracket_scopes: Vec<String>,
    /// The TextMate grammar (a property list converted to JSON), as
    /// vscode-textmate reads it.
    pub grammar: Value,
}

fn invalid(message: String) -> LoadError {
    LoadError::Invalid {
        path: PathBuf::from("package.json"),
        message,
    }
}

/// `validateGrammarExtensionPoint`, except for the registered-language
/// check (see [`Grammar::language`]).
fn check(contribution: &Value) -> Result<(), LoadError> {
    let field = |name: &str| contribution.get(name);
    if truthy_field(field("language")) && !matches!(field("language"), Some(Value::String(_))) {
        return Err(invalid(format!(
            "Unknown language in `contributes.grammars.language`. Provided value: {}",
            describe(field("language"))
        )));
    }
    for name in ["scopeName", "path"] {
        let valid = matches!(field(name), Some(Value::String(text)) if !text.is_empty());
        if !valid {
            return Err(invalid(format!(
                "Expected string in `contributes.grammars.{name}`. Provided value: {}",
                describe(field(name))
            )));
        }
    }
    if let Some(inject_to) = field("injectTo").filter(|value| truthy(value)) {
        if string_array(inject_to).is_none() {
            return Err(invalid(format!(
                "Invalid value in `contributes.grammars.injectTo`. Must be an array of language \
                 scope names. Provided value: {inject_to}"
            )));
        }
    }
    for (name, what) in [
        ("embeddedLanguages", "scope name to language"),
        ("tokenTypes", "scope name to token type"),
    ] {
        if truthy_field(field(name)) && !is_object(field(name)) {
            return Err(invalid(format!(
                "Invalid value in `contributes.grammars.{name}`. Must be an object map from \
                 {what}. Provided value: {}",
                describe(field(name))
            )));
        }
    }
    Ok(())
}

impl Grammar {
    /// Validates a `contributes.grammars` entry of the extension in
    /// `extension_dir` and reads its grammar file: JSON (with comments) if
    /// its path ends with `.json`, an XML property list otherwise, as
    /// vscode-textmate decides. VS Code only reads the file when a document
    /// needs it; a broken file fails the contribution here.
    pub fn load(extension_dir: &Path, contribution: &Value) -> Result<Self, LoadError> {
        check(contribution)?;
        let text = |name: &str| contribution.get(name).and_then(Value::as_str);
        let declared = text("path").unwrap_or_default();
        let path = resolve(extension_dir, Path::new(""), declared)?;
        let bytes = read(extension_dir, &path)?;
        let grammar = if declared.ends_with(".json") {
            parse_jsonc(&String::from_utf8_lossy(&bytes)).map_err(|error| LoadError::Syntax {
                path: path.clone(),
                message: error.to_string(),
            })?
        } else {
            parse_xml_plist(&bytes, &path, "TextMate grammar")?
        };
        if !grammar.is_object() {
            return Err(LoadError::Invalid {
                path,
                message: "a TextMate grammar must be an object".into(),
            });
        }
        let map = |name: &str| {
            contribution
                .get(name)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
        };
        let embedded_languages = map("embeddedLanguages")
            .filter_map(|(scope, language)| Some((scope.clone(), language.as_str()?.to_string())))
            .collect();
        let token_types = map("tokenTypes")
            .filter_map(|(scope, kind)| {
                let kind = match kind.as_str()? {
                    "string" => TokenType::String,
                    "other" => TokenType::Other,
                    "comment" => TokenType::Comment,
                    "regex" => TokenType::Regex,
                    _ => return None,
                };
                Some((scope.clone(), kind))
            })
            .collect();
        let scopes = |name: &str, default: &[&str]| {
            contribution
                .get(name)
                .and_then(string_array)
                .unwrap_or_else(|| default.iter().map(|scope| scope.to_string()).collect())
        };
        Ok(Self {
            language: text("language")
                .filter(|language| !language.is_empty())
                .map(str::to_string),
            scope_name: text("scopeName").unwrap_or_default().to_string(),
            path,
            embedded_languages,
            token_types,
            inject_to: contribution
                .get("injectTo")
                .filter(|value| truthy(value))
                .and_then(string_array),
            balanced_bracket_scopes: scopes("balancedBracketScopes", &["*"]),
            unbalanced_bracket_scopes: scopes("unbalancedBracketScopes", &[]),
            grammar,
        })
    }
}
