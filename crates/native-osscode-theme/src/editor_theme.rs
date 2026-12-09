//! The editor-agnostic theme (docs/PLAN.md §16): VS Code theme colors mapped
//! onto the surfaces an editor has, and syntax styles by highlight name
//! (`comment`, `keyword`, `function`, ... as tree-sitter based editors name
//! them), each resolved from TextMate scopes. What an editor has no surface
//! for stays unmapped, and the coverage says how much.

use crate::color::Color;
use crate::color_theme::{ColorTheme, UiTheme};
use crate::textmate::FontStyle;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Dark or light, and whether high contrast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    Light,
    Dark,
    HighContrastLight,
    HighContrastDark,
}

/// A surface an editor paints, fed by one or more VS Code color ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    EditorBackground,
    EditorForeground,
    EditorLineHighlight,
    EditorSelection,
    EditorInactiveSelection,
    EditorSelectionHighlight,
    EditorCursor,
    EditorWhitespace,
    EditorIndentGuide,
    EditorIndentGuideActive,
    EditorLineNumber,
    EditorLineNumberActive,
    EditorFindMatch,
    EditorFindMatchHighlight,
    EditorWordHighlight,
    EditorWordHighlightStrong,
    EditorBracketMatch,
    EditorRuler,
    EditorLink,
    EditorGutter,
    GutterAdded,
    GutterModified,
    GutterDeleted,
    DiagnosticError,
    DiagnosticWarning,
    DiagnosticInfo,
    DiagnosticHint,
    DiffInserted,
    DiffRemoved,
    UiForeground,
    UiMutedForeground,
    UiErrorForeground,
    UiFocusBorder,
    UiContrastBorder,
    UiLink,
    UiShadow,
    TitleBarBackground,
    TitleBarForeground,
    TitleBarInactiveBackground,
    ActivityBarBackground,
    ActivityBarForeground,
    ActivityBarInactiveForeground,
    SidebarBackground,
    SidebarForeground,
    SidebarBorder,
    PanelBackground,
    PanelBorder,
    StatusBarBackground,
    StatusBarForeground,
    StatusBarBorder,
    TabBarBackground,
    TabActiveBackground,
    TabActiveForeground,
    TabInactiveBackground,
    TabInactiveForeground,
    TabBorder,
    ListActiveSelectionBackground,
    ListActiveSelectionForeground,
    ListInactiveSelectionBackground,
    ListHoverBackground,
    ListFocusOutline,
    InputBackground,
    InputForeground,
    InputBorder,
    InputPlaceholder,
    ButtonBackground,
    ButtonForeground,
    ButtonHoverBackground,
    BadgeBackground,
    BadgeForeground,
    ScrollbarSlider,
    ScrollbarSliderHover,
    ScrollbarSliderActive,
    DropdownBackground,
    DropdownForeground,
    DropdownBorder,
    MenuBackground,
    MenuForeground,
    MenuSelectionBackground,
    WidgetBackground,
    WidgetBorder,
    HoverBackground,
    SuggestBackground,
    SuggestSelectedBackground,
    NotificationBackground,
    NotificationForeground,
    TerminalBackground,
    TerminalForeground,
    TerminalCursor,
    TerminalSelection,
    TerminalAnsiBlack,
    TerminalAnsiRed,
    TerminalAnsiGreen,
    TerminalAnsiYellow,
    TerminalAnsiBlue,
    TerminalAnsiMagenta,
    TerminalAnsiCyan,
    TerminalAnsiWhite,
    TerminalAnsiBrightBlack,
    TerminalAnsiBrightRed,
    TerminalAnsiBrightGreen,
    TerminalAnsiBrightYellow,
    TerminalAnsiBrightBlue,
    TerminalAnsiBrightMagenta,
    TerminalAnsiBrightCyan,
    TerminalAnsiBrightWhite,
}

