//! File icon themes (`contributes.iconThemes`).
//!
//! VS Code turns a file icon theme into CSS (`fileIconThemeData.ts`) and
//! gives each tree item classes (`getIconClasses.ts`); the browser's
//! cascade then decides which icon shows. This module keeps the rules VS
//! Code would write and applies the cascade itself: the most specific
//! selector wins, the later rule on a tie, and each property (glyph, color,
//! size, font, image) separately. A well-formed theme looks the same here
//! as in VS Code, quirks included; this was checked against VS Code's own
//! style sheet code running in a browser.
//!
//! Known differences, all on malformed themes:
//! - a `fontCharacter` holding a raw newline or ending in a backslash: VS
//!   Code's style sheet breaks there and later rules are mangled; here only
//!   that glyph is dropped, with a diagnostic;
//! - JSON that VS Code's lenient parser takes but this one refuses (numbers
//!   out of range, lone surrogates, nesting deeper than 128) fails the load;
//! - a `__proto__` key is an ordinary key here, a prototype in VS Code;
//! - a path leaving the extension fails the load (VS Code only warns).

use crate::color::Color;
use crate::css;
use crate::editor_theme::Appearance;
use crate::ordered::{array_index, Json};
use crate::paths::{read, resolve};
use crate::ThemeError;
use native_osscode_manifest::parse_jsonc_to;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A font an icon theme ships (`fonts`), for its glyph icons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IconFont {
    pub id: String,
    /// CSS `font-weight`, as VS Code writes it (`css.identValue`).
    pub weight: String,
    /// CSS `font-style`, as VS Code writes it.
    pub style: String,
    pub sources: Vec<FontSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FontSource {
    /// Inside the extension folder, relative to it.
    pub path: PathBuf,
    /// CSS `format()`: `woff`, `truetype`, ...
    pub format: String,
}

/// A language's own icon (`contributes.languages[].icon`), which VS Code
/// shows for files of that language when the icon theme has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageIcon {
    pub light: PathBuf,
    pub dark: PathBuf,
}

/// What to draw for a file or folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileIcon {
    /// Text drawn with `font_id`: usually one private-use character.
    pub glyph: Option<String>,
    pub font_id: Option<String>,
    /// CSS font size: relative (`150%`, `1.2em`) to the item's text, or
    /// absolute (`12px`).
    pub font_size: Option<String>,
    pub color: Option<Color>,
    /// An image drawn behind the glyph (usually instead of one). With
    /// `mask`, it is the shape the glyph and background are clipped to, as
    /// VS Code draws `usesCurrentColor` themes.
    pub image: Option<IconImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IconImage {
    /// Inside the extension folder, relative to it — or, for a
    /// [`LanguageIcon`], the path given.
    pub path: PathBuf,
    /// Draw the image's shape in the text color (`usesCurrentColor`).
    pub mask: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    RootFolder,
}

/// A file or folder whose icon is wanted.
#[derive(Debug, Clone, Copy)]
pub struct IconQuery<'a> {
    kind: Kind,
    name: &'a str,
    parent: Option<&'a str>,
    expanded: bool,
    language: Option<&'a str>,
    language_icon: Option<&'a LanguageIcon>,
}

impl<'a> IconQuery<'a> {
    fn new(kind: Kind, name: &'a str) -> Self {
        Self {
            kind,
            name,
            parent: None,
            expanded: false,
            language: None,
            language_icon: None,
        }
    }

    /// A file called `name`.
    pub fn file(name: &'a str) -> Self {
        Self::new(Kind::File, name)
    }

    pub fn folder(name: &'a str) -> Self {
        Self::new(Kind::Folder, name)
    }

    /// A workspace root folder.
    pub fn root_folder(name: &'a str) -> Self {
        Self::new(Kind::RootFolder, name)
    }

    /// The name of the folder it is in.
    pub fn in_folder(mut self, parent: &'a str) -> Self {
        self.parent = Some(parent);
        self
    }

    /// A folder shown open in a tree.
    pub fn expanded(mut self) -> Self {
        self.expanded = true;
        self
    }

    /// The language id of a file.
    pub fn language(mut self, language: &'a str) -> Self {
        self.language = Some(language);
        self
    }

    /// The icon that language contributes, if any.
    pub fn language_icon(mut self, icon: &'a LanguageIcon) -> Self {
        self.language_icon = Some(icon);
        self
    }

    /// `getIconClasses`: the classes VS Code gives the item. The classes
    /// of a file's extensions are not listed: selectors test the name
    /// instead (see [`NameTest`]).
    fn item(&self) -> Item {
        let mut classes = HashSet::new();
        classes.insert(
            match self.kind {
                Kind::File => "file-icon",
                Kind::Folder => "folder-icon",
                Kind::RootFolder => "rootfolder-icon",
            }
            .to_string(),
        );
        let name = selector_escape(&self.name.to_lowercase());
        if let Some(parent) = self.parent.filter(|parent| !parent.is_empty()) {
            classes.insert(format!(
                "{}-name-dir-icon",
                selector_escape(&parent.to_lowercase())
            ));
        }
        let mut file_name = None;
        match self.kind {
            Kind::RootFolder => {
                classes.insert(format!("{name}-root-name-folder-icon"));
            }
            Kind::Folder => {
                classes.insert(format!("{name}-name-folder-icon"));
            }
            Kind::File => {
                if !name.is_empty() {
                    classes.insert("name-file-icon".to_string());
                    classes.insert("ext-file-icon".to_string());
                    file_name = Some(name);
                }
                if let Some(language) = self.language.filter(|language| !language.is_empty()) {
                    classes.insert(format!("{}-lang-file-icon", selector_escape(language)));
                }
            }
        }
        // VS Code's guard against names with many dots: past 255 UTF-16
        // units, no extension classes.
        let extensions = file_name
            .as_ref()
            .is_some_and(|name| name.encode_utf16().count() <= 255);
        Item {
            classes,
            name: file_name,
            extensions,
            expanded: self.expanded && self.kind != Kind::File,
        }
    }
}

/// An item as the style sheet sees it.
struct Item {
    classes: HashSet<String>,
    /// A file's name, lowercased and escaped as in its classes.
    name: Option<String>,
    /// Whether the file has its extension classes.
    extensions: bool,
    expanded: bool,
}

impl Item {
    /// The keys under which [`FileIconTheme`] indexes the selectors that
    /// can match this item.
    fn anchors(&self) -> Vec<String> {
        let mut anchors: Vec<String> = self
            .classes
            .iter()
            .map(|class| format!("c:{class}"))
            .collect();
        if let Some(name) = &self.name {
            anchors.push(format!("n:{name}"));
            if self.extensions {
                if let Some((_, last)) = name.rsplit_once('.') {
                    anchors.push(format!("x:{last}"));
                }
            }
        }
        anchors
    }
}

/// What a file name selector asks of the name, in place of the classes
/// VS Code writes for each of its extensions — one per dot of the key, so
/// a theme with long dotted keys cannot make this host build huge strings.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NameTest {
    None,
    /// `fileNames`: `.{name}-name-file-icon` plus one class per extension
    /// of the name — the name is this one (and short enough to have its
    /// extension classes if it has extensions).
    Is(String),
    /// `fileExtensions`: `.{ext}-ext-file-icon` for every dot-suffix of the
    /// key — the name ends with `.` + key and has its extension classes.
    Extension(String),
}

