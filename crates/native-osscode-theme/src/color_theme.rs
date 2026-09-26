//! Color themes (`contributes.themes`) loaded as VS Code's `ColorThemeData`
//! loads them: JSON with comments, `include` chains, `tokenColors` inline or
//! from a `.tmTheme`, the old `settings` format, and `"default"` values.

use crate::color::Color;
use crate::paths::resolve;
use crate::textmate::TokenTheme;
use crate::ThemeError;
use native_osscode_manifest::parse_jsonc;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Deepest `include` chain followed; VS Code has no limit, so a cycle would
/// never end there.
const MAX_INCLUDE_DEPTH: usize = 16;

/// Largest theme file read. Real ones are well under a megabyte.
pub const MAX_THEME_FILE: u64 = 16 * 1024 * 1024;

/// Deepest `<array>`/`<dict>` nesting read from a `.tmTheme`; the property
/// list parser recurses once per level. Real ones nest about four deep.
const MAX_PLIST_DEPTH: usize = 64;

/// `uiTheme` of a theme contribution: the base the theme is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    /// `vs`
    Light,
    /// `vs-dark`
    Dark,
    /// `hc-black`
    HighContrastDark,
    /// `hc-light`
    HighContrastLight,
}

/// A color theme as VS Code applies it.
#[derive(Debug, Clone)]
pub struct ColorTheme {
    /// The contribution's `id`, or its `label`.
    pub id: String,
    pub label: String,
    pub ui_theme: UiTheme,
    /// Workbench colors by VS Code color id (`editor.background`).
    pub colors: BTreeMap<String, Color>,
    /// `tokenColors` rules, in order, as written.
    pub token_colors: Vec<Value>,
    /// The rules VS Code gives vscode-textmate: a first rule without scope
    /// made of `editor.foreground`/`editor.background` (or their defaults),
    /// then the rules of `token_colors` that have a scope, then VS Code's
    /// `token.*-token` rules unless the theme styles `token.info-token`.
    pub token_theme: TokenTheme,
    pub semantic_highlighting: bool,
    /// `semanticTokenColors` by selector, as written.
    pub semantic_token_colors: BTreeMap<String, Value>,
    /// Problems VS Code tolerates (e.g. an unparseable color, shown red).
    pub diagnostics: Vec<String>,
}

#[derive(Default)]
struct Accumulator {
    colors: BTreeMap<String, Color>,
    rules: Vec<Value>,
    semantic_highlighting: bool,
    semantic: BTreeMap<String, Value>,
    diagnostics: Vec<String>,
}