impl Slot {
    pub const ALL: &'static [Slot] = &[
        Slot::EditorBackground,
        Slot::EditorForeground,
        Slot::EditorLineHighlight,
        Slot::EditorSelection,
        Slot::EditorInactiveSelection,
        Slot::EditorSelectionHighlight,
        Slot::EditorCursor,
        Slot::EditorWhitespace,
        Slot::EditorIndentGuide,
        Slot::EditorIndentGuideActive,
        Slot::EditorLineNumber,
        Slot::EditorLineNumberActive,
        Slot::EditorFindMatch,
        Slot::EditorFindMatchHighlight,
        Slot::EditorWordHighlight,
        Slot::EditorWordHighlightStrong,
        Slot::EditorBracketMatch,
        Slot::EditorRuler,
        Slot::EditorLink,
        Slot::EditorGutter,
        Slot::GutterAdded,
        Slot::GutterModified,
        Slot::GutterDeleted,
        Slot::DiagnosticError,
        Slot::DiagnosticWarning,
        Slot::DiagnosticInfo,
        Slot::DiagnosticHint,
        Slot::DiffInserted,
        Slot::DiffRemoved,
        Slot::UiForeground,
        Slot::UiMutedForeground,
        Slot::UiErrorForeground,
        Slot::UiFocusBorder,
        Slot::UiContrastBorder,
        Slot::UiLink,
        Slot::UiShadow,
        Slot::TitleBarBackground,
        Slot::TitleBarForeground,
        Slot::TitleBarInactiveBackground,
        Slot::ActivityBarBackground,
        Slot::ActivityBarForeground,
        Slot::ActivityBarInactiveForeground,
        Slot::SidebarBackground,
        Slot::SidebarForeground,
        Slot::SidebarBorder,
        Slot::PanelBackground,
        Slot::PanelBorder,
        Slot::StatusBarBackground,
        Slot::StatusBarForeground,
        Slot::StatusBarBorder,
        Slot::TabBarBackground,
        Slot::TabActiveBackground,
        Slot::TabActiveForeground,
        Slot::TabInactiveBackground,
        Slot::TabInactiveForeground,
        Slot::TabBorder,
        Slot::ListActiveSelectionBackground,
        Slot::ListActiveSelectionForeground,
        Slot::ListInactiveSelectionBackground,
        Slot::ListHoverBackground,
        Slot::ListFocusOutline,
        Slot::InputBackground,
        Slot::InputForeground,
        Slot::InputBorder,
        Slot::InputPlaceholder,
        Slot::ButtonBackground,
        Slot::ButtonForeground,
        Slot::ButtonHoverBackground,
        Slot::BadgeBackground,
        Slot::BadgeForeground,
        Slot::ScrollbarSlider,
        Slot::ScrollbarSliderHover,
        Slot::ScrollbarSliderActive,
        Slot::DropdownBackground,
        Slot::DropdownForeground,
        Slot::DropdownBorder,
        Slot::MenuBackground,
        Slot::MenuForeground,
        Slot::MenuSelectionBackground,
        Slot::WidgetBackground,
        Slot::WidgetBorder,
        Slot::HoverBackground,
        Slot::SuggestBackground,
        Slot::SuggestSelectedBackground,
        Slot::NotificationBackground,
        Slot::NotificationForeground,
        Slot::TerminalBackground,
        Slot::TerminalForeground,
        Slot::TerminalCursor,
        Slot::TerminalSelection,
        Slot::TerminalAnsiBlack,
        Slot::TerminalAnsiRed,
        Slot::TerminalAnsiGreen,
        Slot::TerminalAnsiYellow,
        Slot::TerminalAnsiBlue,
        Slot::TerminalAnsiMagenta,
        Slot::TerminalAnsiCyan,
        Slot::TerminalAnsiWhite,
        Slot::TerminalAnsiBrightBlack,
        Slot::TerminalAnsiBrightRed,
        Slot::TerminalAnsiBrightGreen,
        Slot::TerminalAnsiBrightYellow,
        Slot::TerminalAnsiBrightBlue,
        Slot::TerminalAnsiBrightMagenta,
        Slot::TerminalAnsiBrightCyan,
        Slot::TerminalAnsiBrightWhite,
    ];

    /// Stable dotted name (`editor.background`, `terminal.ansi_red`).
    pub fn name(self) -> &'static str {
        match self {
            Slot::EditorBackground => "editor.background",
            Slot::EditorForeground => "editor.foreground",
            Slot::EditorLineHighlight => "editor.line_highlight",
            Slot::EditorSelection => "editor.selection",
            Slot::EditorInactiveSelection => "editor.inactive_selection",
            Slot::EditorSelectionHighlight => "editor.selection_highlight",
            Slot::EditorCursor => "editor.cursor",
            Slot::EditorWhitespace => "editor.whitespace",
            Slot::EditorIndentGuide => "editor.indent_guide",
            Slot::EditorIndentGuideActive => "editor.indent_guide_active",
            Slot::EditorLineNumber => "editor.line_number",
            Slot::EditorLineNumberActive => "editor.line_number_active",
            Slot::EditorFindMatch => "editor.find_match",
            Slot::EditorFindMatchHighlight => "editor.find_match_highlight",
            Slot::EditorWordHighlight => "editor.word_highlight",
            Slot::EditorWordHighlightStrong => "editor.word_highlight_strong",
            Slot::EditorBracketMatch => "editor.bracket_match",
            Slot::EditorRuler => "editor.ruler",
            Slot::EditorLink => "editor.link",
            Slot::EditorGutter => "editor.gutter",
            Slot::GutterAdded => "gutter.added",
            Slot::GutterModified => "gutter.modified",
            Slot::GutterDeleted => "gutter.deleted",
            Slot::DiagnosticError => "diagnostic.error",
            Slot::DiagnosticWarning => "diagnostic.warning",
            Slot::DiagnosticInfo => "diagnostic.info",
            Slot::DiagnosticHint => "diagnostic.hint",
            Slot::DiffInserted => "diff.inserted",
            Slot::DiffRemoved => "diff.removed",
            Slot::UiForeground => "ui.foreground",
            Slot::UiMutedForeground => "ui.muted_foreground",
            Slot::UiErrorForeground => "ui.error_foreground",
            Slot::UiFocusBorder => "ui.focus_border",
            Slot::UiContrastBorder => "ui.contrast_border",
            Slot::UiLink => "ui.link",
            Slot::UiShadow => "ui.shadow",
            Slot::TitleBarBackground => "title_bar.background",
            Slot::TitleBarForeground => "title_bar.foreground",
            Slot::TitleBarInactiveBackground => "title_bar.inactive_background",
            Slot::ActivityBarBackground => "activity_bar.background",
            Slot::ActivityBarForeground => "activity_bar.foreground",
            Slot::ActivityBarInactiveForeground => "activity_bar.inactive_foreground",
            Slot::SidebarBackground => "sidebar.background",
            Slot::SidebarForeground => "sidebar.foreground",
            Slot::SidebarBorder => "sidebar.border",
            Slot::PanelBackground => "panel.background",
            Slot::PanelBorder => "panel.border",
            Slot::StatusBarBackground => "status_bar.background",
            Slot::StatusBarForeground => "status_bar.foreground",
            Slot::StatusBarBorder => "status_bar.border",
            Slot::TabBarBackground => "tab_bar.background",
            Slot::TabActiveBackground => "tab.active_background",
            Slot::TabActiveForeground => "tab.active_foreground",
            Slot::TabInactiveBackground => "tab.inactive_background",
            Slot::TabInactiveForeground => "tab.inactive_foreground",
            Slot::TabBorder => "tab.border",
            Slot::ListActiveSelectionBackground => "list.active_selection_background",
            Slot::ListActiveSelectionForeground => "list.active_selection_foreground",
            Slot::ListInactiveSelectionBackground => "list.inactive_selection_background",
            Slot::ListHoverBackground => "list.hover_background",
            Slot::ListFocusOutline => "list.focus_outline",
            Slot::InputBackground => "input.background",
            Slot::InputForeground => "input.foreground",
            Slot::InputBorder => "input.border",
            Slot::InputPlaceholder => "input.placeholder",
            Slot::ButtonBackground => "button.background",
            Slot::ButtonForeground => "button.foreground",
            Slot::ButtonHoverBackground => "button.hover_background",
            Slot::BadgeBackground => "badge.background",
            Slot::BadgeForeground => "badge.foreground",
            Slot::ScrollbarSlider => "scrollbar.slider",
            Slot::ScrollbarSliderHover => "scrollbar.slider_hover",
            Slot::ScrollbarSliderActive => "scrollbar.slider_active",
            Slot::DropdownBackground => "dropdown.background",
            Slot::DropdownForeground => "dropdown.foreground",
            Slot::DropdownBorder => "dropdown.border",
            Slot::MenuBackground => "menu.background",
            Slot::MenuForeground => "menu.foreground",
            Slot::MenuSelectionBackground => "menu.selection_background",
            Slot::WidgetBackground => "widget.background",
            Slot::WidgetBorder => "widget.border",
            Slot::HoverBackground => "hover.background",
            Slot::SuggestBackground => "suggest.background",
            Slot::SuggestSelectedBackground => "suggest.selected_background",
            Slot::NotificationBackground => "notification.background",
            Slot::NotificationForeground => "notification.foreground",
            Slot::TerminalBackground => "terminal.background",
            Slot::TerminalForeground => "terminal.foreground",
            Slot::TerminalCursor => "terminal.cursor",
            Slot::TerminalSelection => "terminal.selection",
            Slot::TerminalAnsiBlack => "terminal.ansi_black",
            Slot::TerminalAnsiRed => "terminal.ansi_red",
            Slot::TerminalAnsiGreen => "terminal.ansi_green",
            Slot::TerminalAnsiYellow => "terminal.ansi_yellow",
            Slot::TerminalAnsiBlue => "terminal.ansi_blue",
            Slot::TerminalAnsiMagenta => "terminal.ansi_magenta",
            Slot::TerminalAnsiCyan => "terminal.ansi_cyan",
            Slot::TerminalAnsiWhite => "terminal.ansi_white",
            Slot::TerminalAnsiBrightBlack => "terminal.ansi_bright_black",
            Slot::TerminalAnsiBrightRed => "terminal.ansi_bright_red",
            Slot::TerminalAnsiBrightGreen => "terminal.ansi_bright_green",
            Slot::TerminalAnsiBrightYellow => "terminal.ansi_bright_yellow",
            Slot::TerminalAnsiBrightBlue => "terminal.ansi_bright_blue",
            Slot::TerminalAnsiBrightMagenta => "terminal.ansi_bright_magenta",
            Slot::TerminalAnsiBrightCyan => "terminal.ansi_bright_cyan",
            Slot::TerminalAnsiBrightWhite => "terminal.ansi_bright_white",
        }
    }

    /// The VS Code color ids that fill this slot, preferred first (later
    /// ones are older names). All are in VS Code's theme color reference.
    pub fn vscode_ids(self) -> &'static [&'static str] {
        match self {
            Slot::EditorBackground => &["editor.background"],
            Slot::EditorForeground => &["editor.foreground"],
            Slot::EditorLineHighlight => &["editor.lineHighlightBackground"],
            Slot::EditorSelection => &["editor.selectionBackground"],
            Slot::EditorInactiveSelection => &["editor.inactiveSelectionBackground"],
            Slot::EditorSelectionHighlight => &["editor.selectionHighlightBackground"],
            Slot::EditorCursor => &["editorCursor.foreground"],
            Slot::EditorWhitespace => &["editorWhitespace.foreground"],
            Slot::EditorIndentGuide => &[
                "editorIndentGuide.background1",
                "editorIndentGuide.background",
            ],
            Slot::EditorIndentGuideActive => &[
                "editorIndentGuide.activeBackground1",
                "editorIndentGuide.activeBackground",
            ],
            Slot::EditorLineNumber => &["editorLineNumber.foreground"],
            Slot::EditorLineNumberActive => &[
                "editorLineNumber.activeForeground",
                "editorActiveLineNumber.foreground",
            ],
            Slot::EditorFindMatch => &["editor.findMatchBackground"],
            Slot::EditorFindMatchHighlight => &["editor.findMatchHighlightBackground"],
            Slot::EditorWordHighlight => &["editor.wordHighlightBackground"],
            Slot::EditorWordHighlightStrong => &["editor.wordHighlightStrongBackground"],
            Slot::EditorBracketMatch => &["editorBracketMatch.background"],
            Slot::EditorRuler => &["editorRuler.foreground"],
            Slot::EditorLink => &["editorLink.activeForeground"],
            Slot::EditorGutter => &["editorGutter.background"],
            Slot::GutterAdded => &["editorGutter.addedBackground"],
            Slot::GutterModified => &["editorGutter.modifiedBackground"],
            Slot::GutterDeleted => &["editorGutter.deletedBackground"],
            Slot::DiagnosticError => &["editorError.foreground"],
            Slot::DiagnosticWarning => &["editorWarning.foreground"],
            Slot::DiagnosticInfo => &["editorInfo.foreground"],
            Slot::DiagnosticHint => &["editorHint.foreground"],
            Slot::DiffInserted => &["diffEditor.insertedTextBackground"],
            Slot::DiffRemoved => &["diffEditor.removedTextBackground"],
            Slot::UiForeground => &["foreground"],
            Slot::UiMutedForeground => &["descriptionForeground"],
            Slot::UiErrorForeground => &["errorForeground"],
            Slot::UiFocusBorder => &["focusBorder"],
            Slot::UiContrastBorder => &["contrastBorder"],
            Slot::UiLink => &["textLink.foreground"],
            Slot::UiShadow => &["widget.shadow"],
            Slot::TitleBarBackground => &["titleBar.activeBackground"],
            Slot::TitleBarForeground => &["titleBar.activeForeground"],
            Slot::TitleBarInactiveBackground => &["titleBar.inactiveBackground"],
            Slot::ActivityBarBackground => &["activityBar.background"],
            Slot::ActivityBarForeground => &["activityBar.foreground"],
            Slot::ActivityBarInactiveForeground => &["activityBar.inactiveForeground"],
            Slot::SidebarBackground => &["sideBar.background"],
            Slot::SidebarForeground => &["sideBar.foreground"],
            Slot::SidebarBorder => &["sideBar.border"],
            Slot::PanelBackground => &["panel.background"],
            Slot::PanelBorder => &["panel.border"],
            Slot::StatusBarBackground => &["statusBar.background"],
            Slot::StatusBarForeground => &["statusBar.foreground"],
            Slot::StatusBarBorder => &["statusBar.border"],
            Slot::TabBarBackground => &["editorGroupHeader.tabsBackground"],
            Slot::TabActiveBackground => &["tab.activeBackground"],
            Slot::TabActiveForeground => &["tab.activeForeground"],
            Slot::TabInactiveBackground => &["tab.inactiveBackground"],
            Slot::TabInactiveForeground => &["tab.inactiveForeground"],
            Slot::TabBorder => &["tab.border"],
            Slot::ListActiveSelectionBackground => &["list.activeSelectionBackground"],
            Slot::ListActiveSelectionForeground => &["list.activeSelectionForeground"],
            Slot::ListInactiveSelectionBackground => &["list.inactiveSelectionBackground"],
            Slot::ListHoverBackground => &["list.hoverBackground"],
            Slot::ListFocusOutline => &["list.focusOutline"],
            Slot::InputBackground => &["input.background"],
            Slot::InputForeground => &["input.foreground"],
            Slot::InputBorder => &["input.border"],
            Slot::InputPlaceholder => &["input.placeholderForeground"],
            Slot::ButtonBackground => &["button.background"],
            Slot::ButtonForeground => &["button.foreground"],
            Slot::ButtonHoverBackground => &["button.hoverBackground"],
            Slot::BadgeBackground => &["badge.background"],
            Slot::BadgeForeground => &["badge.foreground"],
            Slot::ScrollbarSlider => &["scrollbarSlider.background"],
            Slot::ScrollbarSliderHover => &["scrollbarSlider.hoverBackground"],
            Slot::ScrollbarSliderActive => &["scrollbarSlider.activeBackground"],
            Slot::DropdownBackground => &["dropdown.background"],
            Slot::DropdownForeground => &["dropdown.foreground"],
            Slot::DropdownBorder => &["dropdown.border"],
            Slot::MenuBackground => &["menu.background"],
            Slot::MenuForeground => &["menu.foreground"],
            Slot::MenuSelectionBackground => &["menu.selectionBackground"],
            Slot::WidgetBackground => &["editorWidget.background"],
            Slot::WidgetBorder => &["editorWidget.border"],
            Slot::HoverBackground => &["editorHoverWidget.background"],
            Slot::SuggestBackground => &["editorSuggestWidget.background"],
            Slot::SuggestSelectedBackground => &["editorSuggestWidget.selectedBackground"],
            Slot::NotificationBackground => &["notifications.background"],
            Slot::NotificationForeground => &["notifications.foreground"],
            Slot::TerminalBackground => &["terminal.background"],
            Slot::TerminalForeground => &["terminal.foreground"],
            Slot::TerminalCursor => &["terminalCursor.foreground"],
            Slot::TerminalSelection => &["terminal.selectionBackground"],
            Slot::TerminalAnsiBlack => &["terminal.ansiBlack"],
            Slot::TerminalAnsiRed => &["terminal.ansiRed"],
            Slot::TerminalAnsiGreen => &["terminal.ansiGreen"],
            Slot::TerminalAnsiYellow => &["terminal.ansiYellow"],
            Slot::TerminalAnsiBlue => &["terminal.ansiBlue"],
            Slot::TerminalAnsiMagenta => &["terminal.ansiMagenta"],
            Slot::TerminalAnsiCyan => &["terminal.ansiCyan"],
            Slot::TerminalAnsiWhite => &["terminal.ansiWhite"],
            Slot::TerminalAnsiBrightBlack => &["terminal.ansiBrightBlack"],
            Slot::TerminalAnsiBrightRed => &["terminal.ansiBrightRed"],
            Slot::TerminalAnsiBrightGreen => &["terminal.ansiBrightGreen"],
            Slot::TerminalAnsiBrightYellow => &["terminal.ansiBrightYellow"],
            Slot::TerminalAnsiBrightBlue => &["terminal.ansiBrightBlue"],
            Slot::TerminalAnsiBrightMagenta => &["terminal.ansiBrightMagenta"],
            Slot::TerminalAnsiBrightCyan => &["terminal.ansiBrightCyan"],
            Slot::TerminalAnsiBrightWhite => &["terminal.ansiBrightWhite"],
        }
    }
}

