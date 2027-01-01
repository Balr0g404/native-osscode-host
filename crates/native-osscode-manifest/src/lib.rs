//! VS Code extension manifests (`package.json`), read without running any
//! extension code (docs/PLAN.md §23, M6): parsing and validation (mirroring VS
//! Code's own `extensionValidator.ts`), localization (`package.nls*.json`),
//! the activation events VS Code would derive, and the declarative /
//! executable / hybrid classification of docs/PLAN.md §5.

pub mod activation;
pub mod engine;
pub mod menus;
pub mod when;

pub use activation::ActivationEvent;
pub use engine::{
    check_extension_engine, EngineMismatch, EngineRequirement, ProductDate, ProductVersion,
};

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Largest `package.json` read (real manifests are well under 2 MiB);
/// bounds memory before anything is parsed.
pub const MAX_MANIFEST_BYTES: u64 = 16 << 20;

/// Largest `package.nls*.json` message bundle read. A larger one is
/// ignored, like an unreadable one.
pub const MAX_MESSAGE_BUNDLE_BYTES: u64 = 16 << 20;

/// Publisher VS Code assigns to a manifest without one (built-in
/// extensions).
pub const UNDEFINED_PUBLISHER: &str = "undefined_publisher";

/// Contribution points whose content can be loaded natively, without any
/// JS runtime (docs/PLAN.md §5, §18: themes, icon themes, grammars, snippets,
/// language declarations).
pub const DECLARATIVE_CONTRIBUTION_POINTS: &[&str] = &[
    "themes",
    "iconThemes",
    "productIconThemes",
    "grammars",
    "snippets",
    "languages",
];

/// `publisher.name`. Compared and hashed case-insensitively, like VS
/// Code's `ExtensionIdentifier`; displayed as written.
#[derive(Debug, Clone)]
pub struct ExtensionId(String);

impl ExtensionId {
    pub fn new(publisher: Option<&str>, name: &str) -> Self {
        Self(format!(
            "{}.{name}",
            publisher.unwrap_or(UNDEFINED_PUBLISHER)
        ))
    }

    /// Parses a reference such as an `extensionDependencies` entry. Follows
    /// VS Code's `EXTENSION_IDENTIFIER_PATTERN`: two parts, each starting
    /// with a letter or digit, then letters, digits or `-`.
    pub fn parse(id: &str) -> Option<Self> {
        let valid_part = |part: &str| {
            let mut chars = part.chars();
            chars
                .next()
                .is_some_and(|first| first.is_ascii_alphanumeric())
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '-')
        };
        let (publisher, name) = id.split_once('.')?;
        (valid_part(publisher) && valid_part(name)).then(|| Self(id.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Lower-cased form VS Code keys extensions by (JS `toLowerCase`).
    pub fn key(&self) -> String {
        self.0.to_lowercase()
    }
}

impl PartialEq for ExtensionId {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for ExtensionId {}

impl Hash for ExtensionId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// `extensionKind`: where an extension prefers to run in a remote setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtensionKind {
    Ui,
    Workspace,
    Web,
}

/// docs/PLAN.md §5 classification, decided from the manifest alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtensionType {
    /// No code (`main`/`browser`): loaded natively, no JS runtime at all.
    Declarative,
    /// Code, and no contribution a native loader could take over.
    Executable,
    /// Code plus contributions from [`DECLARATIVE_CONTRIBUTION_POINTS`],
    /// which should stay native (docs/PLAN.md §5).
    Hybrid,
}

/// `contributes.commands` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandContribution {
    pub command: String,
    pub title: String,
    pub category: Option<String>,
}

/// `contributes.languages` entry, as far as activation is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageContribution {
    pub id: String,
    /// Path of the language configuration file, if any.
    pub configuration: Option<String>,
}

/// Something VS Code would accept but flag (its `Severity.Warning`
/// validations), or that this crate had to skip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestWarning {
    /// `extensionKind` without `main`.
    ExtensionKindWithoutMain,
    /// `main` or `browser` resolves outside the extension's folder, which
    /// makes the extension non-portable.
    EntryOutsideExtension { field: &'static str, path: String },
    /// An `extensionKind` value other than `ui`, `workspace` or `web`.
    UnknownExtensionKind(String),
    /// An `extensionDependencies`/`extensionPack` entry that is not a
    /// `publisher.name` identifier. Kept anyway, as VS Code does: it can
    /// never be resolved, so a dependency like that blocks activation.
    InvalidExtensionId(String),
}

#[derive(Debug)]
pub enum ManifestError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Json {
        path: Option<PathBuf>,
        source: serde_json::Error,
    },
    /// Larger than `limit` bytes; not read past the limit.
    TooLarge {
        path: PathBuf,
        limit: u64,
    },
    /// Rejected the way VS Code rejects it.
    Invalid {
        field: &'static str,
        reason: &'static str,
    },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            ManifestError::Json {
                path: Some(path),
                source,
            } => write!(f, "{} is not valid JSON: {source}", path.display()),
            ManifestError::Json { path: None, source } => {
                write!(f, "manifest is not valid JSON: {source}")
            }
            ManifestError::TooLarge { path, limit } => {
                write!(f, "{} is larger than {limit} bytes", path.display())
            }
            ManifestError::Invalid { field, reason } => write!(f, "`{field}` {reason}"),
        }
    }
}

impl std::error::Error for ManifestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ManifestError::Io { source, .. } => Some(source),
            ManifestError::Json { source, .. } => Some(source),
            ManifestError::TooLarge { .. } | ManifestError::Invalid { .. } => None,
        }
    }
}

fn invalid(field: &'static str, reason: &'static str) -> ManifestError {
    ManifestError::Invalid { field, reason }
}

/// JavaScript truthiness, for VS Code's `if (!manifest.engines)`.
fn is_falsy(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(_) | Value::Object(_) => false,
    }
}

/// `None` when absent; an error when present but not a string (JSON
/// `null` included, as for VS Code's `typeof ... !== 'undefined'`).
fn optional_string(
    object: &Map<String, Value>,
    field: &'static str,
    reason: &'static str,
) -> Result<Option<String>, ManifestError> {
    match object.get(field) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(invalid(field, reason)),
    }
}

fn string_array(
    object: &Map<String, Value>,
    field: &'static str,
) -> Result<Vec<String>, ManifestError> {
    match object.get(field) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(|| invalid(field, "can be omitted or must be of type `string[]`")),
        Some(_) => Err(invalid(
            field,
            "can be omitted or must be of type `string[]`",
        )),
    }
}