/// themeCompatibility.ts: global settings of a TextMate theme (a rule
/// without `scope`) → the workbench colors they stand for.
fn setting_color_ids(setting: &str) -> &'static [&'static str] {
    match setting {
        "background" => &["editor.background"],
        "foreground" => &["editor.foreground"],
        "selection" => &["editor.selectionBackground"],
        "inactiveSelection" => &["editor.inactiveSelectionBackground"],
        "selectionHighlightColor" => &["editor.selectionHighlightBackground"],
        "findMatchHighlight" => &[
            "editor.findMatchHighlightBackground",
            "peekViewResult.matchHighlightBackground",
        ],
        "currentFindMatchHighlight" => &["editor.findMatchBackground"],
        "hoverHighlight" => &["editor.hoverHighlightBackground"],
        "wordHighlight" => &["editor.wordHighlightBackground"],
        "wordHighlightStrong" => &["editor.wordHighlightStrongBackground"],
        "findRangeHighlight" => &["editor.findRangeHighlightBackground"],
        "referenceHighlight" => &["peekViewEditor.matchHighlightBackground"],
        "lineHighlight" => &["editor.lineHighlightBackground"],
        "rangeHighlight" => &["editor.rangeHighlightBackground"],
        "caret" => &["editorCursor.foreground"],
        "invisibles" => &["editorWhitespace.foreground"],
        "guide" => &["editorIndentGuide.background1"],
        "activeGuide" => &["editorIndentGuide.activeBackground1"],
        "ansiBlack" => &["terminal.ansiBlack"],
        "ansiRed" => &["terminal.ansiRed"],
        "ansiGreen" => &["terminal.ansiGreen"],
        "ansiYellow" => &["terminal.ansiYellow"],
        "ansiBlue" => &["terminal.ansiBlue"],
        "ansiMagenta" => &["terminal.ansiMagenta"],
        "ansiCyan" => &["terminal.ansiCyan"],
        "ansiWhite" => &["terminal.ansiWhite"],
        "ansiBrightBlack" => &["terminal.ansiBrightBlack"],
        "ansiBrightRed" => &["terminal.ansiBrightRed"],
        "ansiBrightGreen" => &["terminal.ansiBrightGreen"],
        "ansiBrightYellow" => &["terminal.ansiBrightYellow"],
        "ansiBrightBlue" => &["terminal.ansiBrightBlue"],
        "ansiBrightMagenta" => &["terminal.ansiBrightMagenta"],
        "ansiBrightCyan" => &["terminal.ansiBrightCyan"],
        "ansiBrightWhite" => &["terminal.ansiBrightWhite"],
        _ => &[],
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

fn color_value(id: &str, value: &str, acc: &mut Accumulator) -> Color {
    Color::from_hex(value).unwrap_or_else(|| {
        acc.diagnostics.push(format!(
            "`{id}`: `{value}` is not a color; VS Code shows it red"
        ));
        Color::RED
    })
}

/// themeCompatibility.ts's `convertSettings`.
fn convert_settings(settings: &[Value], acc: &mut Accumulator) {
    for rule in settings {
        acc.rules.push(rule.clone());
        let has_scope = rule.get("scope").is_some_and(truthy);
        let Some(Value::Object(values)) = rule.get("settings").filter(|_| !has_scope) else {
            continue;
        };
        for (key, value) in values {
            let Some(hex) = value.as_str() else {
                continue;
            };
            let ids = setting_color_ids(key);
            if ids.is_empty() {
                continue;
            }
            let color = color_value(key, hex, acc);
            for id in ids {
                acc.colors.insert((*id).to_string(), color);
            }
        }
    }
}

fn plist_to_json(value: plist::Value) -> Value {
    match value {
        plist::Value::Dictionary(dictionary) => Value::Object(
            dictionary
                .into_iter()
                .map(|(key, value)| (key, plist_to_json(value)))
                .collect::<Map<String, Value>>(),
        ),
        plist::Value::Array(items) => Value::Array(items.into_iter().map(plist_to_json).collect()),
        plist::Value::Boolean(flag) => Value::Bool(flag),
        plist::Value::String(text) => Value::String(text),
        plist::Value::Integer(integer) => integer
            .as_signed()
            .map(Value::from)
            .or_else(|| integer.as_unsigned().map(Value::from))
            .unwrap_or(Value::Null),
        plist::Value::Real(real) => {
            serde_json::Number::from_f64(real).map_or(Value::Null, Value::Number)
        }
        _ => Value::Null,
    }
}

fn read(root: &Path, relative: &Path) -> Result<Vec<u8>, ThemeError> {
    use std::io::Read;
    let path = root.join(relative);
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(MAX_THEME_FILE + 1).read_to_end(&mut bytes))
        .map_err(|source| ThemeError::Io {
            path: path.clone(),
            source,
        })?;
    if bytes.len() as u64 > MAX_THEME_FILE {
        return Err(invalid(
            relative,
            format!("larger than {MAX_THEME_FILE} bytes"),
        ));
    }
    Ok(bytes)
}

/// How deeply `<array>` and `<dict>` elements nest in an XML property list,
/// skipping comments and CDATA sections.
fn plist_depth(xml: &[u8]) -> usize {
    let (mut depth, mut deepest, mut i) = (0usize, 0, 0);
    let skip_to = |from: usize, end: &[u8]| {
        xml[from..]
            .windows(end.len())
            .position(|window| window == end)
            .map_or(xml.len(), |at| from + at + end.len())
    };
    while i < xml.len() {
        if xml[i] != b'<' {
            i += 1;
        } else if xml[i..].starts_with(b"<!--") {
            i = skip_to(i + 4, b"-->");
        } else if xml[i..].starts_with(b"<![CDATA[") {
            i = skip_to(i + 9, b"]]>");
        } else {
            let close = xml[i..].iter().position(|b| *b == b'>').map(|at| i + at);
            let tag = &xml[i + 1..close.unwrap_or(xml.len())];
            let name_end = tag
                .iter()
                .position(|b| b.is_ascii_whitespace() || *b == b'/')
                .unwrap_or(tag.len());
            let closing = tag.first() == Some(&b'/');
            let name = if closing { &tag[1..] } else { &tag[..name_end] };
            let name = name.trim_ascii();
            if name == b"array" || name == b"dict" {
                if closing {
                    depth = depth.saturating_sub(1);
                } else if tag.last() != Some(&b'/') {
                    depth += 1;
                    deepest = deepest.max(depth);
                }
            }
            i = close.map_or(xml.len(), |close| close + 1);
        }
    }
    deepest
}

fn invalid(path: &Path, message: impl Into<String>) -> ThemeError {
    ThemeError::Invalid {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

/// `_loadSyntaxTokens`: a TextMate theme (XML property list).
fn load_tm_theme(root: &Path, relative: &Path, acc: &mut Accumulator) -> Result<(), ThemeError> {
    let bytes = read(root, relative)?;
    if plist_depth(&bytes) > MAX_PLIST_DEPTH {
        return Err(invalid(
            relative,
            format!("property list nested more than {MAX_PLIST_DEPTH} deep"),
        ));
    }
    // VS Code reads TextMate themes as XML only.
    let value = plist::Value::from_reader_xml(std::io::Cursor::new(bytes)).map_err(|error| {
        ThemeError::Syntax {
            path: relative.to_path_buf(),
            message: format!("not a valid TextMate theme property list: {error}"),
        }
    })?;
    match plist_to_json(value).get("settings") {
        Some(Value::Array(settings)) => {
            convert_settings(settings, acc);
            Ok(())
        }
        _ => Err(invalid(relative, "'settings' is not an array")),
    }
}

/// `_loadColorTheme`.
fn load_file(
    root: &Path,
    relative: &Path,
    acc: &mut Accumulator,
    depth: usize,
) -> Result<(), ThemeError> {
    if depth > MAX_INCLUDE_DEPTH {
        return Err(invalid(
            relative,
            format!("`include` nested more than {MAX_INCLUDE_DEPTH} deep (a cycle?)"),
        ));
    }
    if relative.extension().and_then(|e| e.to_str()) != Some("json") {
        return load_tm_theme(root, relative, acc);
    }
    let bytes = read(root, relative)?;
    let value =
        parse_jsonc(&String::from_utf8_lossy(&bytes)).map_err(|error| ThemeError::Syntax {
            path: relative.to_path_buf(),
            message: format!("not valid JSON: {error}"),
        })?;
    let Value::Object(theme) = value else {
        return Err(invalid(relative, "not an object"));
    };
    let dir = relative.parent().unwrap_or(Path::new(""));
    match theme.get("include") {
        Some(Value::String(include)) if !include.is_empty() => {
            let included = resolve(root, dir, include)?;
            load_file(root, &included, acc, depth + 1)?;
        }
        Some(other) if truthy(other) => acc
            .diagnostics
            .push(format!("`include` is not a path: {other}")),
        _ => {}
    }
    if let Some(Value::Array(settings)) = theme.get("settings") {
        convert_settings(settings, acc);
        return Ok(());
    }
    acc.semantic_highlighting |= theme.get("semanticHighlighting").is_some_and(truthy);
    if let Some(colors) = theme.get("colors").filter(|colors| truthy(colors)) {
        // `typeof [] === 'object'` too: VS Code reads an array's indices
        // as color ids.
        let colors: Vec<(String, &Value)> = match colors {
            Value::Object(colors) => colors.iter().map(|(id, v)| (id.clone(), v)).collect(),
            Value::Array(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => {
                return Err(invalid(
                    relative,
                    "property 'colors' is not of type 'object'",
                ))
            }
        };
        for (id, value) in colors {
            let id = &id;
            match value {
                Value::String(text) if text == "default" => {
                    acc.colors.remove(id.as_str());
                }
                Value::String(text) => {
                    let color = color_value(id, text, acc);
                    acc.colors.insert(id.clone(), color);
                }
                _ => {}
            }
        }
    }
    match theme.get("tokenColors") {
        Some(Value::Array(rules)) => acc.rules.extend(rules.iter().cloned()),
        Some(Value::String(path)) => {
            let path = resolve(root, dir, path)?;
            load_tm_theme(root, &path, acc)?;
        }
        Some(other) if truthy(other) => {
            return Err(invalid(
                relative,
                "property 'tokenColors' should be either an array or a path to a TextMate theme",
            ));
        }
        _ => {}
    }
    if let Some(Value::Object(semantic)) = theme.get("semanticTokenColors") {
        for (selector, style) in semantic {
            acc.semantic.insert(selector.clone(), style.clone());
        }
    }
    Ok(())
}

/// colorThemeData.ts's `tokenColors` getter: the rules VS Code hands to
/// vscode-textmate.
fn vscode_token_rules(
    colors: &BTreeMap<String, Color>,
    ui: UiTheme,
    rules: &[Value],
) -> Vec<Value> {
    // editorColors.ts: the registry defaults of editor.foreground/background.
    let (foreground, background) = match ui {
        UiTheme::Light => ("#333333", "#ffffff"),
        UiTheme::Dark => ("#bbbbbb", "#1e1e1e"),
        UiTheme::HighContrastDark => ("#ffffff", "#000000"),
        // `foreground` in high contrast light.
        UiTheme::HighContrastLight => ("#292929", "#ffffff"),
    };
    let color =
        |id: &str, default: &str| colors.get(id).map_or(default.to_string(), Color::to_string);
    let mut result = vec![serde_json::json!({ "settings": {
        "foreground": color("editor.foreground", foreground),
        "background": color("editor.background", background),
    }})];
    let mut has_default_tokens = false;
    for rule in rules {
        let scope = rule.get("scope");
        if scope.is_some_and(truthy) && rule.get("settings").is_some_and(truthy) {
            has_default_tokens |= scope.and_then(Value::as_str) == Some("token.info-token");
            result.push(rule.clone());
        }
    }
    if !has_default_tokens {
        let defaults: [(&str, &str); 4] = match ui {
            UiTheme::Light | UiTheme::HighContrastLight => [
                ("token.info-token", "#316bcd"),
                ("token.warn-token", "#cd9731"),
                ("token.error-token", "#cd3131"),
                ("token.debug-token", "#800080"),
            ],
            UiTheme::Dark => [
                ("token.info-token", "#6796e6"),
                ("token.warn-token", "#cd9731"),
                ("token.error-token", "#f44747"),
                ("token.debug-token", "#b267e6"),
            ],
            UiTheme::HighContrastDark => [
                ("token.info-token", "#6796e6"),
                ("token.warn-token", "#008000"),
                ("token.error-token", "#FF0000"),
                ("token.debug-token", "#b267e6"),
            ],
        };
        for (scope, foreground) in defaults {
            result.push(
                serde_json::json!({ "scope": scope, "settings": { "foreground": foreground } }),
            );
        }
    }
    result
}

impl ColorTheme {
    /// Loads a `contributes.themes` entry of the extension in
    /// `extension_dir`.
    pub fn load(extension_dir: &Path, contribution: &Value) -> Result<Self, ThemeError> {
        let text = |key: &str| contribution.get(key).and_then(Value::as_str);
        let path = text("path")
            .ok_or_else(|| invalid(extension_dir, "theme contribution without a `path`"))?;
        let relative: PathBuf = resolve(extension_dir, Path::new(""), path)?;
        let mut acc = Accumulator::default();
        load_file(extension_dir, &relative, &mut acc, 0)?;
        let ui_theme = match text("uiTheme") {
            Some("vs") => UiTheme::Light,
            Some("hc-black") => UiTheme::HighContrastDark,
            Some("hc-light") => UiTheme::HighContrastLight,
            Some("vs-dark") | None => UiTheme::Dark,
            Some(other) => {
                acc.diagnostics
                    .push(format!("unknown uiTheme `{other}`; using vs-dark"));
                UiTheme::Dark
            }
        };
        // `theme.label || basename(theme.path)`, `theme.id || label`.
        let label = text("label")
            .filter(|label| !label.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_string());
        let id = text("id")
            .filter(|id| !id.is_empty())
            .unwrap_or(&label)
            .to_string();
        let token_theme =
            TokenTheme::from_rules(&vscode_token_rules(&acc.colors, ui_theme, &acc.rules));
        if token_theme.ignored_selectors() > 0 {
            acc.diagnostics.push(format!(
                "{} token color selectors ignored (too deep or too many)",
                token_theme.ignored_selectors()
            ));
        }
        Ok(Self {
            id,
            label,
            ui_theme,
            colors: acc.colors,
            token_theme,
            token_colors: acc.rules,
            semantic_highlighting: acc.semantic_highlighting,
            semantic_token_colors: acc.semantic,
            diagnostics: acc.diagnostics,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Temporary extension folder, removed on drop.
    struct Extension(PathBuf);

    impl Extension {
        fn new(files: &[(&str, &str)]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-color-theme-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for (name, content) in files {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            Self(dir)
        }

        fn load(&self, path: &str) -> Result<ColorTheme, ThemeError> {
            let contribution =
                serde_json::json!({ "label": "Test", "uiTheme": "vs-dark", "path": path });
            ColorTheme::load(&self.0, &contribution)
        }
    }

    impl Drop for Extension {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn color(theme: &ColorTheme, id: &str) -> Option<String> {
        theme.colors.get(id).map(ToString::to_string)
    }

    #[test]
    fn loads_a_json_theme_with_comments() {
        let extension = Extension::new(&[(
            "themes/dark.json",
            r##"{
                // JSONC, as VS Code reads it
                "colors": { "editor.background": "#1e1e2e", "editor.foreground": "#cdd6f4", },
                "tokenColors": [ { "scope": "comment", "settings": { "foreground": "#6c7086", "fontStyle": "italic" } } ],
                "semanticHighlighting": true,
                "semanticTokenColors": { "variable.readonly": "#fab387" },
            }"##,
        )]);
        let theme = extension.load("./themes/dark.json").unwrap();
        assert_eq!(theme.label, "Test");
        assert_eq!(theme.ui_theme, UiTheme::Dark);
        assert_eq!(
            color(&theme, "editor.background").as_deref(),
            Some("#1e1e2e")
        );
        assert!(theme.semantic_highlighting);
        assert_eq!(theme.semantic_token_colors.len(), 1);
        let comment = theme.token_theme.matching(&["comment.line.double-slash"]);
        assert_eq!(
            comment.foreground.map(|c| c.to_string()).as_deref(),
            Some("#6c7086")
        );
        assert!(theme.diagnostics.is_empty(), "{:?}", theme.diagnostics);
    }

    #[test]
    fn includes_are_loaded_first_and_overridden() {
        let extension = Extension::new(&[
            (
                "themes/base.json",
                r##"{ "colors": { "editor.background": "#000000", "editor.foreground": "#ffffff", "focusBorder": "#123456" },
                     "tokenColors": [ { "scope": "keyword", "settings": { "foreground": "#aa0000" } } ] }"##,
            ),
            (
                "themes/child.json",
                r##"{ "include": "./base.json",
                     "colors": { "editor.background": "#101010", "focusBorder": "default" },
                     "tokenColors": [ { "scope": "keyword", "settings": { "foreground": "#bb0000" } } ] }"##,
            ),
        ]);
        let theme = extension.load("./themes/child.json").unwrap();
        assert_eq!(
            color(&theme, "editor.background").as_deref(),
            Some("#101010")
        );
        assert_eq!(
            color(&theme, "editor.foreground").as_deref(),
            Some("#ffffff")
        );
        assert_eq!(color(&theme, "focusBorder"), None, "\"default\" removes it");
        let keyword = theme.token_theme.matching(&["keyword"]);
        assert_eq!(
            keyword.foreground.map(|c| c.to_string()).as_deref(),
            Some("#bb0000")
        );
    }

    const TM_THEME: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>name</key><string>Old</string>
  <key>settings</key><array>
    <dict><key>settings</key><dict>
      <key>background</key><string>#272822</string>
      <key>foreground</key><string>#F8F8F2</string>
      <key>caret</key><string>#F8F8F0</string>
      <key>lineHighlight</key><string>#3E3D32</string>
      <key>selection</key><string>#49483E</string>
    </dict></dict>
    <dict><key>scope</key><string>string</string><key>settings</key><dict>
      <key>foreground</key><string>#E6DB74</string>
    </dict></dict>
  </array>
</dict></plist>"##;

    #[test]
    fn token_colors_can_come_from_a_tm_theme() {
        let extension = Extension::new(&[
            ("themes/old.tmTheme", TM_THEME),
            ("themes/new.json", r#"{ "tokenColors": "./old.tmTheme" }"#),
        ]);
        let theme = extension.load("./themes/new.json").unwrap();
        // Global tmTheme settings become workbench colors (themeCompatibility.ts).
        assert_eq!(
            color(&theme, "editor.background").as_deref(),
            Some("#272822")
        );
        assert_eq!(
            color(&theme, "editorCursor.foreground").as_deref(),
            Some("#f8f8f0")
        );
        assert_eq!(
            color(&theme, "editor.lineHighlightBackground").as_deref(),
            Some("#3e3d32")
        );
        assert_eq!(
            color(&theme, "editor.selectionBackground").as_deref(),
            Some("#49483e")
        );
        let string = theme.token_theme.matching(&["string.quoted"]);
        assert_eq!(
            string.foreground.map(|c| c.to_string()).as_deref(),
            Some("#e6db74")
        );
    }

    #[test]
    fn a_theme_can_be_a_tm_theme_itself() {
        let extension = Extension::new(&[("old.tmTheme", TM_THEME)]);
        let theme = extension.load("./old.tmTheme").unwrap();
        assert_eq!(
            color(&theme, "editor.foreground").as_deref(),
            Some("#f8f8f2")
        );
    }

    #[test]
    fn a_json_settings_array_is_the_old_format() {
        // VS Code stops at `settings`: the file's `colors` are not read.
        let extension = Extension::new(&[(
            "old.json",
            r##"{ "settings": [ { "settings": { "background": "#111111" } } ], "colors": { "editor.foreground": "#222222" } }"##,
        )]);
        let theme = extension.load("./old.json").unwrap();
        assert_eq!(
            color(&theme, "editor.background").as_deref(),
            Some("#111111")
        );
        assert_eq!(color(&theme, "editor.foreground"), None);
    }

    #[test]
    fn invalid_color_values_turn_red_like_in_vscode() {
        let extension = Extension::new(&[(
            "t.json",
            r#"{ "colors": { "editor.background": "blue", "editor.foreground": 42 } }"#,
        )]);
        let theme = extension.load("./t.json").unwrap();
        assert_eq!(
            color(&theme, "editor.background").as_deref(),
            Some("#ff0000")
        );
        assert_eq!(
            color(&theme, "editor.foreground"),
            None,
            "non-strings are skipped"
        );
        assert_eq!(theme.diagnostics.len(), 1, "{:?}", theme.diagnostics);
    }

    #[test]
    fn broken_themes_are_errors() {
        for (content, what) in [
            ("[1, 2]", "not an object"),
            (r#"{ "colors": "red" }"#, "colors"),
            (r#"{ "tokenColors": 3 }"#, "tokenColors"),
            ("{ nope", "JSON"),
        ] {
            let extension = Extension::new(&[("t.json", content)]);
            let error = extension.load("./t.json").unwrap_err().to_string();
            assert!(error.contains(what), "{content}: {error}");
        }
        let missing = Extension::new(&[]);
        assert!(matches!(
            missing.load("./gone.json"),
            Err(ThemeError::Io { .. })
        ));
    }

    #[test]
    fn paths_cannot_leave_the_extension() {
        let extension = Extension::new(&[("t.json", r#"{ "include": "../../../etc/passwd" }"#)]);
        assert!(matches!(
            extension.load("./t.json"),
            Err(ThemeError::OutsideExtension(_))
        ));
        assert!(matches!(
            extension.load("../x.json"),
            Err(ThemeError::OutsideExtension(_))
        ));
    }

    #[test]
    fn include_cycles_stop() {
        let extension = Extension::new(&[
            ("a.json", r#"{ "include": "./b.json" }"#),
            ("b.json", r#"{ "include": "./a.json" }"#),
        ]);
        let error = extension.load("./a.json").unwrap_err().to_string();
        assert!(error.contains("include"), "{error}");
    }

    #[test]
    fn ui_theme_defaults_to_dark() {
        let extension = Extension::new(&[("t.json", "{}")]);
        for (ui, expected) in [
            (Some("vs"), UiTheme::Light),
            (Some("vs-dark"), UiTheme::Dark),
            (Some("hc-black"), UiTheme::HighContrastDark),
            (Some("hc-light"), UiTheme::HighContrastLight),
            (None, UiTheme::Dark),
        ] {
            let mut contribution = serde_json::json!({ "label": "T", "path": "./t.json" });
            if let Some(ui) = ui {
                contribution["uiTheme"] = ui.into();
            }
            assert_eq!(
                ColorTheme::load(&extension.0, &contribution)
                    .unwrap()
                    .ui_theme,
                expected
            );
        }
    }

    fn foreground(theme: &ColorTheme, scope: &str) -> Option<String> {
        theme
            .token_theme
            .matching(&[scope])
            .foreground
            .map(|color| color.to_string())
    }

    #[test]
    fn token_defaults_come_from_the_editor_colors_as_in_vscode() {
        let extension = Extension::new(&[
            (
                "plain.json",
                r##"{ "tokenColors": [{ "settings": { "foreground": "#ff0000" } }] }"##,
            ),
            (
                "colored.json",
                r##"{ "colors": { "editor.foreground": "#cdd6f4", "editor.background": "#1e1e2e" },
                     "tokenColors": [{ "scope": "token.info-token", "settings": { "foreground": "#010203" } }] }"##,
            ),
        ]);
        // vs-dark registry defaults; the rule without scope is dropped.
        let plain = extension.load("./plain.json").unwrap();
        let defaults = plain.token_theme.defaults();
        assert_eq!(
            defaults.foreground.map(|c| c.to_string()).as_deref(),
            Some("#bbbbbb")
        );
        assert_eq!(
            defaults.background.map(|c| c.to_string()).as_deref(),
            Some("#1e1e1e")
        );
        // VS Code's own log token colors, for a theme without them.
        assert_eq!(
            foreground(&plain, "token.error-token").as_deref(),
            Some("#f44747")
        );
        assert_eq!(plain.token_colors.len(), 1, "the rules as written are kept");

        let colored = extension.load("./colored.json").unwrap();
        let defaults = colored.token_theme.defaults();
        assert_eq!(
            defaults.foreground.map(|c| c.to_string()).as_deref(),
            Some("#cdd6f4")
        );
        assert_eq!(
            defaults.background.map(|c| c.to_string()).as_deref(),
            Some("#1e1e2e")
        );
        assert_eq!(
            foreground(&colored, "token.info-token").as_deref(),
            Some("#010203")
        );
        assert_eq!(foreground(&colored, "token.error-token"), None);
    }

    #[test]
    fn a_byte_order_mark_does_not_break_a_theme() {
        let extension = Extension::new(&[(
            "t.json",
            "\u{feff}{ \"colors\": { \"editor.background\": \"#102030\" } }",
        )]);
        let theme = extension.load("./t.json").unwrap();
        assert_eq!(theme.colors["editor.background"].to_string(), "#102030");
    }

    #[test]
    fn colors_outside_ascii_do_not_panic() {
        let extension = Extension::new(&[
            (
                "t.json",
                r##"{ "colors": { "editor.background": "#😀😀😀", "editor.foreground": "#é" } }"##,
            ),
            (
                "t.tmTheme",
                r##"<?xml version="1.0"?><plist version="1.0"><dict><key>settings</key><array>
                    <dict><key>settings</key><dict><key>background</key><string>#😀😀😀</string></dict></dict>
                </array></dict></plist>"##,
            ),
        ]);
        let theme = extension.load("./t.json").unwrap();
        // JavaScript's reading: 7 UTF-16 units of non-digits.
        assert_eq!(theme.colors["editor.background"].to_string(), "#000000");
        assert_eq!(theme.colors["editor.foreground"], Color::RED);
        let tm = extension.load("./t.tmTheme").unwrap();
        assert_eq!(tm.colors["editor.background"].to_string(), "#000000");
    }

    #[test]
    fn deeply_nested_property_lists_are_refused() {
        let depth = 100_000;
        let deep = format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\">{}{}</plist>",
            "<array>".repeat(depth),
            "</array>".repeat(depth)
        );
        let extension = Extension::new(&[("deep.tmTheme", &deep)]);
        let error = extension.load("./deep.tmTheme").unwrap_err().to_string();
        assert!(error.contains("nested"), "{error}");
    }

    #[test]
    fn plist_depth_skips_comments_and_cdata() {
        assert_eq!(
            plist_depth(b"<plist><dict><array/><array></array></dict></plist>"),
            2
        );
        assert_eq!(plist_depth(b"<array><!-- </array></array> --><array>"), 2);
        assert_eq!(
            plist_depth(b"<array><string><![CDATA[</array>]]></string><dict >"),
            2
        );
        assert_eq!(plist_depth(b"<array"), 1);
    }

    #[test]
    fn oversized_theme_files_are_refused() {
        let big = " ".repeat(MAX_THEME_FILE as usize + 1);
        let extension = Extension::new(&[("big.json", &big)]);
        let error = extension.load("./big.json").unwrap_err().to_string();
        assert!(error.contains("larger than"), "{error}");
    }

    #[test]
    fn colors_given_as_an_array_are_read_like_javascript() {
        let extension = Extension::new(&[("t.json", r##"{ "colors": ["#112233"] }"##)]);
        let theme = extension.load("./t.json").unwrap();
        assert_eq!(theme.colors["0"].to_string(), "#112233");
    }

    #[test]
    fn a_label_falls_back_to_the_file_name() {
        let extension = Extension::new(&[("themes/dark.json", "{}")]);
        for contribution in [
            serde_json::json!({ "path": "./themes/dark.json" }),
            serde_json::json!({ "label": "", "path": "./themes/dark.json" }),
        ] {
            let theme = ColorTheme::load(&extension.0, &contribution).unwrap();
            assert_eq!(theme.label, "dark.json");
            assert_eq!(theme.id, "dark.json");
        }
    }

    #[test]
    fn an_include_that_is_not_a_path_is_reported() {
        let extension = Extension::new(&[("t.json", r#"{ "include": 3 }"#)]);
        let theme = extension.load("./t.json").unwrap();
        assert!(
            theme.diagnostics[0].contains("include"),
            "{:?}",
            theme.diagnostics
        );
    }
}
