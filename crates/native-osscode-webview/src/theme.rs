//! The editor's colors, as a webview reads them: CSS variables named after
//! VS Code's color ids (`editor.background` is `--vscode-editor-background`).

use std::collections::BTreeMap;

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeKind {
    Light,
    #[default]
    Dark,
    HighContrast,
    HighContrastLight,
}

impl ThemeKind {
    /// The class of the document's body.
    pub(crate) fn class(self) -> &'static str {
        match self {
            ThemeKind::Light => "vscode-light",
            ThemeKind::Dark => "vscode-dark",
            ThemeKind::HighContrast => "vscode-high-contrast",
            ThemeKind::HighContrastLight => "vscode-high-contrast-light",
        }
    }
}

/// The colors of the editor. Those it does not say are VS Code's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Theme {
    pub kind: ThemeKind,
    /// By VS Code color id, as CSS.
    pub colors: BTreeMap<String, String>,
}

/// Id, dark, light: what extensions read most, from VS Code's default themes
/// (`dark_modern.json` and `light_modern.json` in extensions/theme-defaults).
const COLORS: &[(&str, &str, &str)] = &[
    ("foreground", "#cccccc", "#3b3b3b"),
    ("descriptionForeground", "#9d9d9d", "#3b3b3b"),
    ("disabledForeground", "#cccccc80", "#61616180"),
    ("errorForeground", "#f85149", "#f85149"),
    ("icon.foreground", "#cccccc", "#3b3b3b"),
    ("focusBorder", "#0078d4", "#005fb8"),
    ("widget.shadow", "#0000005c", "#00000029"),
    ("widget.border", "#313131", "#e5e5e5"),
    ("selection.background", "#264f78", "#add6ff"),
    ("textLink.foreground", "#4daafc", "#005fb8"),
    ("textLink.activeForeground", "#4daafc", "#005fb8"),
    ("textPreformat.foreground", "#d0d0d0", "#3b3b3b"),
    ("textPreformat.background", "#3c3c3c", "#0000001f"),
    ("textSeparator.foreground", "#21262d", "#21262d"),
    ("textBlockQuote.background", "#2b2b2b", "#f8f8f8"),
    ("textBlockQuote.border", "#616161", "#e5e5e5"),
    ("textCodeBlock.background", "#2b2b2b", "#f8f8f8"),
    ("editor.background", "#1f1f1f", "#ffffff"),
    ("editor.foreground", "#cccccc", "#3b3b3b"),
    ("editor.lineHighlightBorder", "#282828", "#eeeeee"),
    ("editor.selectionBackground", "#264f78", "#add6ff"),
    ("editor.inactiveSelectionBackground", "#3a3d41", "#e5ebf1"),
    ("editor.findMatchBackground", "#9e6a03", "#a8ac94"),
    (
        "editor.findMatchHighlightBackground",
        "#ea5c0055",
        "#ea5c0055",
    ),
    ("editorLineNumber.foreground", "#6e7681", "#6e7681"),
    ("editorLineNumber.activeForeground", "#cccccc", "#171184"),
    ("editorWidget.background", "#202020", "#f8f8f8"),
    ("editorWidget.foreground", "#cccccc", "#3b3b3b"),
    ("editorWidget.border", "#313131", "#e5e5e5"),
    ("editorHoverWidget.background", "#202020", "#f8f8f8"),
    ("editorHoverWidget.border", "#313131", "#e5e5e5"),
    ("editorGroup.border", "#ffffff17", "#e5e5e5"),
    ("editorError.foreground", "#f14c4c", "#e51400"),
    ("editorWarning.foreground", "#cca700", "#bf8803"),
    ("editorInfo.foreground", "#3794ff", "#1a85ff"),
    ("button.background", "#0078d4", "#005fb8"),
    ("button.foreground", "#ffffff", "#ffffff"),
    ("button.hoverBackground", "#026ec1", "#0258a8"),
    ("button.border", "#ffffff12", "#0000001a"),
    ("button.secondaryBackground", "#313131", "#e5e5e5"),
    ("button.secondaryForeground", "#cccccc", "#3b3b3b"),
    ("button.secondaryHoverBackground", "#3c3c3c", "#cccccc"),
    ("checkbox.background", "#313131", "#f8f8f8"),
    ("checkbox.foreground", "#cccccc", "#3b3b3b"),
    ("checkbox.border", "#3c3c3c", "#cecece"),
    ("dropdown.background", "#313131", "#ffffff"),
    ("dropdown.foreground", "#cccccc", "#3b3b3b"),
    ("dropdown.border", "#3c3c3c", "#cecece"),
    ("dropdown.listBackground", "#1f1f1f", "#ffffff"),
    ("input.background", "#313131", "#ffffff"),
    ("input.foreground", "#cccccc", "#3b3b3b"),
    ("input.border", "#3c3c3c", "#cecece"),
    ("input.placeholderForeground", "#989898", "#767676"),
    ("inputOption.activeBackground", "#2489db82", "#bed6ed"),
    ("inputOption.activeForeground", "#ffffff", "#000000"),
    ("inputOption.activeBorder", "#2488db", "#005fb8"),
    ("inputValidation.errorBackground", "#5a1d1d", "#f2dede"),
    ("inputValidation.errorBorder", "#be1100", "#be1100"),
    ("inputValidation.warningBackground", "#352a05", "#f6f5d2"),
    ("inputValidation.warningBorder", "#b89500", "#b89500"),
    ("inputValidation.infoBackground", "#063b49", "#d6ecf2"),
    ("inputValidation.infoBorder", "#007acc", "#007acc"),
    ("badge.background", "#616161", "#cccccc"),
    ("badge.foreground", "#f8f8f8", "#3b3b3b"),
    ("progressBar.background", "#0078d4", "#005fb8"),
    ("list.activeSelectionBackground", "#04395e", "#e8e8e8"),
    ("list.activeSelectionForeground", "#ffffff", "#000000"),
    ("list.inactiveSelectionBackground", "#37373d", "#e4e6f1"),
    ("list.hoverBackground", "#2a2d2e", "#f2f2f2"),
    ("list.hoverForeground", "#cccccc", "#3b3b3b"),
    ("list.focusOutline", "#0078d4", "#005fb8"),
    ("list.highlightForeground", "#2aaaff", "#0066bf"),
    ("sideBar.background", "#181818", "#f8f8f8"),
    ("sideBar.foreground", "#cccccc", "#3b3b3b"),
    ("sideBar.border", "#2b2b2b", "#e5e5e5"),
    ("sideBarTitle.foreground", "#cccccc", "#3b3b3b"),
    ("sideBarSectionHeader.background", "#181818", "#f8f8f8"),
    ("sideBarSectionHeader.foreground", "#cccccc", "#3b3b3b"),
    ("panel.background", "#181818", "#f8f8f8"),
    ("panel.border", "#2b2b2b", "#e5e5e5"),
    ("panelTitle.activeForeground", "#cccccc", "#3b3b3b"),
    ("panelTitle.inactiveForeground", "#9d9d9d", "#3b3b3b"),
    ("tab.activeBackground", "#1f1f1f", "#ffffff"),
    ("tab.activeForeground", "#ffffff", "#3b3b3b"),
    ("tab.inactiveBackground", "#181818", "#f8f8f8"),
    ("tab.inactiveForeground", "#9d9d9d", "#868686"),
    ("menu.background", "#1f1f1f", "#ffffff"),
    ("menu.foreground", "#cccccc", "#3b3b3b"),
    ("menu.selectionBackground", "#0078d4", "#005fb8"),
    ("quickInput.background", "#222222", "#f8f8f8"),
    ("quickInput.foreground", "#cccccc", "#3b3b3b"),
    ("keybindingLabel.background", "#8080802b", "#dddddd66"),
    ("keybindingLabel.foreground", "#cccccc", "#3b3b3b"),
    ("keybindingLabel.border", "#33333399", "#cccccc66"),
    ("toolbar.hoverBackground", "#5a5d5e50", "#b8b8b850"),
    ("scrollbar.shadow", "#000000", "#dddddd"),
    ("scrollbarSlider.background", "#79797966", "#64646466"),
    ("scrollbarSlider.hoverBackground", "#646464b3", "#646464b3"),
    ("scrollbarSlider.activeBackground", "#bfbfbf66", "#00000099"),
    ("settings.headerForeground", "#ffffff", "#1f1f1f"),
    ("charts.foreground", "#cccccc", "#3b3b3b"),
    ("charts.lines", "#cccccc80", "#3b3b3b80"),
    ("charts.red", "#f14c4c", "#e51400"),
    ("charts.blue", "#3794ff", "#1a85ff"),
    ("charts.yellow", "#cca700", "#bf8803"),
    ("charts.orange", "#d18616", "#d18616"),
    ("charts.green", "#89d185", "#388a34"),
    ("charts.purple", "#b180d7", "#652d90"),
    (
        "gitDecoration.addedResourceForeground",
        "#81b88b",
        "#587c0c",
    ),
    (
        "gitDecoration.modifiedResourceForeground",
        "#e2c08d",
        "#895503",
    ),
    (
        "gitDecoration.deletedResourceForeground",
        "#c74e39",
        "#ad0707",
    ),
    (
        "gitDecoration.untrackedResourceForeground",
        "#73c991",
        "#007100",
    ),
    (
        "gitDecoration.conflictingResourceForeground",
        "#e4676b",
        "#ad0707",
    ),
    (
        "diffEditor.insertedTextBackground",
        "#9ccc2c33",
        "#9ccc2c40",
    ),
    ("diffEditor.removedTextBackground", "#ff000033", "#ff000033"),
    ("testing.iconPassed", "#73c991", "#73c991"),
    ("testing.iconFailed", "#f14c4c", "#f14c4c"),
    ("terminal.ansiBlack", "#000000", "#000000"),
    ("terminal.ansiRed", "#cd3131", "#cd3131"),
    ("terminal.ansiGreen", "#0dbc79", "#107c10"),
    ("terminal.ansiYellow", "#e5e510", "#949800"),
    ("terminal.ansiBlue", "#2472c8", "#0451a5"),
    ("terminal.ansiMagenta", "#bc3fbc", "#bc05bc"),
    ("terminal.ansiCyan", "#11a8cd", "#0598bc"),
    ("terminal.ansiWhite", "#e5e5e5", "#555555"),
];