/// `node-semver`'s `valid()` (strict mode) as vendored by VS Code, checked
/// by running it: `[v]MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD]`, no leading
/// zeros, no surrounding whitespace, parts up to 2^53 - 1, at most 256
/// characters.
fn is_semver(version: &str) -> bool {
    const MAX_LENGTH: usize = 256;
    const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
    if version.len() > MAX_LENGTH {
        return false;
    }
    let version = version.strip_prefix('v').unwrap_or(version);
    let (version, build) = match version.split_once('+') {
        Some((version, build)) => (version, Some(build)),
        None => (version, None),
    };
    let (core, prerelease) = match version.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (version, None),
    };
    let numeric = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'))
    };
    let identifier = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    let core_parts: Vec<&str> = core.split('.').collect();
    core_parts.len() == 3
        && core_parts
            .iter()
            .all(|part| numeric(part) && part.parse::<u64>().is_ok_and(|n| n <= MAX_SAFE_INTEGER))
        && prerelease.is_none_or(|prerelease| {
            prerelease.split('.').all(|part| {
                identifier(part)
                    && (!part.bytes().all(|byte| byte.is_ascii_digit()) || numeric(part))
            })
        })
        && build.is_none_or(|build| build.split('.').all(identifier))
}

/// Whether `path`, joined onto the extension folder the way VS Code and
/// Node's `path.join` do, ends up outside it. Backslashes count as
/// separators on every OS (VS Code only does so on Windows): such a path is
/// not portable either way.
fn escapes_extension(path: &str) -> bool {
    let mut depth = 0i64;
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            _ => depth += 1,
        }
    }
    false
}

/// A `title`/`category`: a string, or a `{ value, original }` localized
/// string.
fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Object(localized) => localized.get("value")?.as_str().map(str::to_string),
        _ => None,
    }
}

/// VS Code treats a single contribution object like a one-element list.
fn entries(value: Option<&Value>) -> Vec<&Map<String, Value>> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_object).collect(),
        Some(Value::Object(item)) => vec![item],
        _ => Vec::new(),
    }
}

/// `package.nls*.json`: key → message (a string, or `{ message, comment }`).
type Messages = Map<String, Value>;

/// VS Code's `replaceNLStrings` lookup: the fallback is only consulted for a
/// key missing from `messages`; a present but unusable entry (e.g. `5`)
/// yields nothing.
fn message<'a>(
    messages: &'a Messages,
    fallback: Option<&'a Messages>,
    key: &str,
) -> Option<&'a str> {
    let entry = match messages.get(key) {
        Some(entry) => entry,
        None => fallback?.get(key)?,
    };
    match entry {
        Value::String(message) => Some(message),
        Value::Object(entry) => entry.get("message")?.as_str(),
        _ => None,
    }
}

/// VS Code's `replaceNLStrings`: every string value of the form `%key%`,
/// anywhere in the manifest, becomes its message; a missing or empty
/// message leaves it as written.
fn localize(value: &mut Value, messages: &Messages, fallback: Option<&Messages>) {
    match value {
        Value::String(text) => {
            let key = (text.len() > 1)
                .then(|| text.strip_prefix('%')?.strip_suffix('%'))
                .flatten();
            if let Some(key) = key {
                let translated = message(messages, fallback, key);
                if let Some(translated) = translated.filter(|message| !message.is_empty()) {
                    *text = translated.to_string();
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                localize(item, messages, fallback);
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                localize(field, messages, fallback);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Reads `path` as UTF-8 text, refusing a file over `limit` bytes without
/// reading it all.
fn read(path: &Path, limit: u64) -> Result<String, ManifestError> {
    let io_error = |source| ManifestError::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(io_error)?;
    if bytes.len() as u64 > limit {
        return Err(ManifestError::TooLarge {
            path: path.to_path_buf(),
            limit,
        });
    }
    String::from_utf8(bytes)
        .map_err(|error| io_error(io::Error::new(io::ErrorKind::InvalidData, error)))
}

/// Blanks out `//` and `/* */` comments and byte order marks and drops
/// trailing commas — what VS
/// Code's JSON parser accepts, with its default options, in message
/// bundles (`package.json` itself is read with strict `JSON.parse`).
fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut without_comments = String::with_capacity(text.len());
    let (mut i, mut in_string) = (0, false);
    while i < chars.len() {
        let (c, next) = (chars[i], chars.get(i + 1).copied());
        if in_string {
            without_comments.push(c);
            if c == '\\' {
                if let Some(escaped) = next {
                    without_comments.push(escaped);
                    i += 1;
                }
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && next == Some('*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            without_comments.push(' ');
            continue;
        } else if c == '\u{feff}' {
            // VS Code's scanner counts a byte order mark as whitespace.
            without_comments.push(' ');
        } else {
            in_string = c == '"';
            without_comments.push(c);
        }
        i += 1;
    }

    let chars: Vec<char> = without_comments.chars().collect();
    let mut json = String::with_capacity(chars.len());
    let (mut i, mut in_string) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            json.push(c);
            if c == '\\' {
                if let Some(&escaped) = chars.get(i + 1) {
                    json.push(escaped);
                    i += 1;
                }
            } else if c == '"' {
                in_string = false;
            }
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                json.push(c);
            }
        } else {
            in_string = c == '"';
            json.push(c);
        }
        i += 1;
    }
    json
}

/// Parses JSON with comments and trailing commas, as VS Code's own JSON
/// parser does with its default options — the format of message bundles,
/// theme files, language configurations and snippet files.
pub fn parse_jsonc(text: &str) -> Result<Value, serde_json::Error> {
    parse_jsonc_to(text)
}

/// [`parse_jsonc`] into any type, e.g. one that keeps the order of object
/// keys, which [`Value`] does not.
pub fn parse_jsonc_to<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
    serde_json::from_str(&strip_jsonc(text))
}

/// A message bundle's JSON, or `None` if it cannot be read or parsed.
fn read_bundle(path: &Path) -> Option<Value> {
    parse_jsonc(&read(path, MAX_MESSAGE_BUNDLE_BYTES).ok()?).ok()
}

/// A usable bundle's messages; anything else (unreadable, not an object)
/// contributes none, as in VS Code.
fn messages_of(bundle: Option<Value>) -> Messages {
    match bundle {
        Some(Value::Object(messages)) => messages,
        _ => Messages::new(),
    }
}

/// The messages to localize with and their fallback, following VS Code's
/// `getLocalizedMessages`, `findMessageBundles` and `translateManifest`:
/// - no `package.nls.json` at all: no localization, even if a
///   `package.nls.<locale>.json` exists;
/// - the first existing `package.nls.<locale>.json` (trying `fr-ca`, then
///   `fr`) is used even if broken, which leaves only the defaults;
/// - a broken `package.nls.json` next to a locale bundle leaves the
///   manifest untranslated.
///
/// Language-pack translations (VS Code's `nlsConfiguration.translations`)
/// are not supported.
fn message_bundles(dir: &Path, locale: Option<&str>) -> Option<(Messages, Option<Messages>)> {
    let default_path = dir.join("package.nls.json");
    if !default_path.exists() {
        return None;
    }
    let localized_path = locale.and_then(|locale| {
        let mut candidate = locale;
        loop {
            let path = dir.join(format!("package.nls.{candidate}.json"));
            if path.exists() {
                return Some(path);
            }
            candidate = &candidate[..candidate.rfind('-')?];
        }
    });
    match localized_path {
        Some(path) => {
            let defaults = messages_of(Some(read_bundle(&default_path)?));
            Some((messages_of(read_bundle(&path)), Some(defaults)))
        }
        None => Some((messages_of(read_bundle(&default_path)), None)),
    }
}

/// A view of `contributes.views`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewContribution {
    pub id: String,
    pub name: String,
    pub container: ViewContainer,
    /// The extension draws it in HTML; else it is a tree view.
    pub webview: bool,
    /// The condition it is shown under.
    pub when: Option<String>,
}

/// Where a view goes: a container of the extension's own, with its title and
/// icon (a path in the extension, or `$(id)`), or one of VS Code's
/// (`explorer`, `scm`, `debug`, `test`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewContainer {
    pub id: String,
    pub title: Option<String>,
    pub icon: Option<String>,
}