impl NameTest {
    /// Classes the test stands for.
    fn classes(&self) -> usize {
        match self {
            NameTest::None => 0,
            NameTest::Is(name) => 1 + name.matches('.').count(),
            NameTest::Extension(extension) => 1 + extension.matches('.').count(),
        }
    }

    fn passes(&self, item: &Item) -> bool {
        match self {
            NameTest::None => true,
            NameTest::Is(name) => {
                item.name.as_deref() == Some(name.as_str())
                    && (item.extensions || !name.contains('.'))
            }
            NameTest::Extension(extension) => {
                item.extensions
                    && item.name.as_ref().is_some_and(|name| {
                        name.len() > extension.len()
                            && name.ends_with(extension.as_str())
                            && name.as_bytes()[name.len() - extension.len() - 1] == b'.'
                    })
            }
        }
    }
}

/// `fileIconSelectorEscape`: whitespace (JavaScript's `\s`) becomes `/`.
fn selector_escape(text: &str) -> String {
    text.chars()
        .map(|c| {
            let js_space = (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
            if js_space {
                '/'
            } else {
                c
            }
        })
        .collect()
}

/// One selector of a rule: `[.vs] .show-file-icons [<expanded>] .a.b::before`.
#[derive(Debug, Clone)]
struct Selector {
    /// `.vs`, `.hc-black` or `.hc-light` on the workbench.
    theme: Option<Appearance>,
    /// `.monaco-tl-twistie.collapsible:not(.collapsed) + .monaco-tl-contents`
    expanded: bool,
    classes: Vec<String>,
    name: NameTest,
    /// Classes counted (`::before` is on every selector).
    specificity: usize,
}

impl Selector {
    fn new(
        theme: Option<Appearance>,
        expanded: bool,
        classes: Vec<String>,
        name: NameTest,
    ) -> Self {
        let specificity = usize::from(theme.is_some())
            + 1
            + if expanded { 4 } else { 0 }
            + classes.len()
            + name.classes();
        Self {
            theme,
            expanded,
            classes,
            name,
            specificity,
        }
    }

    fn plain(classes: Vec<String>) -> Self {
        Self::new(None, false, classes, NameTest::None)
    }

    /// The index key of the selector: one thing every item it matches has.
    fn anchor(&self) -> String {
        match &self.name {
            NameTest::Is(name) => format!("n:{name}"),
            NameTest::Extension(extension) => {
                format!("x:{}", extension.rsplit('.').next().unwrap_or(extension))
            }
            NameTest::None => format!("c:{}", self.classes[0]),
        }
    }

    /// Its specificity, if it matches.
    fn matches(&self, item: &Item, appearance: Appearance) -> Option<usize> {
        let fits = self.theme.is_none_or(|theme| theme == appearance)
            && (!self.expanded || item.expanded)
            && self
                .classes
                .iter()
                .all(|class| item.classes.contains(class))
            && self.name.passes(item);
        fits.then_some(self.specificity)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Content {
    /// `'\2001'`, the blank VS Code puts before an image.
    EmQuad,
    Text(String),
}

/// The declarations of a rule that decide the icon; `None` is not set.
#[derive(Debug, Clone, Default)]
struct Declarations {
    content: Option<Content>,
    color: Option<Color>,
    font_size: Option<String>,
    font_family: Option<String>,
    /// `background-image`: an image, or `none`/`unset`.
    background: Option<Option<PathBuf>>,
    mask: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct Rule {
    selectors: Vec<Selector>,
    declarations: Declarations,
}

/// A file icon theme, ready to answer which icon an item gets.
#[derive(Debug, Clone)]
pub struct FileIconTheme {
    /// The contribution's `id` (VS Code's settings id).
    pub id: String,
    pub label: String,
    pub has_file_icons: bool,
    pub has_folder_icons: bool,
    /// The theme's folder icons replace the tree's twisties.
    pub hides_explorer_arrows: bool,
    /// Whether languages' own icons fill in (see [`LanguageIcon`]).
    pub show_language_mode_icons: bool,
    pub fonts: Vec<IconFont>,
    pub diagnostics: Vec<String>,
    rules: Vec<Rule>,
    /// Selectors by what an item must have to match them (see
    /// [`Selector::anchor`]): (rule, selector) positions.
    index: HashMap<String, Vec<(usize, usize)>>,
    covered_languages: BTreeSet<String>,
    uses_current_color: bool,
}

fn invalid(path: &Path, message: impl Into<String>) -> ThemeError {
    ThemeError::Invalid {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

/// A value VS Code passes to a string function: anything else makes it
/// throw and the theme fail to load.
fn string<'a>(value: &'a Json, what: &str, file: &Path) -> Result<&'a str, ThemeError> {
    value.as_str().ok_or_else(|| {
        invalid(
            file,
            format!(
                "{what} is {} where VS Code needs a string (it fails to load this theme)",
                value.kind()
            ),
        )
    })
}

/// A definition id: JavaScript turns any value used as a key into a string.
fn definition_key(value: &Json) -> String {
    value.js_string()
}

/// Properties every JavaScript object inherits: `obj[name]` is truthy for
/// them even on an empty object.
const PROTOTYPE_PROPERTIES: &[&str] = &[
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// `tryNormalizeFontSize`: `px` becomes a percentage of 13px.
fn normalize_font_size(size: Option<&Json>, file: &Path) -> Result<Option<String>, ThemeError> {
    let Some(size) = size.filter(|size| size.truthy()) else {
        return Ok(None);
    };
    let size = string(size, "a font `size`", file)?;
    if size.ends_with("px") {
        // parseInt(size, 10)
        let trimmed = size.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        let (sign, digits) = match trimmed.strip_prefix('-') {
            Some(rest) => (-1.0, rest),
            None => (1.0, trimmed.strip_prefix('+').unwrap_or(trimmed)),
        };
        let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(value) = digits.parse::<f64>() {
            // Math.round
            let percent = (sign * value / 13.0 * 100.0 + 0.5).floor();
            return Ok(Some(format!("{}%", percent + 0.0)));
        }
    }
    Ok(Some(size.to_string()))
}

/// `^#[0-9a-fA-F]{0,6}$`, then what a browser accepts as a CSS color.
fn font_color(value: &str) -> Option<Color> {
    let digits = value.strip_prefix('#')?;
    if digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    matches!(digits.len(), 3 | 4 | 6)
        .then(|| Color::from_hex(value))
        .flatten()
}

/// `fontSizeRegex`: `^[\w_.%+-]+$`.
fn is_font_size(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '%' | '+' | '-'))
}

/// `handleParentFolder`: `dir/name` also requires the parent folder class.
fn parent_folder(key: &str, classes: &mut Vec<String>) -> String {
    match key.rfind('/') {
        Some(slash) => {
            classes.push(format!("{}-name-dir-icon", selector_escape(&key[..slash])));
            key[slash + 1..].to_string()
        }
        None => key.to_string(),
    }
}

/// `collectSelectors`' results.
#[derive(Default)]
struct Collected {
    /// Selectors by definition id, ids in order of first use.
    by_definition: Vec<(String, Vec<Selector>)>,
    positions: HashMap<String, usize>,
    has_file_icons: bool,
    has_folder_icons: bool,
    has_specific_file_icons: bool,
    covered_languages: BTreeSet<String>,
    /// A definition id VS Code chokes on: `selectorByDefinitionId[id]` is
    /// an inherited function, and `list.push` throws.
    fatal: Option<String>,
}

impl Collected {
    fn add(&mut self, selector: Selector, definition: &Json) {
        if !definition.truthy() {
            return;
        }
        let key = definition_key(definition);
        if PROTOTYPE_PROPERTIES.contains(&key.as_str()) {
            self.fatal.get_or_insert(format!(
                "definition id `{key}` is a JavaScript object property (VS Code fails to load this theme)"
            ));
            return;
        }
        match self.positions.get(&key) {
            Some(&at) => self.by_definition[at].1.push(selector),
            None => {
                self.positions.insert(key.clone(), self.by_definition.len());
                self.by_definition.push((key, vec![selector]));
            }
        }
    }

    /// `for (const key in associations[property])`, with the values.
    fn entries(associations: &Json, property: &str) -> Vec<(String, Json)> {
        associations
            .get(property)
            .filter(|value| value.truthy())
            .map(Json::entries)
            .unwrap_or_default()
    }

    /// `collectSelectors`.
    fn collect(&mut self, associations: Option<&Json>, theme: Option<Appearance>) {
        let Some(associations) = associations.filter(|value| value.truthy()) else {
            return;
        };
        let selector = |expanded: bool, classes: Vec<String>| {
            Selector::new(theme, expanded, classes, NameTest::None)
        };
        let get = |property: &str| associations.get(property).filter(|value| value.truthy());
        let one = |class: &str| vec![class.to_string()];

        if let Some(folder) = get("folder") {
            self.add(selector(false, one("folder-icon")), folder);
            self.has_folder_icons = true;
        }
        if let Some(expanded) = get("folderExpanded") {
            self.add(selector(true, one("folder-icon")), expanded);
            self.has_folder_icons = true;
        }
        if let Some(root) = get("rootFolder").or(get("folder")) {
            self.add(selector(false, one("rootfolder-icon")), root);
            self.has_folder_icons = true;
        }
        if let Some(root) = get("rootFolderExpanded").or(get("folderExpanded")) {
            self.add(selector(true, one("rootfolder-icon")), root);
            self.has_folder_icons = true;
        }
        if let Some(file) = get("file") {
            self.add(selector(false, one("file-icon")), file);
            self.has_file_icons = true;
        }
        for (property, expanded) in [("folderNames", false), ("folderNamesExpanded", true)] {
            for (key, definition) in Self::entries(associations, property) {
                let mut classes = Vec::new();
                let name = parent_folder(&key.to_lowercase(), &mut classes);
                classes.push(format!("{}-name-folder-icon", selector_escape(&name)));
                classes.push("folder-icon".to_string());
                self.add(selector(expanded, classes), &definition);
                self.has_folder_icons = true;
            }
        }
        for (property, expanded) in [
            ("rootFolderNames", false),
            ("rootFolderNamesExpanded", true),
        ] {
            for (key, definition) in Self::entries(associations, property) {
                let classes = vec![
                    format!(
                        "{}-root-name-folder-icon",
                        selector_escape(&key.to_lowercase())
                    ),
                    "rootfolder-icon".to_string(),
                ];
                self.add(selector(expanded, classes), &definition);
                self.has_folder_icons = true;
            }
        }

        let mut language_ids = associations
            .get("languageIds")
            .filter(|ids| ids.truthy())
            .cloned();
        // `if (!languageIds.jsonc && languageIds.json) languageIds.jsonc = languageIds.json`
        if let Some(Json::Object(ids)) = language_ids.as_mut() {
            let json = ids.get("json").filter(|value| value.truthy()).cloned();
            let has_jsonc = ids.get("jsonc").is_some_and(Json::truthy);
            if let (Some(json), false) = (json, has_jsonc) {
                ids.set("jsonc", json);
            }
        }
        let languages = language_ids.as_ref().map(Json::entries).unwrap_or_default();
        for (language, definition) in languages {
            let classes = vec![
                format!("{}-lang-file-icon", selector_escape(&language)),
                "file-icon".to_string(),
            ];
            self.add(selector(false, classes), &definition);
            self.has_file_icons = true;
            self.has_specific_file_icons = true;
            self.covered_languages.insert(language);
        }

        for (key, definition) in Self::entries(associations, "fileExtensions") {
            let mut classes = Vec::new();
            let extension = selector_escape(&parent_folder(&key.to_lowercase(), &mut classes));
            classes.push("ext-file-icon".to_string());
            classes.push("file-icon".to_string());
            let selector = Selector::new(theme, false, classes, NameTest::Extension(extension));
            self.add(selector, &definition);
            self.has_file_icons = true;
            self.has_specific_file_icons = true;
        }
        for (key, definition) in Self::entries(associations, "fileNames") {
            let mut classes = Vec::new();
            let name = selector_escape(&parent_folder(&key.to_lowercase(), &mut classes));
            classes.push("name-file-icon".to_string());
            classes.push("ext-file-icon".to_string());
            classes.push("file-icon".to_string());
            let selector = Selector::new(theme, false, classes, NameTest::Is(name));
            self.add(selector, &definition);
            self.has_file_icons = true;
            self.has_specific_file_icons = true;
        }
    }
}

impl FileIconTheme {
    /// Loads a `contributes.iconThemes` entry of the extension in
    /// `extension_dir`.
    pub fn load(extension_dir: &Path, contribution: &Value) -> Result<Self, ThemeError> {
        let text = |key: &str| {
            contribution
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        };
        let path = text("path").ok_or_else(|| {
            invalid(
                extension_dir,
                "icon theme contribution without a string `path`",
            )
        })?;
        let id = text("id").ok_or_else(|| {
            invalid(
                extension_dir,
                "icon theme contribution without a string `id`",
            )
        })?;
        let label = text("label")
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path))
            .to_string();
        let file = resolve(extension_dir, Path::new(""), path)?;
        let bytes = read(extension_dir, &file)?;
        let document: Json = parse_jsonc_to(&String::from_utf8_lossy(&bytes)).map_err(|error| {
            ThemeError::Syntax {
                path: file.clone(),
                message: format!("not valid JSON: {error}"),
            }
        })?;
        if !matches!(document, Json::Object(_)) {
            return Err(invalid(&file, "not an object"));
        }
        let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();

        let mut theme = FileIconTheme {
            id: id.to_string(),
            label,
            has_file_icons: false,
            has_folder_icons: false,
            hides_explorer_arrows: document
                .get("hidesExplorerArrows")
                .is_some_and(Json::truthy),
            show_language_mode_icons: false,
            fonts: Vec::new(),
            diagnostics: Vec::new(),
            rules: Vec::new(),
            index: HashMap::new(),
            covered_languages: BTreeSet::new(),
            uses_current_color: document.get("usesCurrentColor").is_some_and(Json::truthy),
        };
        let Some(definitions) = document
            .get("iconDefinitions")
            .filter(|value| value.truthy())
        else {
            return Ok(theme);
        };

        let mut collected = Collected::default();
        collected.collect(Some(&document), None);
        collected.collect(document.get("light"), Some(Appearance::Light));
        collected.collect(
            document.get("highContrast"),
            Some(Appearance::HighContrastDark),
        );
        collected.collect(
            document.get("highContrast"),
            Some(Appearance::HighContrastLight),
        );
        theme.has_file_icons = collected.has_file_icons;
        theme.has_folder_icons = collected.has_folder_icons;
        if let Some(fatal) = collected.fatal {
            return Err(invalid(&file, fatal));
        }
        if !theme.has_file_icons && !theme.has_folder_icons {
            return Ok(theme);
        }
        let show = document.get("showLanguageModeIcons");
        theme.show_language_mode_icons = show == Some(&Json::Bool(true))
            || (collected.has_specific_file_icons && show != Some(&Json::Bool(false)));
        theme.covered_languages = collected.covered_languages;

        let mut font_sizes: HashMap<String, String> = HashMap::new();
        if let Some(Json::Array(fonts)) = document.get("fonts") {
            let first = fonts.first().ok_or_else(|| {
                invalid(&file, "`fonts` is empty (VS Code fails to load this theme)")
            })?;
            let default_size = normalize_font_size(first.get("size"), &file)?
                .unwrap_or_else(|| "150%".to_string());
            for font in fonts {
                let Some(Json::Array(sources)) = font.get("src") else {
                    return Err(invalid(
                        &file,
                        "a font without a `src` array (VS Code fails to load this theme)",
                    ));
                };
                let sources = sources
                    .iter()
                    .map(|source| {
                        let path = string(
                            source.get("path").unwrap_or(&Json::Null),
                            "a font `path`",
                            &file,
                        )?;
                        let format = string(
                            source.get("format").unwrap_or(&Json::Null),
                            "a font `format`",
                            &file,
                        )?;
                        Ok(FontSource {
                            path: resolve(extension_dir, &dir, path)?,
                            format: format.to_string(),
                        })
                    })
                    .collect::<Result<Vec<_>, ThemeError>>()?;
                let field = |key: &str| {
                    string(
                        font.get(key).unwrap_or(&Json::Null),
                        &format!("a font `{key}`"),
                        &file,
                    )
                };
                let id = field("id")?.to_string();
                let weight = css::ident_value(field("weight")?);
                let style = css::ident_value(field("style")?);
                if let Some(size) = normalize_font_size(font.get("size"), &file)? {
                    if size != default_size {
                        font_sizes.insert(id.clone(), size);
                    }
                }
                // CSS reads `font-family: 'id'` as rules name the font.
                let id = css::string_value(&id).unwrap_or_else(|| {
                    theme
                        .diagnostics
                        .push(format!("font id `{id}` breaks VS Code's style sheet"));
                    id
                });
                theme.fonts.push(IconFont {
                    id,
                    weight,
                    style,
                    sources,
                });
            }
            let kinds = ["file-icon", "folder-icon", "rootfolder-icon"];
            theme.rules.push(Rule {
                selectors: kinds
                    .iter()
                    .map(|kind| Selector::plain(vec![kind.to_string()]))
                    .collect(),
                declarations: Declarations {
                    font_family: Some(theme.fonts[0].id.clone()),
                    font_size: Some(css::size_value(&default_size)),
                    ..Declarations::default()
                },
            });
        }

        // Rules come out in the order JavaScript iterates the object keyed
        // by definition id.
        let mut by_definition = collected.by_definition;
        by_definition.sort_by_key(|(key, _)| match array_index(key) {
            Some(index) => (0, index),
            None => (1, 0),
        });
        for (key, selectors) in by_definition {
            let definition = match definitions {
                Json::Object(object) => object.get(&key),
                Json::Array(items) => array_index(&key).and_then(|index| items.get(index as usize)),
                _ => None,
            };
            let Some(definition) = definition.filter(|value| value.truthy()) else {
                continue;
            };
            let property = |name: &str| definition.get(name).filter(|value| value.truthy());
            let declarations = if let Some(icon_path) = property("iconPath") {
                let path = resolve(
                    extension_dir,
                    &dir,
                    string(icon_path, "an `iconPath`", &file)?,
                )?;
                if theme.uses_current_color {
                    Declarations {
                        content: Some(Content::EmQuad),
                        background: Some(None),
                        mask: Some(path),
                        ..Declarations::default()
                    }
                } else {
                    Declarations {
                        content: Some(Content::EmQuad),
                        background: Some(Some(path)),
                        ..Declarations::default()
                    }
                }
            } else if property("fontCharacter").is_some() || property("fontColor").is_some() {
                let mut declarations = Declarations::default();
                if let Some(color) = property("fontColor") {
                    declarations.color = font_color(string(color, "a `fontColor`", &file)?);
                }
                if let Some(character) = property("fontCharacter") {
                    let character = string(character, "a `fontCharacter`", &file)?;
                    declarations.content = css::string_value(character).map(Content::Text);
                    if declarations.content.is_none() {
                        theme.diagnostics.push(format!(
                            "icon `{key}`: `fontCharacter` breaks VS Code's style sheet (later icons differ there); not drawn here"
                        ));
                    }
                }
                let font_id = definition.get("fontId");
                let size = match definition.get("fontSize") {
                    Some(size) if *size != Json::Null => Some(size.clone()),
                    _ => font_id
                        .filter(|id| id.truthy())
                        .and_then(Json::as_str)
                        .and_then(|id| font_sizes.get(id))
                        .map(|size| Json::String(size.clone())),
                };
                if let Some(size) = size.filter(Json::truthy) {
                    let size = string(&size, "a `fontSize`", &file)?;
                    if is_font_size(size) {
                        declarations.font_size = Some(css::size_value(size));
                    }
                }
                if let Some(font_id) = font_id.filter(|id| id.truthy()) {
                    declarations.font_family =
                        css::string_value(string(font_id, "a `fontId`", &file)?);
                }
                if theme.show_language_mode_icons {
                    declarations.background = Some(None);
                }
                declarations
            } else {
                continue;
            };
            theme.rules.push(Rule {
                selectors,
                declarations,
            });
        }
        theme.index_rules();
        Ok(theme)
    }

    fn index_rules(&mut self) {
        let mut index: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (rule, entry) in self.rules.iter().enumerate() {
            for (selector, value) in entry.selectors.iter().enumerate() {
                index
                    .entry(value.anchor())
                    .or_default()
                    .push((rule, selector));
            }
        }
        self.index = index;
    }

    /// The rules VS Code adds, after the theme's, for a language with its
    /// own icon that the theme does not cover.
    fn language_rules(&self, query: &IconQuery) -> Vec<Rule> {
        let (Kind::File, Some(language), Some(icon)) =
            (query.kind, query.language, query.language_icon)
        else {
            return Vec::new();
        };
        // `coveredLanguages[languageId]` is also truthy for inherited
        // object properties.
        let covered =
            self.covered_languages.contains(language) || PROTOTYPE_PROPERTIES.contains(&language);
        if !self.show_language_mode_icons || covered {
            return Vec::new();
        }
        let classes = vec![
            format!("{}-lang-file-icon", selector_escape(language)),
            "file-icon".to_string(),
        ];
        [(None, &icon.dark), (Some(Appearance::Light), &icon.light)]
            .into_iter()
            .map(|(theme, path)| Rule {
                selectors: vec![Selector::new(theme, false, classes.clone(), NameTest::None)],
                declarations: if self.uses_current_color {
                    Declarations {
                        content: Some(Content::EmQuad),
                        background: Some(None),
                        mask: Some(path.clone()),
                        ..Declarations::default()
                    }
                } else {
                    Declarations {
                        content: Some(Content::EmQuad),
                        background: Some(Some(path.clone())),
                        ..Declarations::default()
                    }
                },
            })
            .collect()
    }

    /// The icon of an item under a color theme of `appearance`, or `None`
    /// where VS Code draws none.
    pub fn icon(&self, query: &IconQuery, appearance: Appearance) -> Option<FileIcon> {
        let item = query.item();
        let extra = self.language_rules(query);
        // The matching selectors, found through the index, by rule.
        let mut matched: Vec<(usize, usize)> = Vec::new();
        for anchor in item.anchors() {
            for &(rule, selector) in self.index.get(&anchor).into_iter().flatten() {
                if let Some(specificity) =
                    self.rules[rule].selectors[selector].matches(&item, appearance)
                {
                    matched.push((rule, specificity));
                }
            }
        }
        for (offset, rule) in extra.iter().enumerate() {
            if let Some(specificity) = rule
                .selectors
                .iter()
                .filter_map(|s| s.matches(&item, appearance))
                .max()
            {
                matched.push((self.rules.len() + offset, specificity));
            }
        }

        // Per property, the declaration of the most specific matching
        // selector, the later rule on a tie.
        type Winner<'a, T> = Option<((usize, usize), &'a T)>;
        fn offer<'a, T>(winner: &mut Winner<'a, T>, rank: (usize, usize), value: &'a Option<T>) {
            if let Some(value) = value {
                if winner.is_none_or(|(best, _)| rank >= best) {
                    *winner = Some((rank, value));
                }
            }
        }
        let mut content: Winner<Content> = None;
        let mut color: Winner<Color> = None;
        let mut font_size: Winner<String> = None;
        let mut font_family: Winner<String> = None;
        let mut background: Winner<Option<PathBuf>> = None;
        let mut mask: Winner<PathBuf> = None;
        for (order, specificity) in matched {
            let rule = self
                .rules
                .get(order)
                .unwrap_or_else(|| &extra[order - self.rules.len()]);
            let rank = (specificity, order);
            let declarations = &rule.declarations;
            offer(&mut content, rank, &declarations.content);
            offer(&mut color, rank, &declarations.color);
            offer(&mut font_size, rank, &declarations.font_size);
            offer(&mut font_family, rank, &declarations.font_family);
            offer(&mut background, rank, &declarations.background);
            offer(&mut mask, rank, &declarations.mask);
        }

        // No `content`, no `::before`: nothing is drawn.
        let (_, content) = content?;
        let image = match (mask, background) {
            (Some((_, path)), _) => Some(IconImage {
                path: path.clone(),
                mask: true,
            }),
            (None, Some((_, Some(path)))) => Some(IconImage {
                path: path.clone(),
                mask: false,
            }),
            _ => None,
        };
        Some(FileIcon {
            glyph: match content {
                Content::Text(text) => Some(text.clone()),
                Content::EmQuad => None,
            },
            font_id: font_family.map(|(_, family)| family.clone()),
            font_size: font_size.map(|(_, size)| size.clone()),
            color: color.map(|(_, color)| *color),
            image,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_theme::Appearance;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Extension(PathBuf);

    impl Extension {
        fn new(files: &[(&str, &str)]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-file-icons-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            for (name, content) in files {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn load(&self, path: &str) -> Result<FileIconTheme, ThemeError> {
            FileIconTheme::load(&self.0, &serde_json::json!({ "id": "test", "path": path }))
        }
    }

    impl Drop for Extension {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn theme(json: &str) -> FileIconTheme {
        Extension::new(&[("icons/theme.json", json)])
            .load("./icons/theme.json")
            .unwrap()
    }

    /// The image an icon shows, as the file name under `icons/`.
    fn image(icon: Option<FileIcon>) -> Option<String> {
        let image = icon?.image?;
        assert!(image.path.starts_with("icons"), "{:?}", image.path);
        Some(image.path.file_name()?.to_string_lossy().into_owned())
    }

    const THEME: &str = r#"{
        "iconDefinitions": {
            "_file": { "iconPath": "./file.svg" },
            "_folder": { "iconPath": "./folder.svg" },
            "_folder_open": { "iconPath": "./folder-open.svg" },
            "_ts": { "iconPath": "./ts.svg" },
            "_dts": { "iconPath": "./dts.svg" },
            "_lang_ts": { "iconPath": "./lang-ts.svg" },
            "_json": { "iconPath": "./json.svg" },
            "_pkg": { "iconPath": "./pkg.svg" },
            "_setup": { "iconPath": "./setup.svg" },
            "_src": { "iconPath": "./src.svg" },
            "_src_open": { "iconPath": "./src-open.svg" },
            "_light_file": { "iconPath": "./file-light.svg" }
        },
        "file": "_file",
        "folder": "_folder",
        "folderExpanded": "_folder_open",
        "fileExtensions": { "ts": "_ts", "d.ts": "_dts" },
        "fileNames": { "package.json": "_pkg", "tests/setup.ts": "_setup" },
        "folderNames": { "src": "_src" },
        "folderNamesExpanded": { "src": "_src_open" },
        "languageIds": { "typescript": "_lang_ts", "json": "_json" },
        "light": { "file": "_light_file" }
    }"#;

    #[test]
    fn the_most_specific_association_wins_as_in_vscodes_css() {
        let theme = theme(THEME);
        let dark = Appearance::Dark;
        let file = |name: &str, language: Option<&str>| {
            let mut query = IconQuery::file(name);
            if let Some(language) = language {
                query = query.language(language);
            }
            image(theme.icon(&query, dark))
        };
        assert_eq!(file("readme", None).as_deref(), Some("file.svg"));
        // An extension beats a language, a longer extension a shorter one,
        // a file name everything.
        assert_eq!(
            file("main.ts", Some("typescript")).as_deref(),
            Some("ts.svg")
        );
        assert_eq!(
            file("lib.d.ts", Some("typescript")).as_deref(),
            Some("dts.svg")
        );
        assert_eq!(
            file("x.unknown", Some("typescript")).as_deref(),
            Some("lang-ts.svg")
        );
        assert_eq!(
            file("package.json", Some("json")).as_deref(),
            Some("pkg.svg")
        );
        // Names compare in lower case.
        assert_eq!(file("Package.JSON", None).as_deref(), Some("pkg.svg"));
        // `json` also covers `jsonc`.
        assert_eq!(file("x.jsonc", Some("jsonc")).as_deref(), Some("json.svg"));
        // Past 255 characters VS Code stops listing extensions.
        let long = format!("{}.ts", "a".repeat(300));
        assert_eq!(file(&long, None).as_deref(), Some("file.svg"));
    }

    #[test]
    fn a_parent_folder_narrows_a_file_name() {
        let theme = theme(THEME);
        let in_tests = IconQuery::file("setup.ts").in_folder("Tests");
        assert_eq!(
            image(theme.icon(&in_tests, Appearance::Dark)).as_deref(),
            Some("setup.svg")
        );
        let elsewhere = IconQuery::file("setup.ts").in_folder("src");
        assert_eq!(
            image(theme.icon(&elsewhere, Appearance::Dark)).as_deref(),
            Some("ts.svg")
        );
    }

    #[test]
    fn folders_expanded_or_not_and_root_folders() {
        let theme = theme(THEME);
        let dark = Appearance::Dark;
        let icon = |query: IconQuery| image(theme.icon(&query, dark));
        assert_eq!(icon(IconQuery::folder("src")).as_deref(), Some("src.svg"));
        assert_eq!(
            icon(IconQuery::folder("src").expanded()).as_deref(),
            Some("src-open.svg")
        );
        assert_eq!(
            icon(IconQuery::folder("lib")).as_deref(),
            Some("folder.svg")
        );
        assert_eq!(
            icon(IconQuery::folder("lib").expanded()).as_deref(),
            Some("folder-open.svg")
        );
        // `rootFolder` defaults to `folder`; `folderNames` are not for roots.
        assert_eq!(
            icon(IconQuery::root_folder("src")).as_deref(),
            Some("folder.svg")
        );
        assert_eq!(
            icon(IconQuery::root_folder("src").expanded()).as_deref(),
            Some("folder-open.svg")
        );
    }

    #[test]
    fn a_named_folder_without_an_expanded_icon_opens_as_any_folder() {
        // `folderExpanded` (6 classes) outranks `folderNames` (3) once the
        // folder is expanded.
        let theme = theme(
            r#"{ "iconDefinitions": { "a": { "iconPath": "./open.svg" }, "b": { "iconPath": "./src.svg" } },
                 "folderExpanded": "a", "folderNames": { "src": "b" } }"#,
        );
        let expanded = IconQuery::folder("src").expanded();
        assert_eq!(
            image(theme.icon(&expanded, Appearance::Dark)).as_deref(),
            Some("open.svg")
        );
    }

    #[test]
    fn variants_add_a_class_and_ties_go_to_the_later_rule() {
        let theme = theme(THEME);
        let readme = IconQuery::file("readme");
        assert_eq!(
            image(theme.icon(&readme, Appearance::Light)).as_deref(),
            Some("file-light.svg")
        );
        assert_eq!(
            image(theme.icon(&readme, Appearance::HighContrastLight)).as_deref(),
            Some("file.svg")
        );
        // `.vs .file-icon` and `.typescript-lang-file-icon.file-icon` tie;
        // the light rule comes later in the style sheet, so it wins.
        let typescript = IconQuery::file("x.unknown").language("typescript");
        assert_eq!(
            image(theme.icon(&typescript, Appearance::Light)).as_deref(),
            Some("file-light.svg")
        );
    }

    #[test]
    fn rule_order_follows_javascript_key_order() {
        // An integer-like definition id is emitted first, so this time the
        // language rule is the later one of the tie.
        let theme = theme(
            r#"{ "iconDefinitions": { "z": { "iconPath": "./lang.svg" }, "1": { "iconPath": "./light.svg" } },
                 "languageIds": { "typescript": "z" }, "light": { "file": "1" } }"#,
        );
        let typescript = IconQuery::file("x.unknown").language("typescript");
        assert_eq!(
            image(theme.icon(&typescript, Appearance::Light)).as_deref(),
            Some("lang.svg")
        );
    }

    #[test]
    fn high_contrast_applies_to_both_high_contrast_themes() {
        let theme = theme(
            r#"{ "iconDefinitions": { "a": { "iconPath": "./a.svg" }, "hc": { "iconPath": "./hc.svg" } },
                 "file": "a", "highContrast": { "file": "hc" } }"#,
        );
        let readme = IconQuery::file("readme");
        for (appearance, expected) in [
            (Appearance::Dark, "a.svg"),
            (Appearance::Light, "a.svg"),
            (Appearance::HighContrastDark, "hc.svg"),
            (Appearance::HighContrastLight, "hc.svg"),
        ] {
            assert_eq!(
                image(theme.icon(&readme, appearance)).as_deref(),
                Some(expected),
                "{appearance:?}"
            );
        }
    }

    #[test]
    fn font_glyphs_with_their_font_color_and_size() {
        let theme = theme(
            r##"{
                "fonts": [
                    { "id": "seti", "src": [{ "path": "./seti.woff", "format": "woff" }], "weight": "normal", "style": "normal", "size": "13px" },
                    { "id": "big", "src": [{ "path": "./big.woff", "format": "woff" }], "weight": "bold", "style": "normal", "size": "26px" }
                ],
                "iconDefinitions": {
                    "_default": { "fontCharacter": "\\E001", "fontColor": "#abc" },
                    "_big": { "fontCharacter": "\\E002", "fontId": "big" },
                    "_sized": { "fontCharacter": "x", "fontSize": "120%", "fontColor": "#12345" }
                },
                "file": "_default",
                "fileExtensions": { "big": "_big", "sized": "_sized" }
            }"##,
        );
        assert_eq!(theme.fonts.len(), 2);
        assert_eq!(theme.fonts[0].id, "seti");
        assert_eq!(
            theme.fonts[0].sources[0].path,
            PathBuf::from("icons/seti.woff")
        );
        assert_eq!(theme.fonts[1].weight, "bold");

        let icon = |name: &str| {
            theme
                .icon(&IconQuery::file(name), Appearance::Dark)
                .unwrap()
        };
        let default = icon("readme");
        assert_eq!(default.glyph.as_deref(), Some("\u{e001}"));
        assert_eq!(
            default.color.map(|c| c.to_string()).as_deref(),
            Some("#aabbcc")
        );
        // The first font is the default, 13px as a relative size.
        assert_eq!(default.font_id.as_deref(), Some("seti"));
        assert_eq!(default.font_size.as_deref(), Some("100%"));
        assert_eq!(default.image, None);

        let big = icon("a.big");
        assert_eq!(big.glyph.as_deref(), Some("\u{e002}"));
        assert_eq!(big.font_id.as_deref(), Some("big"));
        assert_eq!(big.font_size.as_deref(), Some("200%"));
        // Not set by this definition: the color still cascades from `file`.
        assert_eq!(big.color.map(|c| c.to_string()).as_deref(), Some("#aabbcc"));

        // `#12345` passes VS Code's check but is no CSS color: ignored.
        let sized = icon("a.sized");
        assert_eq!(sized.font_size.as_deref(), Some("120%"));
        assert_eq!(
            sized.color.map(|c| c.to_string()).as_deref(),
            Some("#aabbcc")
        );
    }

    #[test]
    fn language_icons_fill_in_when_the_theme_has_specific_icons() {
        let language_icon = LanguageIcon {
            light: PathBuf::from("/langs/py-light.svg"),
            dark: PathBuf::from("/langs/py-dark.svg"),
        };
        let with_specific = theme(
            r#"{ "iconDefinitions": { "f": { "fontCharacter": "f" }, "ts": { "iconPath": "./ts.svg" } },
                 "file": "f", "fileExtensions": { "ts": "ts" } }"#,
        );
        assert!(with_specific.show_language_mode_icons);
        let python = IconQuery::file("main.py")
            .language("python")
            .language_icon(&language_icon);
        let dark = with_specific.icon(&python, Appearance::Dark).unwrap();
        assert_eq!(
            dark.image.unwrap().path,
            PathBuf::from("/langs/py-dark.svg")
        );
        // The glyph rule unsets the image, but the language rule is more
        // specific.
        assert_eq!(dark.glyph, None);
        let light = with_specific.icon(&python, Appearance::Light).unwrap();
        assert_eq!(
            light.image.unwrap().path,
            PathBuf::from("/langs/py-light.svg")
        );

        let plain =
            theme(r#"{ "iconDefinitions": { "f": { "fontCharacter": "f" } }, "file": "f" }"#);
        assert!(!plain.show_language_mode_icons);
        let icon = plain.icon(&python, Appearance::Dark).unwrap();
        assert_eq!((icon.glyph.as_deref(), icon.image), (Some("f"), None));

        let covered = theme(
            r#"{ "iconDefinitions": { "p": { "iconPath": "./p.svg" } }, "languageIds": { "python": "p" } }"#,
        );
        assert_eq!(
            image(covered.icon(&python, Appearance::Dark)).as_deref(),
            Some("p.svg")
        );
    }

    #[test]
    fn uses_current_color_makes_images_masks() {
        let theme = theme(
            r#"{ "usesCurrentColor": true, "iconDefinitions": { "a": { "iconPath": "./a.svg" } }, "file": "a" }"#,
        );
        let icon = theme.icon(&IconQuery::file("x"), Appearance::Dark).unwrap();
        assert!(icon.image.unwrap().mask);
    }

    #[test]
    fn no_association_no_icon() {
        let theme = theme(
            r#"{ "iconDefinitions": { "a": { "iconPath": "./a.svg" } }, "fileExtensions": { "ts": "a" } }"#,
        );
        assert!(theme.has_file_icons && !theme.has_folder_icons);
        assert_eq!(
            theme.icon(&IconQuery::file("readme"), Appearance::Dark),
            None
        );
        // An association to a missing definition draws nothing either.
        let missing = self::theme(r#"{ "iconDefinitions": {}, "file": "nope" }"#);
        assert!(missing.has_file_icons);
        assert_eq!(
            missing.icon(&IconQuery::file("readme"), Appearance::Dark),
            None
        );
    }

    #[test]
    fn contribution_and_document_checks() {
        let extension = Extension::new(&[
            ("t.json", r#"{ "hidesExplorerArrows": true }"#),
            ("list.json", "[]"),
            (
                "escape.json",
                r#"{ "iconDefinitions": { "a": { "iconPath": "../../x.svg" } }, "file": "a" }"#,
            ),
            (
                "fonts.json",
                r#"{ "fonts": [], "iconDefinitions": { "a": { "fontCharacter": "a" } }, "file": "a" }"#,
            ),
            (
                "weight.json",
                r#"{ "fonts": [{ "id": "f", "src": [], "style": "normal" }], "iconDefinitions": { "a": { "fontCharacter": "a" } }, "file": "a" }"#,
            ),
        ]);
        let theme = extension.load("./t.json").unwrap();
        assert!(theme.hides_explorer_arrows);
        assert!(!theme.has_file_icons && !theme.has_folder_icons);
        assert_eq!(theme.label, "t.json");
        assert!(extension
            .load("./list.json")
            .unwrap_err()
            .to_string()
            .contains("object"));
        assert!(matches!(
            extension.load("./escape.json"),
            Err(ThemeError::OutsideExtension(_))
        ));
        // VS Code fails on these too (`fonts[0].size`, `weight.replaceAll`).
        assert!(extension.load("./fonts.json").is_err());
        assert!(extension.load("./weight.json").is_err());
        let no_id = FileIconTheme::load(&extension.0, &serde_json::json!({ "path": "./t.json" }));
        assert!(no_id.unwrap_err().to_string().contains("id"));
    }

    fn one(theme: &FileIconTheme, query: IconQuery, appearance: Appearance) -> Option<String> {
        image(theme.icon(&query, appearance))
    }

    #[test]
    fn an_extension_needs_the_dot_before_it() {
        let theme = theme(
            r#"{ "iconDefinitions": { "ts": { "iconPath": "./ts.svg" }, "f": { "iconPath": "./f.svg" } },
                              "file": "f", "fileExtensions": { "ts": "ts" } }"#,
        );
        assert_eq!(
            one(&theme, IconQuery::file("x.dts"), Appearance::Dark).as_deref(),
            Some("f.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::file("ts"), Appearance::Dark).as_deref(),
            Some("f.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::file("a.ts"), Appearance::Dark).as_deref(),
            Some("ts.svg")
        );
    }

    #[test]
    fn the_255_limit_counts_utf16_units() {
        let theme = theme(
            r#"{ "iconDefinitions": { "ts": { "iconPath": "./ts.svg" }, "f": { "iconPath": "./f.svg" } },
                              "file": "f", "fileExtensions": { "ts": "ts" } }"#,
        );
        // 133 UTF-16 units, 263 UTF-8 bytes: still has its extensions.
        let accented = format!("{}.ts", "é".repeat(130));
        assert_eq!(
            one(&theme, IconQuery::file(&accented), Appearance::Dark).as_deref(),
            Some("ts.svg")
        );
        // 126 emoji are 252 units: 255 with `.ts`; one more is over.
        let at_limit = format!("{}.ts", "😀".repeat(126));
        assert_eq!(
            one(&theme, IconQuery::file(&at_limit), Appearance::Dark).as_deref(),
            Some("ts.svg")
        );
        let over = format!("{}.ts", "😀".repeat(127));
        assert_eq!(
            one(&theme, IconQuery::file(&over), Appearance::Dark).as_deref(),
            Some("f.svg")
        );
    }

    #[test]
    fn only_javascript_whitespace_is_escaped() {
        // `a b` is written `a/b`; U+0085 is no `\s` in JavaScript.
        let theme = theme(
            r#"{ "iconDefinitions": { "n": { "iconPath": "./n.svg" } }, "fileNames": { "a b": "n" } }"#,
        );
        assert_eq!(
            one(&theme, IconQuery::file("a\tb"), Appearance::Dark).as_deref(),
            Some("n.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::file("a\u{feff}b"), Appearance::Dark).as_deref(),
            Some("n.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::file("a\u{85}b"), Appearance::Dark),
            None
        );
    }

    #[test]
    fn expanded_rules_weigh_four_classes() {
        // `.vs .show-file-icons .p-name-dir-icon.src-name-folder-icon.folder-icon`
        // (5) loses to `.show-file-icons <expanded> .folder-icon` (6).
        let theme = theme(
            r#"{ "iconDefinitions": { "open": { "iconPath": "./open.svg" }, "src": { "iconPath": "./src.svg" } },
                 "folderExpanded": "open", "light": { "folderNames": { "p/src": "src" } } }"#,
        );
        let query = IconQuery::folder("src").in_folder("p").expanded();
        assert_eq!(
            one(&theme, query, Appearance::Light).as_deref(),
            Some("open.svg")
        );
    }

    #[test]
    fn a_more_specific_glyph_unsets_a_language_icon() {
        let python_icon = LanguageIcon {
            light: PathBuf::from("/py.svg"),
            dark: PathBuf::from("/py.svg"),
        };
        let theme = theme(
            r#"{ "iconDefinitions": { "g": { "fontCharacter": "g" } }, "fileExtensions": { "py": "g" } }"#,
        );
        let query = IconQuery::file("a.py")
            .language("python")
            .language_icon(&python_icon);
        let icon = theme.icon(&query, Appearance::Dark).unwrap();
        // `background-image: unset` (4 classes) beats the language rule (3).
        assert_eq!((icon.glyph.as_deref(), icon.image), (Some("g"), None));
    }

    #[test]
    fn show_language_mode_icons_takes_only_true() {
        let python_icon = LanguageIcon {
            light: PathBuf::from("/py.svg"),
            dark: PathBuf::from("/py.svg"),
        };
        let query = IconQuery::file("a.py")
            .language("python")
            .language_icon(&python_icon);
        let one_not_true = theme(
            r#"{ "showLanguageModeIcons": 1, "iconDefinitions": { "f": { "fontCharacter": "f" } }, "file": "f" }"#,
        );
        assert!(!one_not_true.show_language_mode_icons);
        let forced = theme(
            r#"{ "showLanguageModeIcons": true, "iconDefinitions": { "f": { "fontCharacter": "f" } }, "file": "f" }"#,
        );
        assert_eq!(
            forced
                .icon(&query, Appearance::Dark)
                .unwrap()
                .image
                .unwrap()
                .path,
            PathBuf::from("/py.svg")
        );
    }

    #[test]
    fn pixel_sizes_round_like_math_round() {
        let theme = theme(
            r#"{ "fonts": [{ "id": "f", "src": [{ "path": "./f.woff", "format": "woff" }], "weight": "normal", "style": "normal", "size": "1px" }],
                 "iconDefinitions": { "a": { "fontCharacter": "a" } }, "file": "a" }"#,
        );
        // 1 / 13 = 7.69%: rounds to 8, not 7.
        let icon = theme.icon(&IconQuery::file("x"), Appearance::Dark).unwrap();
        assert_eq!(icon.font_size.as_deref(), Some("8%"));
    }

    #[test]
    fn definition_ids_are_any_value_javascript_turns_into_a_key() {
        let theme = theme(
            r#"{ "iconDefinitions": { "1.5": { "iconPath": "./a.svg" }, "5": { "iconPath": "./b.svg" }, "x,y": { "iconPath": "./c.svg" } },
                 "file": 1.5, "folder": 5, "rootFolder": ["x", "y"] }"#,
        );
        assert_eq!(
            one(&theme, IconQuery::file("f"), Appearance::Dark).as_deref(),
            Some("a.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::folder("d"), Appearance::Dark).as_deref(),
            Some("b.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::root_folder("r"), Appearance::Dark).as_deref(),
            Some("c.svg")
        );
    }

    #[test]
    fn object_property_names_break_vscode_too() {
        let extension = Extension::new(&[
            (
                "id.json",
                r#"{ "iconDefinitions": { "toString": { "iconPath": "./a.svg" } }, "file": "toString" }"#,
            ),
            (
                "lang.json",
                r#"{ "iconDefinitions": { "g": { "fontCharacter": "g" } }, "fileExtensions": { "x": "g" } }"#,
            ),
        ]);
        assert!(extension
            .load("./id.json")
            .unwrap_err()
            .to_string()
            .contains("toString"));
        // `coveredLanguages.constructor` is truthy: no language icon rule.
        let theme = extension.load("./lang.json").unwrap();
        let icon = LanguageIcon {
            light: PathBuf::from("/c.svg"),
            dark: PathBuf::from("/c.svg"),
        };
        let query = IconQuery::file("a.y")
            .language("constructor")
            .language_icon(&icon);
        assert_eq!(theme.icon(&query, Appearance::Dark), None);
    }

    #[test]
    fn a_string_association_map_is_walked_character_by_character() {
        // `for (key in "ab")` gives "0" → "a" and "1" → "b": extensions `0`
        // and `1`, which also make the theme's icons specific.
        let theme = theme(
            r#"{ "iconDefinitions": { "a": { "iconPath": "./a.svg" }, "b": { "iconPath": "./b.svg" } }, "fileExtensions": "ab" }"#,
        );
        assert!(theme.show_language_mode_icons && theme.has_file_icons);
        assert_eq!(
            one(&theme, IconQuery::file("x.0"), Appearance::Dark).as_deref(),
            Some("a.svg")
        );
        assert_eq!(
            one(&theme, IconQuery::file("x.1"), Appearance::Dark).as_deref(),
            Some("b.svg")
        );
    }

    #[test]
    fn font_ids_are_the_families_rules_name() {
        let theme = theme(
            r#"{ "fonts": [{ "id": "it's", "src": [{ "path": "./f.woff", "format": "woff" }], "weight": "normal", "style": "normal" }],
                 "iconDefinitions": { "a": { "fontCharacter": "a", "fontId": "it's" } }, "file": "a" }"#,
        );
        let icon = theme.icon(&IconQuery::file("x"), Appearance::Dark).unwrap();
        assert_eq!(icon.font_id.as_deref(), Some(theme.fonts[0].id.as_str()));
    }

    #[test]
    fn long_dotted_keys_cost_their_length_only() {
        // One key of 200,000 dots: VS Code writes a class per suffix
        // (gigabytes); here it is one string, and it can never match.
        let key = ".a".repeat(200_000);
        let json = format!(
            r#"{{ "iconDefinitions": {{ "a": {{ "iconPath": "./a.svg" }} }}, "fileExtensions": {{ "{key}": "a" }}, "fileNames": {{ "{key}": "a" }} }}"#
        );
        let theme = theme(&json);
        assert!(theme.has_file_icons);
        assert_eq!(
            one(
                &theme,
                IconQuery::file(&format!("x{key}")),
                Appearance::Dark
            ),
            None
        );
    }

    #[test]
    fn many_definitions_load_in_linear_time() {
        let definitions: Vec<String> = (0..100_000)
            .map(|i| format!(r#""d{i}": {{ "iconPath": "./{i}.svg" }}"#))
            .collect();
        let names: Vec<String> = (0..100_000).map(|i| format!(r#""n{i}": "d{i}""#)).collect();
        let json = format!(
            r#"{{ "iconDefinitions": {{ {} }}, "fileNames": {{ {} }} }}"#,
            definitions.join(","),
            names.join(",")
        );
        let started = std::time::Instant::now();
        let theme = theme(&json);
        // Quadratic lookups took minutes at this size.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            one(&theme, IconQuery::file("n99999"), Appearance::Dark).as_deref(),
            Some("99999.svg")
        );
    }
}