impl Serialize for Slot {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Highlight names and the TextMate scopes that style them, most specific
/// first. Each scope is matched alone, as the innermost scope of a token
/// with no enclosing scopes: rules that need parent scopes
/// (`meta.tag string`) are for a TextMate tokenizer, not for this table.
const SYNTAX_SCOPES: &[(&str, &[&str])] = &[
    ("attribute", &["entity.other.attribute-name"]),
    (
        "boolean",
        &["constant.language.boolean", "constant.language"],
    ),
    ("comment", &["comment"]),
    ("comment.doc", &["comment.block.documentation", "comment"]),
    ("constant", &["variable.other.constant", "constant"]),
    (
        "constructor",
        &[
            "entity.name.function.constructor",
            "entity.name.class",
            "support.class",
        ],
    ),
    ("embedded", &["meta.embedded"]),
    ("emphasis", &["markup.italic"]),
    ("emphasis.strong", &["markup.bold"]),
    ("enum", &["entity.name.type.enum", "entity.name.type"]),
    ("function", &["entity.name.function", "support.function"]),
    (
        "function.builtin",
        &["support.function.builtin", "support.function"],
    ),
    (
        "function.method",
        &["entity.name.function.member", "entity.name.function"],
    ),
    ("keyword", &["keyword.control", "keyword", "storage.type"]),
    ("label", &["entity.name.label"]),
    ("link_text", &["string.other.link", "markup.underline.link"]),
    ("link_uri", &["markup.underline.link"]),
    ("number", &["constant.numeric"]),
    ("operator", &["keyword.operator"]),
    (
        "property",
        &[
            "variable.other.property",
            "support.type.property-name",
            "variable.other.object.property",
        ],
    ),
    ("punctuation", &["punctuation"]),
    (
        "punctuation.bracket",
        &["punctuation.bracket", "meta.brace", "punctuation"],
    ),
    (
        "punctuation.delimiter",
        &[
            "punctuation.separator",
            "punctuation.terminator",
            "punctuation",
        ],
    ),
    ("string", &["string"]),
    ("string.escape", &["constant.character.escape"]),
    ("string.regex", &["string.regexp"]),
    ("string.special", &["string.other", "constant.other.symbol"]),
    ("tag", &["entity.name.tag"]),
    ("title", &["markup.heading", "entity.name.section"]),
    (
        "type",
        &["entity.name.type", "support.type", "storage.type"],
    ),
    ("type.builtin", &["support.type.primitive", "support.type"]),
    ("variable", &["variable.other.readwrite", "variable"]),
    ("variable.builtin", &["variable.language"]),
    ("variable.parameter", &["variable.parameter"]),
];

/// How a highlight name is drawn.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct SyntaxStyle {
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub italic: bool,
    pub bold: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// The scope of the table that the theme styles (not necessarily the
    /// selector of the rule that styled it: `constant` styles
    /// `constant.language.boolean`).
    pub scope: String,
}