const FONTS: &[(&str, &str)] = &[
    ("--vscode-font-family", "system-ui, sans-serif"),
    ("--vscode-font-size", "13px"),
    ("--vscode-font-weight", "normal"),
    (
        "--vscode-editor-font-family",
        "ui-monospace, Menlo, Consolas, monospace",
    ),
    ("--vscode-editor-font-size", "14px"),
    ("--vscode-editor-font-weight", "normal"),
    ("--text-link-decoration", "none"),
];

/// Goes in a style sheet: what could end a declaration is no color.
fn is_safe(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " #%(),./-_".contains(c))
}

impl Theme {
    fn variables(&self) -> BTreeMap<String, String> {
        let light = matches!(self.kind, ThemeKind::Light | ThemeKind::HighContrastLight);
        let name = |id: &str| format!("--vscode-{}", id.replace('.', "-"));
        let mut variables: BTreeMap<String, String> = FONTS
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        for (id, dark_color, light_color) in COLORS {
            let color = if light { light_color } else { dark_color };
            variables.insert(name(id), color.to_string());
        }
        for (id, color) in &self.colors {
            if is_safe(id) && is_safe(color) {
                variables.insert(name(id), color.clone());
            }
        }
        variables
    }

    pub(crate) fn to_css(&self) -> String {
        let mut css = String::from("\nhtml {\n");
        for (name, value) in self.variables() {
            css.push_str(&format!("  {name}: {value};\n"));
        }
        css.push_str("}\n");
        css
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "class": self.kind.class(), "variables": self.variables() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editors_colors_come_over_the_usual_ones() {
        let theme = Theme {
            kind: ThemeKind::Light,
            colors: BTreeMap::from([
                ("editor.background".into(), "rgb(1, 2, 3)".into()),
                ("button.background".into(), "red;} </style>".into()),
            ]),
        };
        let css = theme.to_css();
        assert!(css.contains("--vscode-editor-background: rgb(1, 2, 3);"));
        assert!(css.contains("--vscode-button-background: #005fb8;"));
        assert!(css.contains("--vscode-editor-foreground: #3b3b3b;"));
        assert_eq!(theme.to_json()["class"], "vscode-light");
    }
}