/// A validated extension manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub publisher: Option<String>,
    pub name: String,
    /// As written; validated as semver.
    pub version: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    /// `engines.vscode`.
    pub engine: EngineRequirement,
    /// Entry point for desktop runtimes (Node, Deno), relative to the
    /// extension folder.
    pub main: Option<String>,
    /// Entry point for web workers.
    pub browser: Option<String>,
    /// `activationEvents` as declared; see
    /// [`Manifest::effective_activation_events`].
    pub activation_events: Vec<ActivationEvent>,
    pub extension_dependencies: Vec<ExtensionId>,
    pub extension_pack: Vec<ExtensionId>,
    /// Empty when not declared.
    pub extension_kind: Vec<ExtensionKind>,
    pub commands: Vec<CommandContribution>,
    pub languages: Vec<LanguageContribution>,
    /// Every `contributes.*` point verbatim (after localization), including
    /// the ones parsed above, for later loaders (themes, grammars, ... —
    /// M9). A localized command title keeps only its translation, not VS
    /// Code's `{ value, original }` pair.
    pub contributes: BTreeMap<String, Value>,
    /// `capabilities` verbatim (untrusted/virtual workspace support).
    pub capabilities: Option<Value>,
    /// `enabledApiProposals`: proposed APIs, which only VS Code Insiders
    /// provides. Non-string entries are ignored, as VS Code does not
    /// validate this field.
    pub enabled_api_proposals: Vec<String>,
    declares_extension_kind: bool,
    unknown_extension_kinds: Vec<String>,
    invalid_extension_ids: Vec<String>,
}

impl Manifest {
    /// Reads `dir/package.json`, localized with `package.nls.json`.
    pub fn load(dir: &Path) -> Result<Self, ManifestError> {
        Self::load_impl(dir, None)
    }

    /// Like [`Manifest::load`], preferring `package.nls.<locale>.json`
    /// (then shorter forms: `fr-ca` → `fr`) and falling back to
    /// `package.nls.json` key by key, with VS Code's exact rules for
    /// missing or broken bundles.
    pub fn load_localized(dir: &Path, locale: &str) -> Result<Self, ManifestError> {
        Self::load_impl(dir, Some(locale))
    }

    fn load_impl(dir: &Path, locale: Option<&str>) -> Result<Self, ManifestError> {
        let path = dir.join("package.json");
        let mut value: Value =
            serde_json::from_str(&read(&path, MAX_MANIFEST_BYTES)?).map_err(|source| {
                ManifestError::Json {
                    path: Some(path.clone()),
                    source,
                }
            })?;
        if let Some((messages, fallback)) = message_bundles(dir, locale) {
            localize(&mut value, &messages, fallback.as_ref());
        }
        Self::from_value(value)
    }

    /// Parses a manifest's JSON text, without localization.
    pub fn from_json(json: &str) -> Result<Self, ManifestError> {
        let value = serde_json::from_str(json)
            .map_err(|source| ManifestError::Json { path: None, source })?;
        Self::from_value(value)
    }

    /// Validates a parsed manifest, in the order and with the rules of VS
    /// Code's `validateExtensionManifest`.
    pub fn from_value(value: Value) -> Result<Self, ManifestError> {
        let Value::Object(object) = value else {
            return Err(invalid("(root)", "must be a JSON object"));
        };
        // VS Code's scanner turns any falsy publisher into
        // `undefined_publisher` before validating.
        let publisher = match object.get("publisher") {
            None => None,
            Some(publisher) if is_falsy(publisher) => None,
            Some(Value::String(publisher)) => Some(publisher.clone()),
            Some(_) => return Err(invalid("publisher", "must be of type `string`")),
        };
        let name = match object.get("name") {
            Some(Value::String(name)) => name.clone(),
            _ => return Err(invalid("name", "is mandatory and must be of type `string`")),
        };
        let version = match object.get("version") {
            Some(Value::String(version)) => version.clone(),
            _ => {
                return Err(invalid(
                    "version",
                    "is mandatory and must be of type `string`",
                ))
            }
        };
        let engines = match object.get("engines") {
            Some(engines) if !is_falsy(engines) => engines,
            _ => {
                return Err(invalid(
                    "engines",
                    "is mandatory and must be of type `object`",
                ))
            }
        };
        let engine = match engines.get("vscode") {
            Some(Value::String(requirement)) => EngineRequirement::parse(requirement),
            _ => {
                return Err(invalid(
                    "engines.vscode",
                    "is mandatory and must be of type `string`",
                ))
            }
        };
        let dependencies = string_array(&object, "extensionDependencies")?;
        string_array(&object, "extensionAffinity")?;
        let has_code_field = object.contains_key("main") || object.contains_key("browser");
        let activation_events = string_array(&object, "activationEvents")?;
        if object.contains_key("activationEvents") && !has_code_field {
            return Err(invalid(
                "activationEvents",
                "should be omitted if the extension has no `main` or `browser`",
            ));
        }
        let main = optional_string(
            &object,
            "main",
            "can be omitted or must be of type `string`",
        )?;
        let browser = optional_string(
            &object,
            "browser",
            "can be omitted or must be of type `string`",
        )?;
        if !is_semver(&version) {
            return Err(invalid("version", "is not semver compatible"));
        }
        // Never validated by VS Code: keep what is usable.
        let pack: Vec<String> = match object.get("extensionPack") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };

        let mut invalid_extension_ids = Vec::new();
        let mut ids = |raw: Vec<String>| -> Vec<ExtensionId> {
            raw.into_iter()
                .map(|id| {
                    if ExtensionId::parse(&id).is_none() {
                        invalid_extension_ids.push(id.clone());
                    }
                    ExtensionId(id)
                })
                .collect()
        };
        let extension_dependencies = ids(dependencies);
        let extension_pack = ids(pack);

        let mut unknown_extension_kinds = Vec::new();
        let kinds: Vec<&Value> = match object.get("extensionKind") {
            None => Vec::new(),
            Some(Value::Array(items)) => items.iter().collect(),
            Some(single) => vec![single],
        };
        let extension_kind = kinds
            .into_iter()
            .filter_map(|kind| match kind.as_str() {
                Some("ui") => Some(ExtensionKind::Ui),
                Some("workspace") => Some(ExtensionKind::Workspace),
                Some("web") => Some(ExtensionKind::Web),
                Some(other) => {
                    unknown_extension_kinds.push(other.to_string());
                    None
                }
                None => {
                    unknown_extension_kinds.push(kind.to_string());
                    None
                }
            })
            .collect();

        let contributes: BTreeMap<String, Value> = match object.get("contributes") {
            Some(Value::Object(points)) => points.clone().into_iter().collect(),
            _ => BTreeMap::new(),
        };
        // JS truthiness, like VS Code's activation event generators.
        let non_empty = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let commands = entries(contributes.get("commands"))
            .into_iter()
            .filter_map(|entry| {
                Some(CommandContribution {
                    command: non_empty(entry.get("command"))?,
                    title: text(entry.get("title")).unwrap_or_default(),
                    category: text(entry.get("category")),
                })
            })
            .collect();
        let languages = entries(contributes.get("languages"))
            .into_iter()
            .filter_map(|entry| {
                Some(LanguageContribution {
                    id: non_empty(entry.get("id"))?,
                    configuration: non_empty(entry.get("configuration")),
                })
            })
            .collect();
        let optional_text = |field: &str| {
            object
                .get(field)
                .and_then(Value::as_str)
                .map(str::to_string)
        };