/// How many of the theme's colors this editor theme uses (docs/PLAN.md §16:
/// "312 / 326 color IDs mapped").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Coverage {
    /// Color ids the theme sets.
    pub theme_colors: usize,
    /// Of those, the ids some slot reads, including an older id a newer
    /// one of the same slot overrides.
    pub mapped: usize,
    /// The others: surfaces this editor does not have.
    pub unmapped: Vec<String>,
    /// Slots the theme filled, out of [`Slot::ALL`].
    pub slots_filled: usize,
}

/// A VS Code color theme translated for any editor.
#[derive(Debug, Clone, Serialize)]
pub struct EditorTheme {
    pub name: String,
    pub appearance: Appearance,
    pub colors: BTreeMap<Slot, Color>,
    pub syntax: BTreeMap<String, SyntaxStyle>,
    /// Style of text no scope styles.
    pub syntax_default: SyntaxStyle,
    pub coverage: Coverage,
}

fn style(style: crate::textmate::Style, scope: &str) -> SyntaxStyle {
    let font = style.font_style.unwrap_or(FontStyle::NONE);
    SyntaxStyle {
        color: style.foreground,
        background: style.background,
        italic: font.contains(FontStyle::ITALIC),
        bold: font.contains(FontStyle::BOLD),
        underline: font.contains(FontStyle::UNDERLINE),
        strikethrough: font.contains(FontStyle::STRIKETHROUGH),
        scope: scope.to_string(),
    }
}

