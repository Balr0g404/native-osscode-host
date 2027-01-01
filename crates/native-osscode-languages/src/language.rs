//! `contributes.languages` entries (`languageService.ts`) and the
//! `language-configuration.json` files they point to
//! (`languageConfigurationExtensionPoint.ts`).

use crate::js::{string_array, truthy};
use crate::LoadError;
use native_osscode_manifest::parse_jsonc;
use native_osscode_theme::files::{read, resolve};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Icons a language shows when no file icon theme has one for it; paths
/// relative to the extension folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageIcon {
    pub light: PathBuf,
    pub dark: PathBuf,
}

/// A valid `contributes.languages` entry, as `isValidLanguageExtensionPoint`
/// accepts it. The array fields keep the difference between absent and
/// empty, which the registry needs (`"aliases": []` means "no name").
#[derive(Debug, Clone, PartialEq)]
pub struct LanguageContribution {
    pub id: String,
    pub extensions: Option<Vec<String>>,
    pub filenames: Option<Vec<String>>,
    /// Not validated by VS Code; non-string entries are dropped here.
    pub filename_patterns: Option<Vec<String>>,
    /// A JavaScript regular expression, as written.
    pub first_line: Option<String>,
    pub aliases: Option<Vec<String>>,
    pub mimetypes: Option<Vec<String>>,
    /// The configuration file, relative to the extension folder (`None`
    /// when not declared, or declared as an empty string).
    pub configuration_path: Option<PathBuf>,
    /// Its content; an unreadable file counts as an empty configuration, as
    /// in VS Code (see `diagnostics`).
    pub configuration: Option<LanguageConfiguration>,
    pub icon: Option<LanguageIcon>,
    /// What VS Code would log (a configuration it could not read, or parts
    /// of it it ignores).
    pub diagnostics: Vec<String>,
}

/// Why a `contributes.languages` entry is ignored (VS Code's messages).
fn check(value: &Value) -> Result<(), String> {
    let field = |name: &str| value.get(name);
    let string_array_or_undefined = |name: &str| match field(name) {
        None => true,
        Some(value) => string_array(value).is_some(),
    };
    let optional = |name: &str| -> String {
        format!("property `{name}` can be omitted and must be of type `string[]`")
    };
    if !truthy(value) {
        return Err("Empty value for `contributes.languages`".into());
    }
    if !matches!(field("id"), Some(Value::String(_))) {
        return Err("property `id` is mandatory and must be of type `string`".into());
    }
    for name in ["extensions", "filenames"] {
        if !string_array_or_undefined(name) {
            return Err(optional(name));
        }
    }
    for name in ["firstLine", "configuration"] {
        if !matches!(field(name), None | Some(Value::String(_))) {
            return Err(format!(
                "property `{name}` can be omitted and must be of type `string`"
            ));
        }
    }
    for name in ["aliases", "mimetypes"] {
        if !string_array_or_undefined(name) {
            return Err(optional(name));
        }
    }
    if let Some(icon) = field("icon") {
        let valid = icon.is_object()
            && matches!(icon.get("light"), Some(Value::String(_)))
            && matches!(icon.get("dark"), Some(Value::String(_)));
        if !valid {
            return Err(
                "property `icon` can be omitted and must be of type `object` with \
                 properties `light` and `dark` of type `string`"
                    .into(),
            );
        }
    }
    Ok(())
}