        let declares_extension_kind = object.contains_key("extensionKind");
        Ok(Self {
            declares_extension_kind,
            display_name: optional_text("displayName"),
            description: optional_text("description"),
            publisher,
            name,
            version,
            engine,
            main,
            browser,
            activation_events: activation_events
                .iter()
                .map(|event| ActivationEvent::parse(event))
                .collect(),
            extension_dependencies,
            extension_pack,
            extension_kind,
            commands,
            languages,
            capabilities: object.get("capabilities").cloned(),
            enabled_api_proposals: match object.get("enabledApiProposals") {
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            },
            contributes,
            unknown_extension_kinds,
            invalid_extension_ids,
        })
    }

    pub fn id(&self) -> ExtensionId {
        ExtensionId::new(self.publisher.as_deref(), &self.name)
    }

    /// Whether there is any code to run (`main` or `browser`).
    pub fn has_code(&self) -> bool {
        self.main.is_some() || self.browser.is_some()
    }

    /// A point only counts if it contributes something: `"themes": []` is
    /// not a theme.
    pub fn extension_type(&self) -> ExtensionType {
        let declarative = DECLARATIVE_CONTRIBUTION_POINTS.iter().any(|point| {
            match self.contributes.get(*point) {
                None => false,
                Some(Value::Array(items)) => !items.is_empty(),
                Some(Value::Object(fields)) => !fields.is_empty(),
                Some(other) => !is_falsy(other),
            }
        });
        match (self.has_code(), declarative) {
            (false, _) => ExtensionType::Declarative,
            (true, false) => ExtensionType::Executable,
            (true, true) => ExtensionType::Hybrid,
        }
    }

    /// The activation events VS Code would use: the declared ones (with
    /// `onUri` scoped to this extension), then those implied by
    /// contributions — `onCommand:` for each contributed command,
    /// `onLanguage:` for each contributed language that has a
    /// configuration and `onView:` for each view, exactly as VS Code's
    /// generators for those points do. Other points VS Code derives events
    /// from (custom editors, ...) are not covered yet. None at all without
    /// code.
    pub fn effective_activation_events(&self) -> Vec<ActivationEvent> {
        if !self.has_code() {
            return Vec::new();
        }
        let key = self.id().key();
        let declared = self.activation_events.iter().map(|event| match event {
            ActivationEvent::OnUri(None) => ActivationEvent::OnUri(Some(key.clone())),
            event => event.clone(),
        });
        let commands = self
            .commands
            .iter()
            .map(|command| ActivationEvent::OnCommand(command.command.clone()));
        let languages = self
            .languages
            .iter()
            .filter(|language| language.configuration.is_some())
            .map(|language| ActivationEvent::OnLanguage(language.id.clone()));
        let views = self
            .views()
            .into_iter()
            .map(|view| ActivationEvent::OnView(view.id));
        declared
            .chain(commands)
            .chain(languages)
            .chain(views)
            .collect()
    }

    /// `contributes.views`, in the order they are declared. Entries without
    /// an id or a name are skipped, as VS Code refuses them.
    pub fn views(&self) -> Vec<ViewContribution> {
        let containers: Vec<&Value> = self
            .contributes
            .get("viewsContainers")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|places| places.values())
            .filter_map(Value::as_array)
            .flatten()
            .collect();
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let mut views = Vec::new();
        let declared = self.contributes.get("views").and_then(Value::as_object);
        for (id, entries) in declared.into_iter().flatten() {
            let own = containers
                .iter()
                .find(|container| text(container, "id").as_ref() == Some(id));
            let container = ViewContainer {
                id: id.clone(),
                title: own.and_then(|own| text(own, "title")),
                icon: own.and_then(|own| text(own, "icon")),
            };
            for entry in entries.as_array().into_iter().flatten() {
                if let (Some(id), Some(name)) = (text(entry, "id"), text(entry, "name")) {
                    views.push(ViewContribution {
                        id,
                        name,
                        container: container.clone(),
                        webview: text(entry, "type").as_deref() == Some("webview"),
                        when: text(entry, "when"),
                    });
                }
            }
        }
        views
    }

    /// Accepted but questionable parts of the manifest.
    pub fn warnings(&self) -> Vec<ManifestWarning> {
        let mut warnings = Vec::new();
        if self.declares_extension_kind && self.main.is_none() {
            warnings.push(ManifestWarning::ExtensionKindWithoutMain);
        }
        for (field, entry) in [("main", &self.main), ("browser", &self.browser)] {
            if let Some(path) = entry.as_deref().filter(|path| escapes_extension(path)) {
                warnings.push(ManifestWarning::EntryOutsideExtension {
                    field,
                    path: path.to_string(),
                });
            }
        }
        warnings.extend(
            self.unknown_extension_kinds
                .iter()
                .cloned()
                .map(ManifestWarning::UnknownExtensionKind),
        );
        warnings.extend(
            self.invalid_extension_ids
                .iter()
                .cloned()
                .map(ManifestWarning::InvalidExtensionId),
        );
        warnings
    }

    /// Whether this extension may run on `product`, as VS Code decides it
    /// for a non-built-in extension.
    pub fn check_engine(&self, product: &ProductVersion) -> Result<(), EngineMismatch> {
        check_extension_engine(&self.engine, product, false, self.has_code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn minimal() -> serde_json::Value {
        json!({
            "name": "hello",
            "publisher": "Acme",
            "version": "1.2.3",
            "engines": { "vscode": "^1.80.0", "node": ">=20" },
            "main": "./out/extension.js"
        })
    }

    fn parse(value: serde_json::Value) -> Result<Manifest, ManifestError> {
        Manifest::from_value(value)
    }

    fn with(
        mut value: serde_json::Value,
        key: &str,
        field: serde_json::Value,
    ) -> serde_json::Value {
        value[key] = field;
        value
    }

    fn without(mut value: serde_json::Value, key: &str) -> serde_json::Value {
        value.as_object_mut().unwrap().remove(key);
        value
    }

    fn invalid_field(result: Result<Manifest, ManifestError>) -> &'static str {
        match result {
            Err(ManifestError::Invalid { field, .. }) => field,
            other => panic!("expected an invalid field, got {other:?}"),
        }
    }

    #[test]
    fn parses_a_minimal_manifest() {
        let manifest = parse(minimal()).unwrap();
        assert_eq!(manifest.name, "hello");
        assert_eq!(manifest.publisher.as_deref(), Some("Acme"));
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.engine.raw(), "^1.80.0");
        assert_eq!(manifest.main.as_deref(), Some("./out/extension.js"));
        assert_eq!(manifest.id().to_string(), "Acme.hello");
        assert!(manifest.warnings().is_empty(), "{:?}", manifest.warnings());
    }

    #[test]
    fn rejects_what_vscode_rejects() {
        let cases = [
            (json!("not an object"), "(root)"),
            (with(minimal(), "publisher", json!(3)), "publisher"),
            (without(minimal(), "name"), "name"),
            (with(minimal(), "name", json!(["x"])), "name"),
            (without(minimal(), "version"), "version"),
            (without(minimal(), "engines"), "engines"),
            (
                with(minimal(), "engines", json!({ "node": ">=20" })),
                "engines.vscode",
            ),
            (
                with(minimal(), "engines", json!({ "vscode": 1 })),
                "engines.vscode",
            ),
            (
                with(minimal(), "extensionDependencies", json!("a.b")),
                "extensionDependencies",
            ),
            (
                with(minimal(), "extensionDependencies", json!([1])),
                "extensionDependencies",
            ),
            (
                with(minimal(), "extensionAffinity", json!("x")),
                "extensionAffinity",
            ),
            (
                with(minimal(), "extensionAffinity", json!([1])),
                "extensionAffinity",
            ),
            (
                with(minimal(), "activationEvents", json!("*")),
                "activationEvents",
            ),
            (with(minimal(), "main", json!(true)), "main"),
            (with(minimal(), "browser", json!(1)), "browser"),
            (with(minimal(), "version", json!("1.2")), "version"),
            (with(minimal(), "version", json!("01.2.3")), "version"),
        ];
        for (value, field) in cases {
            assert_eq!(invalid_field(parse(value.clone())), field, "{value}");
        }
    }

    #[test]
    fn publisher_is_optional_like_for_builtin_extensions() {
        let manifest = parse(without(minimal(), "publisher")).unwrap();
        assert_eq!(manifest.id().to_string(), "undefined_publisher.hello");
        // VS Code's scanner replaces any falsy publisher before validating.
        for falsy in [json!(null), json!(false), json!(0), json!("")] {
            let manifest = parse(with(minimal(), "publisher", falsy.clone())).unwrap();
            assert_eq!(manifest.publisher, None, "{falsy}");
            assert_eq!(manifest.id().to_string(), "undefined_publisher.hello");
        }
    }

    #[test]
    fn extension_pack_is_not_validated_by_vscode() {
        for pack in [json!([1, "a.b"]), json!("a.b"), json!(null)] {
            let manifest = parse(with(minimal(), "extensionPack", pack.clone()))
                .unwrap_or_else(|error| panic!("{pack}: {error}"));
            let expected: Vec<ExtensionId> = if pack.is_array() {
                vec![ExtensionId::parse("a.b").unwrap()]
            } else {
                Vec::new()
            };
            assert_eq!(manifest.extension_pack, expected, "{pack}");
        }
    }

    #[test]
    fn extension_affinity_is_checked_before_activation_events() {
        let both_invalid = with(
            with(without(minimal(), "main"), "extensionAffinity", json!("x")),
            "activationEvents",
            json!(["*"]),
        );
        assert_eq!(invalid_field(parse(both_invalid)), "extensionAffinity");
    }

    #[test]
    fn activation_events_require_code() {
        let declarative = without(minimal(), "main");
        assert_eq!(
            invalid_field(parse(with(
                declarative.clone(),
                "activationEvents",
                json!(["*"])
            ))),
            "activationEvents"
        );
        let browser_only = with(declarative, "browser", json!("./web.js"));
        parse(with(browser_only, "activationEvents", json!(["*"]))).unwrap();
    }

    #[test]
    fn accepts_semver_versions_like_node_semver() {
        for version in [
            "1.2.3",
            "0.0.1",
            "1.2.3-beta.1",
            "1.2.3+build.5",
            "v1.2.3",
            "1.25.2026092308",
            "9007199254740991.0.0",
        ] {
            parse(with(minimal(), "version", json!(version)))
                .unwrap_or_else(|error| panic!("{version:?}: {error}"));
        }
        let too_long = format!("1.2.3-{}", "a".repeat(251));
        // Checked by running VS Code's vendored node-semver: no trimming, no
        // `=`, nothing beyond 2^53 - 1, at most 256 characters.
        for version in [
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.3-",
            "1.2.3-01",
            "x.y.z",
            " 1.2.3 ",
            "1.2.3\n",
            "=1.2.3",
            "9007199254740992.0.0",
            too_long.as_str(),
        ] {
            assert_eq!(
                invalid_field(parse(with(minimal(), "version", json!(version)))),
                "version",
                "{version:?}"
            );
        }
    }

    #[test]
    fn extension_kind_is_a_string_or_a_list() {
        let single = parse(with(minimal(), "extensionKind", json!("ui"))).unwrap();
        assert_eq!(single.extension_kind, vec![ExtensionKind::Ui]);
        let list = parse(with(
            minimal(),
            "extensionKind",
            json!(["ui", "workspace", "web"]),
        ))
        .unwrap();
        assert_eq!(
            list.extension_kind,
            vec![
                ExtensionKind::Ui,
                ExtensionKind::Workspace,
                ExtensionKind::Web
            ]
        );
        let unknown = parse(with(minimal(), "extensionKind", json!(["ui", "cloud"]))).unwrap();
        assert_eq!(unknown.extension_kind, vec![ExtensionKind::Ui]);
        assert_eq!(
            unknown.warnings(),
            vec![ManifestWarning::UnknownExtensionKind("cloud".into())]
        );
    }

    #[test]
    fn warns_like_vscode() {
        for kind in [json!(["ui"]), json!([])] {
            let kind_without_main = with(without(minimal(), "main"), "extensionKind", kind.clone());
            assert_eq!(
                parse(kind_without_main).unwrap().warnings(),
                vec![ManifestWarning::ExtensionKindWithoutMain],
                "{kind}"
            );
        }
        // Backslashes too: on Windows, Node's path.join treats them as
        // separators.
        for outside in ["../elsewhere/extension.js", "out/../../x.js", "..\\x.js"] {
            assert_eq!(
                parse(with(minimal(), "main", json!(outside)))
                    .unwrap()
                    .warnings(),
                vec![ManifestWarning::EntryOutsideExtension {
                    field: "main",
                    path: outside.into()
                }],
                "{outside}"
            );
        }
        // VS Code (like Node's path.join) appends even a leading-slash path
        // to the extension folder, so it stays inside.
        for inside in ["out/../web/./x.js", "/abs/extension.js"] {
            let manifest = parse(with(minimal(), "browser", json!(inside))).unwrap();
            assert!(manifest.warnings().is_empty(), "{inside}");
        }
    }

    #[test]
    fn keeps_enabled_api_proposals() {
        let manifest = parse(with(
            minimal(),
            "enabledApiProposals",
            json!(["chatParticipant", 3, "terminalDataWriteEvent"]),
        ))
        .unwrap();
        assert_eq!(
            manifest.enabled_api_proposals,
            vec![
                "chatParticipant".to_string(),
                "terminalDataWriteEvent".to_string()
            ]
        );
        assert!(parse(minimal()).unwrap().enabled_api_proposals.is_empty());
    }

    #[test]
    fn extension_ids_compare_case_insensitively() {
        let manifest = parse(with(
            minimal(),
            "extensionDependencies",
            json!(["vscode.Git", "not-an-id", "ms-python.python"]),
        ))
        .unwrap();
        // Kept, like VS Code: an unresolvable dependency must still block
        // activation rather than silently disappear.
        assert_eq!(manifest.extension_dependencies.len(), 3);
        assert_eq!(
            manifest.extension_dependencies[0],
            ExtensionId::parse("VSCODE.git").unwrap()
        );
        assert_eq!(manifest.extension_dependencies[1].as_str(), "not-an-id");
        assert_eq!(
            manifest.extension_dependencies[0].to_string(),
            "vscode.Git",
            "as written"
        );
        assert_eq!(
            manifest.warnings(),
            vec![ManifestWarning::InvalidExtensionId("not-an-id".into())]
        );
        for invalid in ["", "a", ".a", "a.", "a b.c"] {
            assert_eq!(ExtensionId::parse(invalid), None, "{invalid:?}");
        }
        // Like JS toLowerCase, beyond ASCII.
        assert_eq!(
            ExtensionId::new(Some("Éditeur"), "Ext"),
            ExtensionId::new(Some("éditeur"), "ext")
        );
    }

    #[test]
    fn derives_activation_events_like_vscode() {
        let manifest = parse(json!({
            "name": "hello",
            "publisher": "Acme",
            "version": "1.0.0",
            "engines": { "vscode": "^1.80.0" },
            "main": "./extension.js",
            "activationEvents": ["onStartupFinished", "onUri"],
            "contributes": {
                "commands": [
                    { "command": "hello.run", "title": "Run" },
                    { "title": "no command id" },
                    { "command": "", "title": "empty command id" }
                ],
                "languages": [
                    { "id": "hello-lang", "configuration": "./language-configuration.json" },
                    { "id": "no-configuration", "extensions": [".nc"] },
                    { "id": "", "configuration": "./empty-id.json" },
                    { "id": "empty-configuration", "configuration": "" }
                ]
            }
        }))
        .unwrap();
        assert_eq!(
            manifest.effective_activation_events(),
            vec![
                ActivationEvent::OnStartupFinished,
                ActivationEvent::OnUri(Some("acme.hello".into())),
                ActivationEvent::OnCommand("hello.run".into()),
                ActivationEvent::OnLanguage("hello-lang".into()),
            ]
        );
    }

    #[test]
    fn a_single_command_object_counts_as_a_list() {
        let manifest = parse(with(
            minimal(),
            "contributes",
            json!({ "commands": { "command": "hello.run", "title": { "value": "Run", "original": "Run" } } }),
        ))
        .unwrap();
        assert_eq!(
            manifest.commands,
            vec![CommandContribution {
                command: "hello.run".into(),
                title: "Run".into(),
                category: None,
            }]
        );
    }

    #[test]
    fn extensions_without_code_have_no_activation_events() {
        let theme = parse(json!({
            "name": "theme",
            "publisher": "Acme",
            "version": "1.0.0",
            "engines": { "vscode": "*" },
            "contributes": { "commands": [{ "command": "never.run", "title": "x" }] }
        }))
        .unwrap();
        assert!(theme.effective_activation_events().is_empty());
    }

    #[test]
    fn classifies_declarative_executable_and_hybrid() {
        let declarative = with(
            without(minimal(), "main"),
            "contributes",
            json!({ "themes": [{}] }),
        );
        assert_eq!(
            parse(declarative).unwrap().extension_type(),
            ExtensionType::Declarative
        );
        let executable = with(
            minimal(),
            "contributes",
            json!({ "commands": [], "configuration": {} }),
        );
        assert_eq!(
            parse(executable).unwrap().extension_type(),
            ExtensionType::Executable
        );
        for point in [
            "themes",
            "iconThemes",
            "productIconThemes",
            "grammars",
            "snippets",
            "languages",
        ] {
            let hybrid = with(minimal(), "contributes", json!({ point: [{ "id": "x" }] }));
            assert_eq!(
                parse(hybrid).unwrap().extension_type(),
                ExtensionType::Hybrid,
                "{point}"
            );
            let empty = with(minimal(), "contributes", json!({ point: [] }));
            assert_eq!(
                parse(empty).unwrap().extension_type(),
                ExtensionType::Executable,
                "empty {point}"
            );
        }
        let browser_only = with(without(minimal(), "main"), "browser", json!("./web.js"));
        assert_eq!(
            parse(browser_only).unwrap().extension_type(),
            ExtensionType::Executable
        );
    }

    #[test]
    fn engine_is_only_checked_for_extensions_with_code() {
        let product = ProductVersion::parse("1.79.0").unwrap();
        assert_eq!(
            parse(minimal()).unwrap().check_engine(&product),
            Err(EngineMismatch::Incompatible)
        );
        let declarative = with(
            without(minimal(), "main"),
            "engines",
            json!({ "vscode": "not a version" }),
        );
        assert_eq!(parse(declarative).unwrap().check_engine(&product), Ok(()));
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
    }

    #[test]
    fn load_resolves_placeholders_from_package_nls_json() {
        let manifest = Manifest::load(&fixture("localized")).unwrap();
        assert_eq!(manifest.display_name.as_deref(), Some("Localized Fixture"));
        assert_eq!(
            manifest.commands[0],
            CommandContribution {
                command: "localized.greet".into(),
                title: "Greet".into(),
                category: Some("Localized".into()),
            }
        );
        assert_eq!(
            manifest.commands[1].title, "%command.missing.title%",
            "an unknown key is left as written"
        );
    }

    #[test]
    fn load_localized_falls_back_to_the_default_messages() {
        let manifest = Manifest::load_localized(&fixture("localized"), "fr").unwrap();
        assert_eq!(manifest.display_name.as_deref(), Some("Fixture localisée"));
        assert_eq!(manifest.commands[0].title, "Saluer");
        assert_eq!(manifest.commands[0].category.as_deref(), Some("Localized"));
        let regional = Manifest::load_localized(&fixture("localized"), "fr-CA").unwrap();
        assert_eq!(
            regional.commands[0].title, "Saluer",
            "fr-CA falls back to fr"
        );
        let unknown_locale = Manifest::load_localized(&fixture("localized"), "xx").unwrap();
        assert_eq!(
            unknown_locale.display_name.as_deref(),
            Some("Localized Fixture")
        );
    }

    /// Temporary extension folder, removed on drop.
    struct TempExtension(PathBuf);

    impl TempExtension {
        fn new(files: &[(&str, &str)]) -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-manifest-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            for (name, content) in files {
                std::fs::write(dir.join(name), content).unwrap();
            }
            Self(dir)
        }
    }

    impl Drop for TempExtension {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PLACEHOLDER_MANIFEST: &str = r#"{
        "name": "x", "publisher": "p", "version": "1.0.0",
        "engines": { "vscode": "^1.80.0" },
        "displayName": "%name%", "description": "%description%"
    }"#;

    /// Display name and description after localization.
    fn localized(files: &[(&str, &str)], locale: Option<&str>) -> (String, String) {
        let mut all = vec![("package.json", PLACEHOLDER_MANIFEST)];
        all.extend_from_slice(files);
        let extension = TempExtension::new(&all);
        let manifest = match locale {
            Some(locale) => Manifest::load_localized(&extension.0, locale),
            None => Manifest::load(&extension.0),
        }
        .unwrap();
        (
            manifest.display_name.unwrap(),
            manifest.description.unwrap(),
        )
    }

    fn pair(name: &str, description: &str) -> (String, String) {
        (name.to_string(), description.to_string())
    }

    #[test]
    fn a_byte_order_mark_is_whitespace_outside_strings() {
        assert_eq!(
            parse_jsonc("\u{feff}{\"a\": \"\u{feff}\"}").unwrap(),
            serde_json::json!({ "a": "\u{feff}" })
        );
    }

    #[test]
    fn message_bundles_are_jsonc() {
        let bundle = r#"{
            // comment
            "name": "Name", /* block */
            "description": "Has // no comment, and /* none */",
        }"#;
        assert_eq!(
            localized(&[("package.nls.json", bundle)], None),
            pair("Name", "Has // no comment, and /* none */")
        );
    }

    #[test]
    fn no_default_bundle_means_no_localization_at_all() {
        let french = r#"{ "name": "Nom" }"#;
        assert_eq!(
            localized(&[("package.nls.fr.json", french)], Some("fr")),
            pair("%name%", "%description%")
        );
    }

    #[test]
    fn the_first_existing_locale_bundle_wins_even_if_broken() {
        let default = r#"{ "name": "Name", "description": "Description" }"#;
        let french = r#"{ "name": "Nom" }"#;
        let files = [
            ("package.nls.json", default),
            ("package.nls.fr-ca.json", "{ broken"),
            ("package.nls.fr.json", french),
        ];
        assert_eq!(
            localized(&files, Some("fr-ca")),
            pair("Name", "Description"),
            "fr-ca exists, so fr is never tried; its bad JSON leaves the defaults"
        );
    }

    #[test]
    fn a_broken_default_bundle_leaves_the_manifest_untranslated() {
        let french = r#"{ "name": "Nom" }"#;
        let files = [
            ("package.nls.json", "{ broken"),
            ("package.nls.fr.json", french),
        ];
        assert_eq!(
            localized(&files, Some("fr")),
            pair("%name%", "%description%")
        );
        assert_eq!(
            localized(&[("package.nls.json", r#"["not an object"]"#)], None),
            pair("%name%", "%description%")
        );
    }

    #[test]
    fn only_a_missing_key_falls_back_to_the_default_bundle() {
        let default = r#"{ "name": "Name", "description": "Description" }"#;
        let french = r#"{ "name": 5 }"#;
        let files = [
            ("package.nls.json", default),
            ("package.nls.fr.json", french),
        ];
        assert_eq!(
            localized(&files, Some("fr")),
            pair("%name%", "Description"),
            "a present but unusable translation keeps the placeholder"
        );
    }

    /// Makes `name` in `extension` one byte over `limit`, without writing
    /// it (a sparse file).
    fn oversize(extension: &TempExtension, name: &str, limit: u64) {
        std::fs::File::create(extension.0.join(name))
            .unwrap()
            .set_len(limit + 1)
            .unwrap();
    }

    #[test]
    fn a_huge_manifest_is_refused_without_reading_it_all() {
        let extension = TempExtension::new(&[]);
        oversize(&extension, "package.json", MAX_MANIFEST_BYTES);
        match Manifest::load(&extension.0) {
            Err(ManifestError::TooLarge { path, limit }) => {
                assert!(path.ends_with("package.json"));
                assert_eq!(limit, MAX_MANIFEST_BYTES);
            }
            other => panic!("expected TooLarge, got {other:?}"),
        }
    }

    #[test]
    fn a_huge_message_bundle_is_ignored_like_a_broken_one() {
        let extension = TempExtension::new(&[("package.json", PLACEHOLDER_MANIFEST)]);
        oversize(&extension, "package.nls.json", MAX_MESSAGE_BUNDLE_BYTES);
        let manifest = Manifest::load(&extension.0).unwrap();
        assert_eq!(manifest.display_name.as_deref(), Some("%name%"));
    }

    #[test]
    fn load_reports_a_missing_manifest_with_its_path() {
        match Manifest::load(&fixture("does-not-exist")) {
            Err(ManifestError::Io { path, .. }) => assert!(path.ends_with("package.json")),
            other => panic!("expected an I/O error, got {other:?}"),
        }
    }

    #[test]
    fn every_fixture_extension_loads_and_is_classified() {
        let expected = [
            ("hello-world", ExtensionType::Executable),
            ("esm-hello-world", ExtensionType::Executable),
            ("npm-dependency", ExtensionType::Executable),
            ("child-process", ExtensionType::Executable),
            ("worker-threads", ExtensionType::Executable),
            ("module-hooks", ExtensionType::Executable),
            ("native-addon", ExtensionType::Executable),
            ("slow-command", ExtensionType::Executable),
            ("localized", ExtensionType::Executable),
            ("declarative-theme", ExtensionType::Declarative),
            ("declarative-language", ExtensionType::Declarative),
            ("language-ini", ExtensionType::Declarative),
            ("browser-only", ExtensionType::Executable),
            ("esm-type-module", ExtensionType::Executable),
        ];
        for (name, extension_type) in expected {
            let manifest =
                Manifest::load(&fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(manifest.extension_type(), extension_type, "{name}");
            assert!(
                manifest.warnings().is_empty(),
                "{name}: {:?}",
                manifest.warnings()
            );
        }
    }

    fn real(file: &str) -> Manifest {
        let path = fixture("manifests").join(file);
        let json = std::fs::read_to_string(&path).unwrap();
        Manifest::from_json(&json).unwrap_or_else(|error| panic!("{file}: {error}"))
    }

    #[test]
    fn real_world_manifests_parse_without_warnings() {
        let product = ProductVersion::parse("1.101.0").unwrap();
        for (file, id) in [
            (
                "esbenp.prettier-vscode.package.json",
                "esbenp.prettier-vscode",
            ),
            (
                "dbaeumer.vscode-eslint.package.json",
                "dbaeumer.vscode-eslint",
            ),
            ("redhat.vscode-yaml.package.json", "redhat.vscode-yaml"),
            (
                "Catppuccin.catppuccin-vsc.package.json",
                "catppuccin.catppuccin-vsc",
            ),
            (
                "vscode-icons-team.vscode-icons.package.json",
                "vscode-icons-team.vscode-icons",
            ),
        ] {
            let manifest = real(file);
            assert_eq!(manifest.id(), ExtensionId::parse(id).unwrap(), "{file}");
            assert!(
                manifest.warnings().is_empty(),
                "{file}: {:?}",
                manifest.warnings()
            );
            assert_eq!(manifest.extension_type(), ExtensionType::Hybrid, "{file}");
            assert_eq!(manifest.check_engine(&product), Ok(()), "{file} vs 1.101.0");
        }
    }

    #[test]
    fn real_world_details() {
        let eslint = real("dbaeumer.vscode-eslint.package.json");
        assert_eq!(eslint.main.as_deref(), Some("./client/out/extension"));
        assert_eq!(eslint.extension_kind, vec![ExtensionKind::Workspace]);
        assert_eq!(eslint.commands.len(), 6);
        let events = eslint.effective_activation_events();
        assert_eq!(events[0], ActivationEvent::OnStartupFinished);
        assert!(events.contains(&ActivationEvent::OnCommand("eslint.executeAutofix".into())));

        let yaml = real("redhat.vscode-yaml.package.json");
        assert!(yaml
            .effective_activation_events()
            .contains(&ActivationEvent::OnLanguage("yaml".into())));
        assert!(yaml.contributes.contains_key("grammars"));
        assert!(yaml.extension_dependencies.is_empty());

        let prettier = real("esbenp.prettier-vscode.package.json");
        assert_eq!(
            prettier.browser.as_deref(),
            Some("./dist/web-extension.cjs")
        );
        assert_eq!(
            prettier.commands[0].title, "%ext.command.createConfigFile.title%",
            "unlocalized: only the manifest was vendored, not package.nls.json"
        );
        assert_eq!(
            prettier.check_engine(&ProductVersion::parse("1.100.0").unwrap()),
            Err(EngineMismatch::Incompatible)
        );

        let catppuccin = real("Catppuccin.catppuccin-vsc.package.json");
        assert_eq!(catppuccin.main.as_deref(), Some("dist/main.cjs"));
        assert!(catppuccin.contributes.contains_key("themes"));
        assert!(catppuccin.capabilities.is_some());
    }
}