impl EditorTheme {
    pub fn from_color_theme(theme: &ColorTheme) -> Self {
        let appearance = match theme.ui_theme {
            UiTheme::Light => Appearance::Light,
            UiTheme::Dark => Appearance::Dark,
            UiTheme::HighContrastLight => Appearance::HighContrastLight,
            UiTheme::HighContrastDark => Appearance::HighContrastDark,
        };
        let mut colors = BTreeMap::new();
        let mut read = BTreeSet::new();
        for &slot in Slot::ALL {
            for id in slot.vscode_ids() {
                read.insert(*id);
            }
            if let Some(color) = slot
                .vscode_ids()
                .iter()
                .find_map(|id| theme.colors.get(*id))
            {
                colors.insert(slot, *color);
            }
        }
        let unmapped: Vec<String> = theme
            .colors
            .keys()
            .filter(|id| !read.contains(id.as_str()))
            .cloned()
            .collect();
        let coverage = Coverage {
            theme_colors: theme.colors.len(),
            mapped: theme.colors.len() - unmapped.len(),
            unmapped,
            slots_filled: colors.len(),
        };

        // A name takes the first of its scopes the theme gives a color to.
        let mut syntax = BTreeMap::new();
        for (name, scopes) in SYNTAX_SCOPES {
            let found = scopes.iter().find_map(|scope| {
                let resolved = theme.token_theme.matching(&[scope]);
                resolved
                    .foreground
                    .is_some()
                    .then(|| style(resolved, scope))
            });
            if let Some(found) = found {
                syntax.insert(name.to_string(), found);
            }
        }
        EditorTheme {
            name: theme.label.clone(),
            appearance,
            colors,
            syntax,
            syntax_default: style(theme.token_theme.defaults(), ""),
            coverage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_theme::ColorTheme;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn theme_from(json: &str) -> ColorTheme {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "native-osscode-editor-theme-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("t.json"), json).unwrap();
        let theme = ColorTheme::load(
            &dir,
            &serde_json::json!({ "label": "T", "uiTheme": "vs", "path": "./t.json" }),
        )
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        theme
    }

    fn slot(theme: &EditorTheme, slot: Slot) -> Option<String> {
        theme.colors.get(&slot).map(ToString::to_string)
    }

    #[test]
    fn maps_vscode_colors_onto_editor_surfaces() {
        let theme = EditorTheme::from_color_theme(&theme_from(
            r##"{ "colors": {
                "editor.background": "#ffffff",
                "editorIndentGuide.background": "#aaaaaa",
                "terminal.ansiRed": "#ff0000",
                "somethingThisEditorHasNot": "#123456"
            } }"##,
        ));
        assert_eq!(theme.appearance, Appearance::Light);
        assert_eq!(
            slot(&theme, Slot::EditorBackground).as_deref(),
            Some("#ffffff")
        );
        // The pre-1.84 id still fills the slot.
        assert_eq!(
            slot(&theme, Slot::EditorIndentGuide).as_deref(),
            Some("#aaaaaa")
        );
        assert_eq!(
            slot(&theme, Slot::TerminalAnsiRed).as_deref(),
            Some("#ff0000")
        );
        assert_eq!(theme.coverage.theme_colors, 4);
        assert_eq!(theme.coverage.mapped, 3);
        assert_eq!(
            theme.coverage.unmapped,
            vec!["somethingThisEditorHasNot".to_string()]
        );
    }