impl LanguageContribution {
    /// A language declared by the editor itself (a built-in one), for
    /// [`crate::LanguageRegistry::register`].
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            extensions: None,
            filenames: None,
            filename_patterns: None,
            first_line: None,
            aliases: None,
            mimetypes: None,
            configuration_path: None,
            configuration: None,
            icon: None,
            diagnostics: Vec::new(),
        }
    }

    /// Validates a `contributes.languages` entry of the extension in
    /// `extension_dir` and reads its configuration file. `Err` is VS
    /// Code's reason for ignoring the entry.
    pub fn load(extension_dir: &Path, contribution: &Value) -> Result<Self, LoadError> {
        check(contribution).map_err(|message| LoadError::Invalid {
            path: PathBuf::from("package.json"),
            message,
        })?;
        let field = |name: &str| contribution.get(name);
        let strings = |name: &str| field(name).and_then(string_array);
        let text = |name: &str| field(name).and_then(Value::as_str).map(str::to_string);
        let mut language = Self::new(text("id").unwrap_or_default());
        language.extensions = strings("extensions");
        language.filenames = strings("filenames");
        language.filename_patterns =
            field("filenamePatterns")
                .and_then(Value::as_array)
                .map(|patterns| {
                    patterns
                        .iter()
                        .filter_map(|pattern| pattern.as_str().map(str::to_string))
                        .collect()
                });
        language.first_line = text("firstLine");
        language.aliases = strings("aliases");
        language.mimetypes = strings("mimetypes");
        if let Some(icon) = field("icon") {
            let path = |key: &str| {
                resolve(
                    extension_dir,
                    Path::new(""),
                    icon.get(key).and_then(Value::as_str).unwrap_or_default(),
                )
            };
            language.icon = Some(LanguageIcon {
                light: path("light")?,
                dark: path("dark")?,
            });
        }
        // `if (ext.configuration)`: an empty path means none.
        if let Some(path) = text("configuration").filter(|path| !path.is_empty()) {
            let configuration = resolve(extension_dir, Path::new(""), &path)
                .and_then(|relative| {
                    let bytes = read(extension_dir, &relative)?;
                    Ok((relative, bytes))
                })
                .and_then(|(relative, bytes)| {
                    let text = String::from_utf8_lossy(&bytes);
                    let value = parse_jsonc(&text).map_err(|error| LoadError::Syntax {
                        path: relative.clone(),
                        message: error.to_string(),
                    })?;
                    Ok((relative, value))
                });
            match configuration {
                Ok((relative, value)) => {
                    let parsed = LanguageConfiguration::from_value(&language.id, &value);
                    language.configuration_path = Some(relative);
                    language.configuration = Some(parsed);
                }
                // `_readConfigFile`: an error is logged, and the language
                // gets an empty configuration.
                Err(error) => {
                    language.diagnostics.push(error.to_string());
                    language.configuration = Some(LanguageConfiguration::default());
                }
            }
        }
        Ok(language)
    }
}

/// A JavaScript regular expression (`new RegExp(pattern, flags)`), kept as
/// written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsRegex {
    pub pattern: String,
    pub flags: String,
}

impl JsRegex {
    fn to_value(&self) -> Value {
        if self.flags.is_empty() {
            json!(self.pattern)
        } else {
            json!({ "pattern": self.pattern, "flags": self.flags })
        }
    }
}

/// A JSON object of the fields that have a value.
fn object<const N: usize>(fields: [(&str, Option<Value>); N]) -> Value {
    fields
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_string(), value?)))
        .collect::<Map<_, _>>()
        .into()
}