    #[test]
    fn the_deprecated_active_line_number_id_still_fills_its_slot() {
        // editorColorRegistry.ts: the new id defaults to the deprecated one.
        let theme = EditorTheme::from_color_theme(&theme_from(
            r##"{ "colors": { "editorActiveLineNumber.foreground": "#c6c6c6" } }"##,
        ));
        assert_eq!(
            slot(&theme, Slot::EditorLineNumberActive).as_deref(),
            Some("#c6c6c6")
        );
    }

    #[test]
    fn the_newer_id_wins_over_its_fallback() {
        let theme = EditorTheme::from_color_theme(&theme_from(
            r##"{ "colors": { "editorIndentGuide.background": "#aaaaaa", "editorIndentGuide.background1": "#bbbbbb" } }"##,
        ));
        assert_eq!(
            slot(&theme, Slot::EditorIndentGuide).as_deref(),
            Some("#bbbbbb")
        );
        assert_eq!(theme.coverage.mapped, 2, "both are read");
    }

    #[test]
    fn resolves_syntax_styles_from_textmate_scopes() {
        let theme = EditorTheme::from_color_theme(&theme_from(
            r##"{ "colors": { "editor.foreground": "#123456" }, "tokenColors": [
                { "settings": { "foreground": "#ff0000" } },
                { "scope": "comment", "settings": { "foreground": "#888888", "fontStyle": "italic" } },
                { "scope": "storage.type", "settings": { "foreground": "#aa00aa" } },
                { "scope": "support.function", "settings": { "foreground": "#0000aa", "fontStyle": "bold" } }
            ] }"##,
        ));
        let comment = &theme.syntax["comment"];
        assert_eq!(
            comment.color.map(|c| c.to_string()).as_deref(),
            Some("#888888")
        );
        assert!(comment.italic && !comment.bold);
        assert_eq!(comment.scope, "comment");
        // `keyword` falls back to `storage.type`; `function` to `support.function`.
        assert_eq!(theme.syntax["keyword"].scope, "storage.type");
        assert_eq!(theme.syntax["function"].scope, "support.function");
        assert!(theme.syntax["function"].bold);
        // A name no scope of the theme styles is left to the editor.
        assert!(!theme.syntax.contains_key("tag"));
        // VS Code ignores rules without scope and makes the default from
        // `editor.foreground`, and `editor.background`'s default for `vs`.
        assert_eq!(
            theme.syntax_default.color.map(|c| c.to_string()).as_deref(),
            Some("#123456")
        );
        assert_eq!(
            theme
                .syntax_default
                .background
                .map(|c| c.to_string())
                .as_deref(),
            Some("#ffffff")
        );
    }

    #[test]
    fn every_slot_has_a_name_and_ids() {
        for slot in Slot::ALL {
            assert!(!slot.vscode_ids().is_empty(), "{slot:?}");
            assert!(!slot.name().is_empty());
        }
        assert!(Slot::ALL.len() > 80, "{}", Slot::ALL.len());
    }

    #[test]
    fn catppuccin_mocha_from_the_real_vsix() {
        use native_osscode_manifest::Manifest;
        use native_osscode_vsix::{IfInstalled, Installer, Vsix};
        let vsix = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix");
        let extensions = std::env::temp_dir().join(format!(
            "native-osscode-editor-theme-catppuccin-{}",
            std::process::id()
        ));
        let installed = Installer::new(&extensions)
            .install(&Vsix::open(&vsix).unwrap(), IfInstalled::Replace)
            .unwrap();
        let manifest = Manifest::load(&installed.location).unwrap();
        let themes: Vec<EditorTheme> = manifest.contributes["themes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|contribution| {
                EditorTheme::from_color_theme(
                    &ColorTheme::load(&installed.location, contribution).unwrap(),
                )
            })
            .collect();
        std::fs::remove_dir_all(&extensions).unwrap();

        let names: Vec<&str> = themes.iter().map(|theme| theme.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Catppuccin Mocha",
                "Catppuccin Macchiato",
                "Catppuccin Frappé",
                "Catppuccin Latte"
            ]
        );
        let mocha = &themes[0];
        assert_eq!(mocha.appearance, Appearance::Dark);
        // Catppuccin Mocha's published palette: base #1e1e2e, text #cdd6f4.
        assert_eq!(
            slot(mocha, Slot::EditorBackground).as_deref(),
            Some("#1e1e2e")
        );
        assert_eq!(
            slot(mocha, Slot::EditorForeground).as_deref(),
            Some("#cdd6f4")
        );
        assert!(mocha.syntax.contains_key("comment"));
        assert_eq!(
            mocha.syntax_default.color.map(|c| c.to_string()).as_deref(),
            Some("#cdd6f4")
        );
        assert_eq!(
            mocha
                .syntax_default
                .background
                .map(|c| c.to_string())
                .as_deref(),
            Some("#1e1e2e")
        );
        assert!(mocha.syntax.contains_key("keyword"));
        assert!(mocha.coverage.mapped > 50, "{:?}", mocha.coverage);
        assert!(
            mocha.coverage.mapped < mocha.coverage.theme_colors,
            "{:?}",
            mocha.coverage
        );
    }
}