/// `comments.lineComment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineComment {
    pub comment: String,
    /// Only in the object form; as written when a boolean.
    pub no_indent: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentRule {
    pub line_comment: Option<LineComment>,
    pub block_comment: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoClosingPair {
    pub open: String,
    pub close: String,
    /// Token kinds (`string`, `comment`) the pair does not close in.
    pub not_in: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndentationRules {
    pub increase_indent_pattern: JsRegex,
    pub decrease_indent_pattern: JsRegex,
    pub indent_next_line_pattern: Option<JsRegex>,
    pub unindented_line_pattern: Option<JsRegex>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoldingRules {
    /// Truthiness of `offSide` as written (`None` when absent).
    pub off_side: Option<bool>,
    /// Kept only when both are valid.
    pub markers: Option<(JsRegex, JsRegex)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentAction {
    None,
    Indent,
    IndentOutdent,
    Outdent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnterAction {
    pub indent: IndentAction,
    pub append_text: Option<String>,
    pub remove_text: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OnEnterRule {
    pub before_text: JsRegex,
    pub after_text: Option<JsRegex>,
    pub previous_line_text: Option<JsRegex>,
    pub action: EnterAction,
}

/// What `extractValidConfig` keeps of a language configuration file. Every
/// part VS Code rejects is left out with a diagnostic (VS Code logs a
/// warning); `None` means not declared (or entirely invalid).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LanguageConfiguration {
    pub comments: Option<CommentRule>,
    pub brackets: Option<Vec<(String, String)>>,
    pub auto_closing_pairs: Option<Vec<AutoClosingPair>>,
    pub surrounding_pairs: Option<Vec<(String, String)>>,
    pub colorized_bracket_pairs: Option<Vec<(String, String)>>,
    pub auto_close_before: Option<String>,
    pub word_pattern: Option<JsRegex>,
    pub indentation_rules: Option<IndentationRules>,
    pub folding: Option<FoldingRules>,
    pub on_enter_rules: Option<Vec<OnEnterRule>>,
    pub diagnostics: Vec<String>,
}

/// `isCharacterPair`.
fn character_pair(value: &Value) -> Option<(String, String)> {
    match string_array(value)?.as_slice() {
        [open, close] => Some((open.clone(), close.clone())),
        _ => None,
    }
}

struct Extractor<'a> {
    language: &'a str,
    diagnostics: Vec<String>,
}

impl Extractor<'_> {
    fn warn(&mut self, message: String) {
        self.diagnostics.push(format!(
            "[{}]: language configuration: {message}",
            self.language
        ));
    }

    /// `_parseRegex`. JavaScript syntax is not checked here.
    fn regex(&mut self, path: &str, value: &Value) -> Option<JsRegex> {
        match value {
            Value::String(pattern) => Some(JsRegex {
                pattern: pattern.clone(),
                flags: String::new(),
            }),
            Value::Object(object) => {
                let Some(pattern) = object.get("pattern").and_then(Value::as_str) else {
                    self.warn(format!("expected `{path}.pattern` to be a string."));
                    return None;
                };
                let flags = match object.get("flags") {
                    None => String::new(),
                    Some(Value::String(flags)) => flags.clone(),
                    Some(_) => {
                        self.warn(format!("expected `{path}.flags` to be a string."));
                        return None;
                    }
                };
                Some(JsRegex {
                    pattern: pattern.to_string(),
                    flags,
                })
            }
            _ => {
                self.warn(format!("expected `{path}` to be a string or an object."));
                None
            }
        }
    }

    fn comments(&mut self, source: &Value) -> Option<CommentRule> {
        let Value::Object(source) = source else {
            self.warn("expected `comments` to be an object.".into());
            return None;
        };
        let mut result: Option<CommentRule> = None;
        match source.get("lineComment") {
            None => {}
            Some(Value::String(comment)) => {
                result.get_or_insert_with(Default::default).line_comment = Some(LineComment {
                    comment: comment.clone(),
                    no_indent: None,
                });
            }
            Some(Value::Object(object)) => match object.get("comment") {
                Some(Value::String(comment)) => {
                    result.get_or_insert_with(Default::default).line_comment = Some(LineComment {
                        comment: comment.clone(),
                        no_indent: object.get("noIndent").and_then(Value::as_bool),
                    });
                }
                _ => self.warn("expected `comments.lineComment.comment` to be a string.".into()),
            },
            Some(_) => self.warn(
                "expected `comments.lineComment` to be a string or an object with comment \
                 property."
                    .into(),
            ),
        }
        if let Some(block) = source.get("blockComment") {
            match character_pair(block) {
                Some(pair) => {
                    result.get_or_insert_with(Default::default).block_comment = Some(pair);
                }
                None => self
                    .warn("expected `comments.blockComment` to be an array of two strings.".into()),
            }
        }
        result
    }

    /// `_extractValidBrackets` (`always` false) and
    /// `_extractValidColorizedBracketPairs` (`always` true: an empty list
    /// rather than none).
    fn pairs(&mut self, name: &str, source: &Value, always: bool) -> Option<Vec<(String, String)>> {
        let Value::Array(items) = source else {
            self.warn(format!("expected `{name}` to be an array."));
            return None;
        };
        let mut result = always.then(Vec::new);
        for (i, item) in items.iter().enumerate() {
            match character_pair(item) {
                Some(pair) => result.get_or_insert_with(Vec::new).push(pair),
                None => self.warn(format!(
                    "expected `{name}[{i}]` to be an array of two strings."
                )),
            }
        }
        result
    }

    /// `_extractValidAutoClosingPairs` (`with_not_in`) and
    /// `_extractValidSurroundingPairs`.
    fn open_close_pairs(
        &mut self,
        name: &str,
        source: &Value,
        with_not_in: bool,
    ) -> Option<Vec<AutoClosingPair>> {
        let Value::Array(items) = source else {
            self.warn(format!("expected `{name}` to be an array."));
            return None;
        };
        let mut result: Option<Vec<AutoClosingPair>> = None;
        for (i, item) in items.iter().enumerate() {
            let pair = match item {
                Value::Array(_) => match character_pair(item) {
                    Some((open, close)) => AutoClosingPair {
                        open,
                        close,
                        not_in: None,
                    },
                    None => {
                        self.warn(format!(
                            "expected `{name}[{i}]` to be an array of two strings or an object."
                        ));
                        continue;
                    }
                },
                Value::Object(object) => {
                    let (Some(open), Some(close)) = (
                        object.get("open").and_then(Value::as_str),
                        object.get("close").and_then(Value::as_str),
                    ) else {
                        let which = if object.get("open").and_then(Value::as_str).is_none() {
                            "open"
                        } else {
                            "close"
                        };
                        self.warn(format!("expected `{name}[{i}].{which}` to be a string."));
                        continue;
                    };
                    let not_in = match (with_not_in, object.get("notIn")) {
                        (true, Some(not_in)) => match string_array(not_in) {
                            Some(not_in) => Some(not_in),
                            None => {
                                self.warn(format!(
                                    "expected `{name}[{i}].notIn` to be a string array."
                                ));
                                continue;
                            }
                        },
                        _ => None,
                    };
                    AutoClosingPair {
                        open: open.to_string(),
                        close: close.to_string(),
                        not_in,
                    }
                }
                _ => {
                    self.warn(format!(
                        "expected `{name}[{i}]` to be an array of two strings or an object."
                    ));
                    continue;
                }
            };
            result.get_or_insert_with(Vec::new).push(pair);
        }
        result
    }

    fn indentation_rules(&mut self, rules: &Value) -> Option<IndentationRules> {
        let get = |name: &str| rules.get(name).cloned().unwrap_or(Value::Null);
        let increase = self.regex(
            "indentationRules.increaseIndentPattern",
            &get("increaseIndentPattern"),
        )?;
        let decrease = self.regex(
            "indentationRules.decreaseIndentPattern",
            &get("decreaseIndentPattern"),
        )?;
        let mut optional = |name: &str| {
            let value = get(name);
            if truthy(&value) {
                self.regex(&format!("indentationRules.{name}"), &value)
            } else {
                None
            }
        };
        Some(IndentationRules {
            increase_indent_pattern: increase,
            decrease_indent_pattern: decrease,
            indent_next_line_pattern: optional("indentNextLinePattern"),
            unindented_line_pattern: optional("unIndentedLinePattern"),
        })
    }

    fn folding(&mut self, folding: &Value) -> FoldingRules {
        let markers = folding.get("markers").filter(|markers| truthy(markers));
        let mut marker = |name: &str| {
            let value = markers.and_then(|markers| markers.get(name))?;
            if truthy(value) {
                self.regex(&format!("folding.markers.{name}"), value)
            } else {
                None
            }
        };
        let start = marker("start");
        let end = marker("end");
        FoldingRules {
            off_side: folding.get("offSide").map(truthy),
            markers: start.zip(end),
        }
    }

    fn on_enter_rules(&mut self, source: &Value) -> Option<Vec<OnEnterRule>> {
        let Value::Array(items) = source else {
            self.warn("expected `onEnterRules` to be an array.".into());
            return None;
        };
        let mut result: Option<Vec<OnEnterRule>> = None;
        for (i, rule) in items.iter().enumerate() {
            if !rule.is_object() {
                self.warn(format!("expected `onEnterRules[{i}]` to be an object."));
                continue;
            }
            let Some(action) = rule.get("action").filter(|action| action.is_object()) else {
                self.warn(format!(
                    "expected `onEnterRules[{i}].action` to be an object."
                ));
                continue;
            };
            let indent = match action.get("indent").and_then(Value::as_str) {
                Some("none") => IndentAction::None,
                Some("indent") => IndentAction::Indent,
                Some("indentOutdent") => IndentAction::IndentOutdent,
                Some("outdent") => IndentAction::Outdent,
                _ => {
                    self.warn(format!(
                        "expected `onEnterRules[{i}].action.indent` to be 'none', 'indent', \
                         'indentOutdent' or 'outdent'."
                    ));
                    continue;
                }
            };
            let mut enter = EnterAction {
                indent,
                append_text: None,
                remove_text: None,
            };
            if let Some(append) = action.get("appendText").filter(|value| truthy(value)) {
                match append.as_str() {
                    Some(text) => enter.append_text = Some(text.to_string()),
                    None => self.warn(format!(
                        "expected `onEnterRules[{i}].action.appendText` to be undefined or a \
                         string."
                    )),
                }
            }
            if let Some(remove) = action.get("removeText").filter(|value| truthy(value)) {
                match remove.as_f64() {
                    Some(count) => enter.remove_text = Some(count),
                    None => self.warn(format!(
                        "expected `onEnterRules[{i}].action.removeText` to be undefined or a \
                         number."
                    )),
                }
            }
            let before = rule.get("beforeText").cloned().unwrap_or(Value::Null);
            let Some(before_text) = self.regex(&format!("onEnterRules[{i}].beforeText"), &before)
            else {
                continue;
            };
            let mut optional = |name: &str| {
                let value = rule.get(name).filter(|value| truthy(value))?;
                self.regex(&format!("onEnterRules[{i}].{name}"), value)
            };
            let after_text = optional("afterText");
            let previous_line_text = optional("previousLineText");
            result.get_or_insert_with(Vec::new).push(OnEnterRule {
                before_text,
                after_text,
                previous_line_text,
                action: enter,
            });
        }
        result
    }
}

impl LanguageConfiguration {
    /// `extractValidConfig` of a parsed configuration file. A value that is
    /// not an object counts as `{}`, as in VS Code.
    pub fn from_value(language: &str, value: &Value) -> Self {
        let empty = Map::new();
        let mut extractor = Extractor {
            language,
            diagnostics: Vec::new(),
        };
        let configuration = match value {
            Value::Object(object) => object,
            _ => {
                extractor.diagnostics.push(format!(
                    "[{language}]: Invalid format, JSON object expected."
                ));
                &empty
            }
        };
        let field = |name: &str| configuration.get(name);
        let comments = field("comments").and_then(|source| extractor.comments(source));
        let brackets =
            field("brackets").and_then(|source| extractor.pairs("brackets", source, false));
        let auto_closing_pairs = field("autoClosingPairs")
            .and_then(|source| extractor.open_close_pairs("autoClosingPairs", source, true));
        let surrounding_pairs = field("surroundingPairs")
            .and_then(|source| extractor.open_close_pairs("surroundingPairs", source, false))
            .map(|pairs| {
                pairs
                    .into_iter()
                    .map(|pair| (pair.open, pair.close))
                    .collect()
            });
        let colorized_bracket_pairs = field("colorizedBracketPairs")
            .and_then(|source| extractor.pairs("colorizedBracketPairs", source, true));
        let auto_close_before = field("autoCloseBefore")
            .and_then(Value::as_str)
            .map(str::to_string);
        let word_pattern = field("wordPattern")
            .filter(|value| truthy(value))
            .and_then(|value| extractor.regex("wordPattern", value));
        let indentation_rules = field("indentationRules")
            .filter(|value| truthy(value))
            .and_then(|rules| extractor.indentation_rules(rules));
        let folding = field("folding")
            .filter(|value| truthy(value))
            .map(|folding| extractor.folding(folding));
        let on_enter_rules =
            field("onEnterRules").and_then(|source| extractor.on_enter_rules(source));
        Self {
            comments,
            brackets,
            auto_closing_pairs,
            surrounding_pairs,
            colorized_bracket_pairs,
            auto_close_before,
            word_pattern,
            indentation_rules,
            folding,
            on_enter_rules,
            diagnostics: extractor.diagnostics,
        }
    }

    /// As a configuration file says it: [`from_value`](Self::from_value)
    /// reads the same back.
    pub fn to_value(&self) -> Value {
        let pairs = |pairs: &Vec<(String, String)>| json!(pairs);
        let comments = |rule: &CommentRule| {
            object([
                (
                    "lineComment",
                    rule.line_comment.as_ref().map(|line| match line.no_indent {
                        None => json!(line.comment),
                        Some(no_indent) => {
                            json!({ "comment": line.comment, "noIndent": no_indent })
                        }
                    }),
                ),
                (
                    "blockComment",
                    rule.block_comment.as_ref().map(|pair| json!(pair)),
                ),
            ])
        };
        let closing = |pair: &AutoClosingPair| {
            object([
                ("open", Some(json!(pair.open))),
                ("close", Some(json!(pair.close))),
                ("notIn", pair.not_in.as_ref().map(|kinds| json!(kinds))),
            ])
        };
        let enter = |rule: &OnEnterRule| {
            let indent = match rule.action.indent {
                IndentAction::None => "none",
                IndentAction::Indent => "indent",
                IndentAction::IndentOutdent => "indentOutdent",
                IndentAction::Outdent => "outdent",
            };
            let action = object([
                ("indent", Some(json!(indent))),
                (
                    "appendText",
                    rule.action.append_text.as_ref().map(|text| json!(text)),
                ),
                (
                    "removeText",
                    rule.action.remove_text.map(|count| json!(count)),
                ),
            ]);
            object([
                ("beforeText", Some(rule.before_text.to_value())),
                ("afterText", rule.after_text.as_ref().map(JsRegex::to_value)),
                (
                    "previousLineText",
                    rule.previous_line_text.as_ref().map(JsRegex::to_value),
                ),
                ("action", Some(action)),
            ])
        };
        let indentation = |rules: &IndentationRules| {
            object([
                (
                    "increaseIndentPattern",
                    Some(rules.increase_indent_pattern.to_value()),
                ),
                (
                    "decreaseIndentPattern",
                    Some(rules.decrease_indent_pattern.to_value()),
                ),
                (
                    "indentNextLinePattern",
                    rules
                        .indent_next_line_pattern
                        .as_ref()
                        .map(JsRegex::to_value),
                ),
                (
                    "unIndentedLinePattern",
                    rules
                        .unindented_line_pattern
                        .as_ref()
                        .map(JsRegex::to_value),
                ),
            ])
        };
        let folding = |rules: &FoldingRules| {
            object([
                ("offSide", rules.off_side.map(|off_side| json!(off_side))),
                (
                    "markers",
                    rules.markers.as_ref().map(
                        |(start, end)| json!({ "start": start.to_value(), "end": end.to_value() }),
                    ),
                ),
            ])
        };
        object([
            ("comments", self.comments.as_ref().map(comments)),
            ("brackets", self.brackets.as_ref().map(pairs)),
            (
                "autoClosingPairs",
                self.auto_closing_pairs
                    .as_ref()
                    .map(|pairs| pairs.iter().map(closing).collect()),
            ),
            (
                "surroundingPairs",
                self.surrounding_pairs.as_ref().map(pairs),
            ),
            (
                "colorizedBracketPairs",
                self.colorized_bracket_pairs.as_ref().map(pairs),
            ),
            (
                "autoCloseBefore",
                self.auto_close_before.as_ref().map(|before| json!(before)),
            ),
            (
                "wordPattern",
                self.word_pattern.as_ref().map(JsRegex::to_value),
            ),
            (
                "indentationRules",
                self.indentation_rules.as_ref().map(indentation),
            ),
            ("folding", self.folding.as_ref().map(folding)),
            (
                "onEnterRules",
                self.on_enter_rules
                    .as_ref()
                    .map(|rules| rules.iter().map(enter).collect()),
            ),
        ])
    }

    /// Several configurations of one language combined, later ones winning
    /// part by part (`combineLanguageConfigurations`; VS Code registers
    /// every file of a language with the same priority, in order).
    pub fn combine<'a>(configurations: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut result = Self::default();
        for configuration in configurations {
            macro_rules! later_wins {
                ($($field:ident),*) => {
                    $(if configuration.$field.is_some() {
                        result.$field = configuration.$field.clone();
                    })*
                };
            }
            later_wins!(
                comments,
                brackets,
                auto_closing_pairs,
                surrounding_pairs,
                colorized_bracket_pairs,
                word_pattern,
                indentation_rules,
                folding,
                on_enter_rules
            );
            // `entry.autoCloseBefore || result.autoCloseBefore`: an empty
            // string does not win.
            if configuration
                .auto_close_before
                .as_ref()
                .is_some_and(|before| !before.is_empty())
            {
                result.auto_close_before = configuration.auto_close_before.clone();
            }
            result
                .diagnostics
                .extend(configuration.diagnostics.iter().cloned());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_configuration_is_written_as_it_is_read() {
        let written = json!({
            "comments": {
                "lineComment": { "comment": "//", "noIndent": true },
                "blockComment": ["/*", "*/"],
            },
            "brackets": [["{", "}"]],
            "autoClosingPairs": [
                { "open": "{", "close": "}" },
                { "open": "'", "close": "'", "notIn": ["string"] },
            ],
            "surroundingPairs": [["<", ">"]],
            "colorizedBracketPairs": [],
            "autoCloseBefore": ";",
            "wordPattern": { "pattern": "[a-z]+", "flags": "i" },
            "indentationRules": {
                "increaseIndentPattern": "a",
                "decreaseIndentPattern": "b",
                "indentNextLinePattern": "c",
                "unIndentedLinePattern": "d",
            },
            "folding": { "offSide": true, "markers": { "start": "s", "end": "e" } },
            "onEnterRules": [{
                "beforeText": "x",
                "afterText": "y",
                "previousLineText": "z",
                "action": { "indent": "indentOutdent", "appendText": " * ", "removeText": 1.0 },
            }],
        });
        let read = LanguageConfiguration::from_value("x", &written);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        assert_eq!(read.to_value(), written);
        assert_eq!(LanguageConfiguration::default().to_value(), json!({}));
    }

    fn reason(entry: Value) -> String {
        check(&entry).unwrap_err()
    }

    #[test]
    fn invalid_entries_are_refused_with_vscode_messages() {
        assert!(reason(json!(null)).contains("Empty value"));
        assert!(reason(json!({ "id": 5 })).contains("`id` is mandatory"));
        assert!(reason(json!({ "id": "x", "extensions": [".a", 1] })).contains("`extensions`"));
        assert!(reason(json!({ "id": "x", "firstLine": 1 })).contains("`firstLine`"));
        assert!(reason(json!({ "id": "x", "icon": { "light": "a" } })).contains("`icon`"));
        assert!(
            check(&json!({ "id": "x", "filenamePatterns": 5 })).is_ok(),
            "VS Code does not validate filenamePatterns"
        );
    }

    #[test]
    fn configuration_regexes_and_invalid_parts() {
        let configuration = LanguageConfiguration::from_value(
            "x",
            &json!({
                "comments": "//",
                "wordPattern": { "pattern": "\\w+", "flags": 1 },
                "indentationRules": { "increaseIndentPattern": "{$" },
                "folding": 1,
                "colorizedBracketPairs": [],
                "autoCloseBefore": 5
            }),
        );
        assert_eq!(configuration.comments, None);
        assert_eq!(configuration.word_pattern, None, "flags must be a string");
        assert_eq!(
            configuration.indentation_rules, None,
            "decrease is required"
        );
        assert_eq!(configuration.folding, Some(FoldingRules::default()));
        assert_eq!(configuration.colorized_bracket_pairs, Some(Vec::new()));
        assert_eq!(configuration.auto_close_before, None);
        assert_eq!(
            configuration.diagnostics.len(),
            3,
            "{:?}",
            configuration.diagnostics
        );
        let not_an_object = LanguageConfiguration::from_value("x", &json!([]));
        assert_eq!(not_an_object.diagnostics.len(), 1);
    }

    #[test]
    fn later_configurations_win_part_by_part() {
        let first = LanguageConfiguration::from_value(
            "x",
            &json!({ "brackets": [["(", ")"]], "autoCloseBefore": ";" }),
        );
        let second = LanguageConfiguration::from_value(
            "x",
            &json!({ "comments": { "lineComment": "#" }, "autoCloseBefore": "" }),
        );
        let combined = LanguageConfiguration::combine([&first, &second]);
        assert_eq!(combined.brackets, first.brackets);
        assert_eq!(combined.comments, second.comments);
        assert_eq!(combined.auto_close_before.as_deref(), Some(";"));
    }
}
