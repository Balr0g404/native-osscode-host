//! Product icon themes (`contributes.productIconThemes`): the glyphs of
//! the editor's own UI (views, actions, debug toolbar, symbols...), loaded
//! as `productIconThemeData.ts` does and resolved through VS Code's icon
//! registry, where an icon a theme does not define falls back to the icon
//! it defaults to (`explorer-view-icon` → `files`).

use crate::css;
use crate::file_icon_theme::FontSource;
use crate::icon_registry::{CODICONS, REGISTERED};
use crate::ordered::Json;
use crate::paths::{read, resolve};
use crate::ThemeError;
use native_osscode_manifest::parse_jsonc_to;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// A font of the theme, as VS Code keeps it after checking it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProductIconFont {
    pub weight: Option<String>,
    pub style: Option<String>,
    pub sources: Vec<FontSource>,
}

/// A glyph: `character` drawn with the font `font_id` of
/// [`ProductIconTheme::fonts`]. `character` is empty where VS Code's style
/// sheet cannot hold the theme's (see the diagnostics).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProductIcon {
    pub character: String,
    pub font_id: String,
}

/// UI icons an editor draws itself, each tied to the VS Code icon id that
/// VS Code uses for it; a theme can style it through that id or the ids
/// it defaults to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NativeProductIcon {
    ViewExplorer,
    ViewSearch,
    ViewSourceControl,
    ViewRunAndDebug,
    ViewExtensions,
    ViewOutline,
    ViewTimeline,
    ViewProblems,
    ViewOutput,
    ViewDebugConsole,
    ViewTerminal,
    ViewBreakpoints,
    ViewComments,
    ViewRemoteExplorer,
    ViewChat,
    Accounts,
    Manage,
    TreeItemExpanded,
    TreeItemLoading,
    ViewPaneExpanded,
    ViewPaneCollapsed,
    CollapseAll,
    Refresh,
    NewFile,
    NewFolder,
    Filter,
    More,
    Close,
    Add,
    Edit,
    Trash,
    Check,
    Copy,
    SplitEditor,
    Pin,
    Pinned,
    GoBack,
    GoForward,
    BreadcrumbSeparator,
    FoldingExpanded,
    FoldingCollapsed,
    Lightbulb,
    PanelClose,
    PanelMaximize,
    ToggleSidebar,
    TogglePanel,
    FindPrevious,
    FindNext,
    FindSelection,
    FindExpanded,
    FindCollapsed,
    Replace,
    ReplaceAll,
    CaseSensitive,
    WholeWord,
    Regex,
    Error,
    Warning,
    Info,
    Notifications,
    NotificationsDoNotDisturb,
    NotificationClose,
    GitBranch,
    Sync,
    Remote,
    DebugStart,
    DebugContinue,
    DebugPause,
    DebugStepOver,
    DebugStepInto,
    DebugStepOut,
    DebugRestart,
    DebugStop,
    DebugDisconnect,
    Breakpoint,
    BreakpointDisabled,
    BreakpointUnverified,
    BreakpointConditional,
    Logpoint,
    StackFrame,
    StackFrameFocused,
    TerminalNew,
    TerminalKill,
    SymbolFile,
    SymbolModule,
    SymbolNamespace,
    SymbolClass,
    SymbolMethod,
    SymbolProperty,
    SymbolField,
    SymbolConstructor,
    SymbolEnum,
    SymbolEnumMember,
    SymbolInterface,
    SymbolFunction,
    SymbolVariable,
    SymbolConstant,
    SymbolString,
    SymbolKeyword,
    SymbolSnippet,
    SymbolStruct,
    SymbolEvent,
    SymbolOperator,
    SymbolTypeParameter,
}

impl NativeProductIcon {
    pub const ALL: &'static [NativeProductIcon] = &[
        NativeProductIcon::ViewExplorer,
        NativeProductIcon::ViewSearch,
        NativeProductIcon::ViewSourceControl,
        NativeProductIcon::ViewRunAndDebug,
        NativeProductIcon::ViewExtensions,
        NativeProductIcon::ViewOutline,
        NativeProductIcon::ViewTimeline,
        NativeProductIcon::ViewProblems,
        NativeProductIcon::ViewOutput,
        NativeProductIcon::ViewDebugConsole,
        NativeProductIcon::ViewTerminal,
        NativeProductIcon::ViewBreakpoints,
        NativeProductIcon::ViewComments,
        NativeProductIcon::ViewRemoteExplorer,
        NativeProductIcon::ViewChat,
        NativeProductIcon::Accounts,
        NativeProductIcon::Manage,
        NativeProductIcon::TreeItemExpanded,
        NativeProductIcon::TreeItemLoading,
        NativeProductIcon::ViewPaneExpanded,
        NativeProductIcon::ViewPaneCollapsed,
        NativeProductIcon::CollapseAll,
        NativeProductIcon::Refresh,
        NativeProductIcon::NewFile,
        NativeProductIcon::NewFolder,
        NativeProductIcon::Filter,
        NativeProductIcon::More,
        NativeProductIcon::Close,
        NativeProductIcon::Add,
        NativeProductIcon::Edit,
        NativeProductIcon::Trash,
        NativeProductIcon::Check,
        NativeProductIcon::Copy,
        NativeProductIcon::SplitEditor,
        NativeProductIcon::Pin,
        NativeProductIcon::Pinned,
        NativeProductIcon::GoBack,
        NativeProductIcon::GoForward,
        NativeProductIcon::BreadcrumbSeparator,
        NativeProductIcon::FoldingExpanded,
        NativeProductIcon::FoldingCollapsed,
        NativeProductIcon::Lightbulb,
        NativeProductIcon::PanelClose,
        NativeProductIcon::PanelMaximize,
        NativeProductIcon::ToggleSidebar,
        NativeProductIcon::TogglePanel,
        NativeProductIcon::FindPrevious,
        NativeProductIcon::FindNext,
        NativeProductIcon::FindSelection,
        NativeProductIcon::FindExpanded,
        NativeProductIcon::FindCollapsed,
        NativeProductIcon::Replace,
        NativeProductIcon::ReplaceAll,
        NativeProductIcon::CaseSensitive,
        NativeProductIcon::WholeWord,
        NativeProductIcon::Regex,
        NativeProductIcon::Error,
        NativeProductIcon::Warning,
        NativeProductIcon::Info,
        NativeProductIcon::Notifications,
        NativeProductIcon::NotificationsDoNotDisturb,
        NativeProductIcon::NotificationClose,
        NativeProductIcon::GitBranch,
        NativeProductIcon::Sync,
        NativeProductIcon::Remote,
        NativeProductIcon::DebugStart,
        NativeProductIcon::DebugContinue,
        NativeProductIcon::DebugPause,
        NativeProductIcon::DebugStepOver,
        NativeProductIcon::DebugStepInto,
        NativeProductIcon::DebugStepOut,
        NativeProductIcon::DebugRestart,
        NativeProductIcon::DebugStop,
        NativeProductIcon::DebugDisconnect,
        NativeProductIcon::Breakpoint,
        NativeProductIcon::BreakpointDisabled,
        NativeProductIcon::BreakpointUnverified,
        NativeProductIcon::BreakpointConditional,
        NativeProductIcon::Logpoint,
        NativeProductIcon::StackFrame,
        NativeProductIcon::StackFrameFocused,
        NativeProductIcon::TerminalNew,
        NativeProductIcon::TerminalKill,
        NativeProductIcon::SymbolFile,
        NativeProductIcon::SymbolModule,
        NativeProductIcon::SymbolNamespace,
        NativeProductIcon::SymbolClass,
        NativeProductIcon::SymbolMethod,
        NativeProductIcon::SymbolProperty,
        NativeProductIcon::SymbolField,
        NativeProductIcon::SymbolConstructor,
        NativeProductIcon::SymbolEnum,
        NativeProductIcon::SymbolEnumMember,
        NativeProductIcon::SymbolInterface,
        NativeProductIcon::SymbolFunction,
        NativeProductIcon::SymbolVariable,
        NativeProductIcon::SymbolConstant,
        NativeProductIcon::SymbolString,
        NativeProductIcon::SymbolKeyword,
        NativeProductIcon::SymbolSnippet,
        NativeProductIcon::SymbolStruct,
        NativeProductIcon::SymbolEvent,
        NativeProductIcon::SymbolOperator,
        NativeProductIcon::SymbolTypeParameter,
    ];

    /// Stable dotted name (`view.explorer`, `debug.step_over`).
    pub fn name(self) -> &'static str {
        match self {
            NativeProductIcon::ViewExplorer => "view.explorer",
            NativeProductIcon::ViewSearch => "view.search",
            NativeProductIcon::ViewSourceControl => "view.source_control",
            NativeProductIcon::ViewRunAndDebug => "view.run_and_debug",
            NativeProductIcon::ViewExtensions => "view.extensions",
            NativeProductIcon::ViewOutline => "view.outline",
            NativeProductIcon::ViewTimeline => "view.timeline",
            NativeProductIcon::ViewProblems => "view.problems",
            NativeProductIcon::ViewOutput => "view.output",
            NativeProductIcon::ViewDebugConsole => "view.debug_console",
            NativeProductIcon::ViewTerminal => "view.terminal",
            NativeProductIcon::ViewBreakpoints => "view.breakpoints",
            NativeProductIcon::ViewComments => "view.comments",
            NativeProductIcon::ViewRemoteExplorer => "view.remote_explorer",
            NativeProductIcon::ViewChat => "view.chat",
            NativeProductIcon::Accounts => "activity.accounts",
            NativeProductIcon::Manage => "activity.manage",
            NativeProductIcon::TreeItemExpanded => "tree.item_expanded",
            NativeProductIcon::TreeItemLoading => "tree.item_loading",
            NativeProductIcon::ViewPaneExpanded => "pane.expanded",
            NativeProductIcon::ViewPaneCollapsed => "pane.collapsed",
            NativeProductIcon::CollapseAll => "action.collapse_all",
            NativeProductIcon::Refresh => "action.refresh",
            NativeProductIcon::NewFile => "action.new_file",
            NativeProductIcon::NewFolder => "action.new_folder",
            NativeProductIcon::Filter => "action.filter",
            NativeProductIcon::More => "action.more",
            NativeProductIcon::Close => "action.close",
            NativeProductIcon::Add => "action.add",
            NativeProductIcon::Edit => "action.edit",
            NativeProductIcon::Trash => "action.trash",
            NativeProductIcon::Check => "action.check",
            NativeProductIcon::Copy => "action.copy",
            NativeProductIcon::SplitEditor => "editor.split",
            NativeProductIcon::Pin => "editor.pin",
            NativeProductIcon::Pinned => "editor.pinned",
            NativeProductIcon::GoBack => "editor.go_back",
            NativeProductIcon::GoForward => "editor.go_forward",
            NativeProductIcon::BreadcrumbSeparator => "editor.breadcrumb_separator",
            NativeProductIcon::FoldingExpanded => "editor.folding_expanded",
            NativeProductIcon::FoldingCollapsed => "editor.folding_collapsed",
            NativeProductIcon::Lightbulb => "editor.lightbulb",
            NativeProductIcon::PanelClose => "panel.close",
            NativeProductIcon::PanelMaximize => "panel.maximize",
            NativeProductIcon::ToggleSidebar => "layout.sidebar_left",
            NativeProductIcon::TogglePanel => "layout.panel",
            NativeProductIcon::FindPrevious => "find.previous",
            NativeProductIcon::FindNext => "find.next",
            NativeProductIcon::FindSelection => "find.in_selection",
            NativeProductIcon::FindExpanded => "find.expanded",
            NativeProductIcon::FindCollapsed => "find.collapsed",
            NativeProductIcon::Replace => "find.replace",
            NativeProductIcon::ReplaceAll => "find.replace_all",
            NativeProductIcon::CaseSensitive => "find.case_sensitive",
            NativeProductIcon::WholeWord => "find.whole_word",
            NativeProductIcon::Regex => "find.regex",
            NativeProductIcon::Error => "status.error",
            NativeProductIcon::Warning => "status.warning",
            NativeProductIcon::Info => "status.info",
            NativeProductIcon::Notifications => "status.notifications",
            NativeProductIcon::NotificationsDoNotDisturb => "status.notifications_do_not_disturb",
            NativeProductIcon::NotificationClose => "notification.close",
            NativeProductIcon::GitBranch => "status.git_branch",
            NativeProductIcon::Sync => "status.sync",
            NativeProductIcon::Remote => "status.remote",
            NativeProductIcon::DebugStart => "debug.start",
            NativeProductIcon::DebugContinue => "debug.continue",
            NativeProductIcon::DebugPause => "debug.pause",
            NativeProductIcon::DebugStepOver => "debug.step_over",
            NativeProductIcon::DebugStepInto => "debug.step_into",
            NativeProductIcon::DebugStepOut => "debug.step_out",
            NativeProductIcon::DebugRestart => "debug.restart",
            NativeProductIcon::DebugStop => "debug.stop",
            NativeProductIcon::DebugDisconnect => "debug.disconnect",
            NativeProductIcon::Breakpoint => "debug.breakpoint",
            NativeProductIcon::BreakpointDisabled => "debug.breakpoint_disabled",
            NativeProductIcon::BreakpointUnverified => "debug.breakpoint_unverified",
            NativeProductIcon::BreakpointConditional => "debug.breakpoint_conditional",
            NativeProductIcon::Logpoint => "debug.logpoint",
            NativeProductIcon::StackFrame => "debug.stack_frame",
            NativeProductIcon::StackFrameFocused => "debug.stack_frame_focused",
            NativeProductIcon::TerminalNew => "terminal.new",
            NativeProductIcon::TerminalKill => "terminal.kill",
            NativeProductIcon::SymbolFile => "symbol.file",
            NativeProductIcon::SymbolModule => "symbol.module",
            NativeProductIcon::SymbolNamespace => "symbol.namespace",
            NativeProductIcon::SymbolClass => "symbol.class",
            NativeProductIcon::SymbolMethod => "symbol.method",
            NativeProductIcon::SymbolProperty => "symbol.property",
            NativeProductIcon::SymbolField => "symbol.field",
            NativeProductIcon::SymbolConstructor => "symbol.constructor",
            NativeProductIcon::SymbolEnum => "symbol.enum",
            NativeProductIcon::SymbolEnumMember => "symbol.enum_member",
            NativeProductIcon::SymbolInterface => "symbol.interface",
            NativeProductIcon::SymbolFunction => "symbol.function",
            NativeProductIcon::SymbolVariable => "symbol.variable",
            NativeProductIcon::SymbolConstant => "symbol.constant",
            NativeProductIcon::SymbolString => "symbol.string",
            NativeProductIcon::SymbolKeyword => "symbol.keyword",
            NativeProductIcon::SymbolSnippet => "symbol.snippet",
            NativeProductIcon::SymbolStruct => "symbol.struct",
            NativeProductIcon::SymbolEvent => "symbol.event",
            NativeProductIcon::SymbolOperator => "symbol.operator",
            NativeProductIcon::SymbolTypeParameter => "symbol.type_parameter",
        }
    }

    /// The VS Code icon id (a codicon or a registered icon).
    pub fn vscode_id(self) -> &'static str {
        match self {
            NativeProductIcon::ViewExplorer => "explorer-view-icon",
            NativeProductIcon::ViewSearch => "search-view-icon",
            NativeProductIcon::ViewSourceControl => "source-control-view-icon",
            NativeProductIcon::ViewRunAndDebug => "run-view-icon",
            NativeProductIcon::ViewExtensions => "extensions-view-icon",
            NativeProductIcon::ViewOutline => "outline-view-icon",
            NativeProductIcon::ViewTimeline => "timeline-view-icon",
            NativeProductIcon::ViewProblems => "markers-view-icon",
            NativeProductIcon::ViewOutput => "output-view-icon",
            NativeProductIcon::ViewDebugConsole => "debug-console-view-icon",
            NativeProductIcon::ViewTerminal => "terminal-view-icon",
            NativeProductIcon::ViewBreakpoints => "breakpoints-view-icon",
            NativeProductIcon::ViewComments => "comments-view-icon",
            NativeProductIcon::ViewRemoteExplorer => "remote-explorer-view-icon",
            NativeProductIcon::ViewChat => "chat-view-icon",
            NativeProductIcon::Accounts => "accounts-view-bar-icon",
            NativeProductIcon::Manage => "settings-view-bar-icon",
            NativeProductIcon::TreeItemExpanded => "tree-item-expanded",
            NativeProductIcon::TreeItemLoading => "tree-item-loading",
            NativeProductIcon::ViewPaneExpanded => "view-pane-container-expanded",
            NativeProductIcon::ViewPaneCollapsed => "view-pane-container-collapsed",
            NativeProductIcon::CollapseAll => "collapse-all",
            NativeProductIcon::Refresh => "refresh",
            NativeProductIcon::NewFile => "new-file",
            NativeProductIcon::NewFolder => "new-folder",
            NativeProductIcon::Filter => "filter",
            NativeProductIcon::More => "toolbar-more",
            NativeProductIcon::Close => "close",
            NativeProductIcon::Add => "add",
            NativeProductIcon::Edit => "edit",
            NativeProductIcon::Trash => "trash",
            NativeProductIcon::Check => "check",
            NativeProductIcon::Copy => "copy",
            NativeProductIcon::SplitEditor => "split-horizontal",
            NativeProductIcon::Pin => "pin",
            NativeProductIcon::Pinned => "pinned",
            NativeProductIcon::GoBack => "arrow-left",
            NativeProductIcon::GoForward => "arrow-right",
            NativeProductIcon::BreadcrumbSeparator => "breadcrumb-separator",
            NativeProductIcon::FoldingExpanded => "folding-expanded",
            NativeProductIcon::FoldingCollapsed => "folding-collapsed",
            NativeProductIcon::Lightbulb => "gutter-lightbulb",
            NativeProductIcon::PanelClose => "panel-close",
            NativeProductIcon::PanelMaximize => "panel-maximize",
            NativeProductIcon::ToggleSidebar => "panel-left",
            NativeProductIcon::TogglePanel => "panel-bottom",
            NativeProductIcon::FindPrevious => "find-previous-match",
            NativeProductIcon::FindNext => "find-next-match",
            NativeProductIcon::FindSelection => "find-selection",
            NativeProductIcon::FindExpanded => "find-expanded",
            NativeProductIcon::FindCollapsed => "find-collapsed",
            NativeProductIcon::Replace => "find-replace",
            NativeProductIcon::ReplaceAll => "find-replace-all",
            NativeProductIcon::CaseSensitive => "case-sensitive",
            NativeProductIcon::WholeWord => "whole-word",
            NativeProductIcon::Regex => "regex",
            NativeProductIcon::Error => "error",
            NativeProductIcon::Warning => "warning",
            NativeProductIcon::Info => "info",
            NativeProductIcon::Notifications => "bell",
            NativeProductIcon::NotificationsDoNotDisturb => "notifications-do-not-disturb",
            NativeProductIcon::NotificationClose => "notifications-clear",
            NativeProductIcon::GitBranch => "git-branch",
            NativeProductIcon::Sync => "sync",
            NativeProductIcon::Remote => "remote",
            NativeProductIcon::DebugStart => "debug-start",
            NativeProductIcon::DebugContinue => "debug-continue",
            NativeProductIcon::DebugPause => "debug-pause",
            NativeProductIcon::DebugStepOver => "debug-step-over",
            NativeProductIcon::DebugStepInto => "debug-step-into",
            NativeProductIcon::DebugStepOut => "debug-step-out",
            NativeProductIcon::DebugRestart => "debug-restart",
            NativeProductIcon::DebugStop => "debug-stop",
            NativeProductIcon::DebugDisconnect => "debug-disconnect",
            NativeProductIcon::Breakpoint => "debug-breakpoint",
            NativeProductIcon::BreakpointDisabled => "debug-breakpoint-disabled",
            NativeProductIcon::BreakpointUnverified => "debug-breakpoint-unverified",
            NativeProductIcon::BreakpointConditional => "debug-breakpoint-conditional",
            NativeProductIcon::Logpoint => "debug-breakpoint-log",
            NativeProductIcon::StackFrame => "debug-stackframe",
            NativeProductIcon::StackFrameFocused => "debug-stackframe-focused",
            NativeProductIcon::TerminalNew => "terminal-new",
            NativeProductIcon::TerminalKill => "terminal-kill",
            NativeProductIcon::SymbolFile => "symbol-file",
            NativeProductIcon::SymbolModule => "symbol-module",
            NativeProductIcon::SymbolNamespace => "symbol-namespace",
            NativeProductIcon::SymbolClass => "symbol-class",
            NativeProductIcon::SymbolMethod => "symbol-method",
            NativeProductIcon::SymbolProperty => "symbol-property",
            NativeProductIcon::SymbolField => "symbol-field",
            NativeProductIcon::SymbolConstructor => "symbol-constructor",
            NativeProductIcon::SymbolEnum => "symbol-enum",
            NativeProductIcon::SymbolEnumMember => "symbol-enum-member",
            NativeProductIcon::SymbolInterface => "symbol-interface",
            NativeProductIcon::SymbolFunction => "symbol-function",
            NativeProductIcon::SymbolVariable => "symbol-variable",
            NativeProductIcon::SymbolConstant => "symbol-constant",
            NativeProductIcon::SymbolString => "symbol-string",
            NativeProductIcon::SymbolKeyword => "symbol-keyword",
            NativeProductIcon::SymbolSnippet => "symbol-snippet",
            NativeProductIcon::SymbolStruct => "symbol-struct",
            NativeProductIcon::SymbolEvent => "symbol-event",
            NativeProductIcon::SymbolOperator => "symbol-operator",
            NativeProductIcon::SymbolTypeParameter => "symbol-type-parameter",
        }
    }
}

impl Serialize for NativeProductIcon {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Whether VS Code knows `id` as an icon.
pub(crate) fn is_known(id: &str) -> bool {
    CODICONS.binary_search(&id).is_ok() || registered_default(id).is_some()
}

/// The icon a registered (non-codicon) icon defaults to.
fn registered_default(id: &str) -> Option<&'static str> {
    REGISTERED
        .binary_search_by(|(registered, _)| registered.cmp(&id))
        .ok()
        .map(|at| REGISTERED[at].1)
}

/// How much of the theme an editor can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProductIconCoverage {
    /// Icons the theme defines.
    pub definitions: usize,
    /// Of those, ids VS Code does not know (no codicon, no registered icon).
    pub unknown: Vec<String>,
    /// [`NativeProductIcon`]s the theme styles.
    pub native_resolved: usize,
    pub native_total: usize,
}

#[derive(Debug, Clone)]
pub struct ProductIconTheme {
    /// The contribution's `id` (VS Code's settings id).
    pub id: String,
    pub label: String,
    /// Fonts by id.
    pub fonts: BTreeMap<String, ProductIconFont>,
    /// Icons the theme defines, by VS Code icon id.
    pub definitions: BTreeMap<String, ProductIcon>,
    /// VS Code's warnings: ignored fonts, sources and icons.
    pub diagnostics: Vec<String>,
}

fn invalid(path: &Path, message: impl Into<String>) -> ThemeError {
    ThemeError::Invalid {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `fontIdRegex`: `^([\w_-]+)$`.
fn is_font_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| is_word(c) || c == '-')
}

/// `fontWeightRegex`, `^(normal|bold|lighter|bolder|(\d{0-1000}))$`, where
/// `{0-1000}` is no quantifier but literal text.
fn is_font_weight(weight: &str) -> bool {
    matches!(weight, "normal" | "bold" | "lighter" | "bolder")
        || weight
            .strip_suffix("{0-1000}")
            .is_some_and(|digit| digit.len() == 1 && digit.bytes().all(|b| b.is_ascii_digit()))
}

/// `fontStyleRegex`: `^(normal|italic|(oblique[ \w\s-]+))$`.
fn is_font_style(style: &str) -> bool {
    let js_space = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
    matches!(style, "normal" | "italic")
        || style.strip_prefix("oblique").is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| is_word(c) || js_space(c) || c == '-')
        })
}

/// `fontFormatRegex`, `/^woff|woff2|truetype|opentype|embedded-opentype|svg$/`:
/// the anchors only bind the first and last alternatives.
fn is_font_format(format: &str) -> bool {
    format.starts_with("woff")
        || ["woff2", "truetype", "opentype", "embedded-opentype"]
            .iter()
            .any(|name| format.contains(name))
        || format.ends_with("svg")
}

impl ProductIconTheme {
    /// Loads a `contributes.productIconThemes` entry of the extension in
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
                "product icon theme contribution without a string `path`",
            )
        })?;
        let id = text("id").ok_or_else(|| {
            invalid(
                extension_dir,
                "product icon theme contribution without a string `id`",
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
        let fonts = match (document.get("iconDefinitions"), document.get("fonts")) {
            (Some(definitions), Some(Json::Array(fonts)))
                if definitions.truthy() && !fonts.is_empty() =>
            {
                fonts
            }
            _ => return Err(invalid(&file, "must contain iconDefinitions and fonts")),
        };
        let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
        let mut diagnostics = Vec::new();

        let mut sanitized: BTreeMap<String, ProductIconFont> = BTreeMap::new();
        for font in fonts {
            if *font == Json::Null {
                return Err(invalid(
                    &file,
                    "a font is null (VS Code fails to load this theme)",
                ));
            }
            let font_id = font.get("id");
            let Some(font_id) = font_id.and_then(Json::as_str).filter(|id| is_font_id(id)) else {
                diagnostics.push(format!(
                    "Missing or invalid font id '{}'. Skipping font definition.",
                    describe(font.get("id"))
                ));
                continue;
            };
            let weight = font
                .get("weight")
                .and_then(Json::as_str)
                .filter(|w| is_font_weight(w));
            if weight.is_none() {
                diagnostics.push(format!(
                    "Invalid font weight in font '{font_id}'. Ignoring setting."
                ));
            }
            let style = font
                .get("style")
                .and_then(Json::as_str)
                .filter(|s| is_font_style(s));
            if style.is_none() {
                diagnostics.push(format!(
                    "Invalid font style in font '{font_id}'. Ignoring setting."
                ));
            }
            let mut sources = Vec::new();
            if let Some(Json::Array(src)) = font.get("src") {
                for source in src {
                    if *source == Json::Null {
                        return Err(invalid(
                            &file,
                            "a font source is null (VS Code fails to load this theme)",
                        ));
                    }
                    let path = source.get("path").and_then(Json::as_str);
                    let format = source
                        .get("format")
                        .and_then(Json::as_str)
                        .filter(|f| is_font_format(f));
                    match (path, format) {
                        (Some(path), Some(format)) => sources.push(FontSource {
                            path: resolve(extension_dir, &dir, path)?,
                            format: format.to_string(),
                        }),
                        _ => diagnostics.push(format!(
                            "Invalid font source in font '{font_id}'. Ignoring source."
                        )),
                    }
                }
            }
            if sources.is_empty() {
                diagnostics.push(format!(
                    "No valid font source in font '{font_id}'. Ignoring font definition."
                ));
                continue;
            }
            sanitized.insert(
                font_id.to_string(),
                ProductIconFont {
                    weight: weight.map(str::to_string),
                    style: style.map(str::to_string),
                    sources,
                },
            );
        }

        let primary = fonts[0].get("id").and_then(Json::as_str);
        let mut definitions = BTreeMap::new();
        let entries = document
            .get("iconDefinitions")
            .map(Json::entries)
            .unwrap_or_default();
        for (icon_id, definition) in entries {
            if definition == Json::Null {
                return Err(invalid(
                    &file,
                    format!(
                        "icon definition '{icon_id}' is null (VS Code fails to load this theme)"
                    ),
                ));
            }
            let Some(character) = definition.get("fontCharacter").and_then(Json::as_str) else {
                diagnostics.push(format!(
                    "Skipping icon definition '{icon_id}': Needs to be defined (fontCharacter)"
                ));
                continue;
            };
            // `definition.fontId ?? primaryFontId`
            let font_id = match definition.get("fontId") {
                Some(Json::Null) | None => primary,
                Some(other) => other.as_str(),
            };
            let Some(font_id) = font_id.filter(|id| sanitized.contains_key(*id)) else {
                diagnostics.push(format!(
                    "Skipping icon definition '{icon_id}'. Unknown font."
                ));
                continue;
            };
            // VS Code keeps such a definition (so no fallback applies), but
            // its style sheet breaks there: nothing usable is drawn.
            let character = css::string_value(character).unwrap_or_else(|| {
                diagnostics.push(format!(
                    "Icon definition '{icon_id}': its fontCharacter breaks VS Code's style sheet; drawn empty"
                ));
                String::new()
            });
            definitions.insert(
                icon_id,
                ProductIcon {
                    character,
                    font_id: font_id.to_string(),
                },
            );
        }

        Ok(ProductIconTheme {
            id: id.to_string(),
            label,
            fonts: sanitized,
            definitions,
            diagnostics,
        })
    }

    /// `_resolveIconDefinition`: the theme's glyph for a VS Code icon id,
    /// following the icons it defaults to; `None` leaves the editor's own.
    pub fn resolve(&self, id: &str) -> Option<&ProductIcon> {
        let mut definition = self.definitions.get(id);
        let mut defaults = registered_default(id);
        // The registry has no cycles; the bound is for safety only.
        for _ in 0..REGISTERED.len() {
            if definition.is_some() {
                break;
            }
            let next = defaults?;
            if !is_known(next) {
                return None;
            }
            definition = self.definitions.get(next);
            defaults = registered_default(next);
        }
        definition
    }

    pub fn icon(&self, icon: NativeProductIcon) -> Option<&ProductIcon> {
        self.resolve(icon.vscode_id())
    }

    pub fn coverage(&self) -> ProductIconCoverage {
        ProductIconCoverage {
            definitions: self.definitions.len(),
            unknown: self
                .definitions
                .keys()
                .filter(|id| !is_known(id))
                .cloned()
                .collect(),
            native_resolved: NativeProductIcon::ALL
                .iter()
                .filter(|icon| self.icon(**icon).is_some())
                .count(),
            native_total: NativeProductIcon::ALL.len(),
        }
    }
}

/// `String(value)` for messages.
fn describe(value: Option<&Json>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Json::String(text)) => text.clone(),
        Some(Json::Null) => "null".to_string(),
        Some(other) => other.kind().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Extension(PathBuf);

    impl Extension {
        fn new(files: &[(&str, &str)]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-product-icons-{}-{}",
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

        fn load(&self, path: &str) -> Result<ProductIconTheme, ThemeError> {
            ProductIconTheme::load(&self.0, &serde_json::json!({ "id": "test", "path": path }))
        }
    }

    impl Drop for Extension {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn theme(json: &str) -> ProductIconTheme {
        Extension::new(&[("theme/t.json", json)])
            .load("./theme/t.json")
            .unwrap()
    }

    const FONT: &str = r#"{ "id": "icons", "src": [{ "path": "./icons.woff", "format": "woff" }], "weight": "normal", "style": "normal" }"#;

    fn with_definitions(definitions: &str) -> ProductIconTheme {
        theme(&format!(
            r#"{{ "fonts": [{FONT}], "iconDefinitions": {definitions} }}"#
        ))
    }

    fn character(theme: &ProductIconTheme, id: &str) -> Option<String> {
        theme.resolve(id).map(|icon| icon.character.clone())
    }

    #[test]
    fn icons_fall_back_along_vscodes_registry() {
        let theme = with_definitions(
            r#"{ "files": { "fontCharacter": "\\2710" }, "search": { "fontCharacter": "s" },
                 "chevron-right": { "fontCharacter": ">" } }"#,
        );
        // explorer-view-icon defaults to the `files` codicon.
        assert_eq!(
            character(&theme, "explorer-view-icon").as_deref(),
            Some("\u{2710}")
        );
        assert_eq!(character(&theme, "files").as_deref(), Some("\u{2710}"));
        // search-view-icon defaults to `search-large`, not `search`: VS Code
        // leaves it unthemed too.
        assert_eq!(character(&theme, "search-view-icon"), None);
        // folding-manual-collapsed → folding-collapsed → chevron-right.
        assert_eq!(
            character(&theme, "folding-manual-collapsed").as_deref(),
            Some(">")
        );
        assert_eq!(
            theme
                .icon(NativeProductIcon::ViewExplorer)
                .map(|i| i.font_id.as_str()),
            Some("icons")
        );
        assert_eq!(
            theme
                .icon(NativeProductIcon::FoldingCollapsed)
                .map(|i| i.character.as_str()),
            Some(">")
        );
    }

    #[test]
    fn a_definition_css_cannot_hold_still_blocks_the_fallback() {
        // VS Code keeps the definition (its style sheet breaks there), so
        // explorer-view-icon does not fall back to `files`.
        let theme = with_definitions(
            r#"{ "files": { "fontCharacter": "f" }, "explorer-view-icon": { "fontCharacter": "ends\\" } }"#,
        );
        assert_eq!(character(&theme, "explorer-view-icon").as_deref(), Some(""));
        assert!(theme
            .diagnostics
            .iter()
            .any(|d| d.contains("explorer-view-icon")));
    }

    #[test]
    fn a_definition_of_the_registered_id_wins_over_its_default() {
        let theme = with_definitions(
            r#"{ "files": { "fontCharacter": "f" }, "explorer-view-icon": { "fontCharacter": "e" } }"#,
        );
        assert_eq!(
            character(&theme, "explorer-view-icon").as_deref(),
            Some("e")
        );
    }

    #[test]
    fn fonts_are_sanitized_as_vscode_does() {
        let theme = theme(
            r#"{
                "fonts": [
                    { "id": "main", "src": [{ "path": "./a.woff2", "format": "woff2" }, { "path": "./a.ttf", "format": "ttf" }], "weight": "400", "style": "italic" },
                    { "id": "bad id", "src": [{ "path": "./b.woff", "format": "woff" }] },
                    { "id": "nosrc", "src": [{ "path": "./c.ttf", "format": "ttf" }], "weight": "bold", "style": "normal" }
                ],
                "iconDefinitions": {
                    "files": { "fontCharacter": "a" },
                    "search": { "fontCharacter": "b", "fontId": "nosrc" },
                    "close": { "fontId": "main" }
                }
            }"#,
        );
        let main = &theme.fonts["main"];
        assert_eq!(
            main.sources.len(),
            1,
            "`ttf` is not a format VS Code accepts"
        );
        assert_eq!(main.sources[0].path, PathBuf::from("theme/a.woff2"));
        // `fontWeightRegex` is `\d{0-1000}`: a digit then a literal
        // `{0-1000}`, so no number matches.
        assert_eq!(main.weight, None);
        assert_eq!(main.style.as_deref(), Some("italic"));
        assert_eq!(theme.fonts.len(), 1);
        assert_eq!(character(&theme, "files").as_deref(), Some("a"));
        assert_eq!(character(&theme, "search"), None);
        assert_eq!(character(&theme, "close"), None);
        for expected in [
            "font weight",
            "bad id",
            "No valid font source",
            "Unknown font",
            "fontCharacter",
        ] {
            assert!(
                theme.diagnostics.iter().any(|d| d.contains(expected)),
                "{expected}: {:?}",
                theme.diagnostics
            );
        }
    }

    #[test]
    fn documents_vscode_refuses() {
        let extension = Extension::new(&[
            ("list.json", "[]"),
            ("nofonts.json", r#"{ "iconDefinitions": {} }"#),
            (
                "emptyfonts.json",
                r#"{ "fonts": [], "iconDefinitions": {} }"#,
            ),
            ("nodefs.json", &format!(r#"{{ "fonts": [{FONT}] }}"#)),
            (
                "escape.json",
                r#"{ "fonts": [{ "id": "f", "src": [{ "path": "../../x.woff", "format": "woff" }] }], "iconDefinitions": {} }"#,
            ),
        ]);
        for file in [
            "list.json",
            "nofonts.json",
            "emptyfonts.json",
            "nodefs.json",
        ] {
            assert!(extension.load(file).is_err(), "{file}");
        }
        assert!(matches!(
            extension.load("escape.json"),
            Err(ThemeError::OutsideExtension(_))
        ));
    }

    #[test]
    fn coverage_counts_what_the_editor_can_use() {
        let theme = with_definitions(
            r#"{ "files": { "fontCharacter": "a" }, "debug-start": { "fontCharacter": "b" },
                 "not-a-vscode-icon": { "fontCharacter": "c" } }"#,
        );
        let coverage = theme.coverage();
        assert_eq!(coverage.definitions, 3);
        assert_eq!(coverage.unknown, vec!["not-a-vscode-icon".to_string()]);
        assert_eq!(coverage.native_resolved, 2);
        assert_eq!(coverage.native_total, NativeProductIcon::ALL.len());
    }

    #[test]
    fn every_native_icon_is_a_vscode_icon() {
        for icon in NativeProductIcon::ALL {
            assert!(is_known(icon.vscode_id()), "{icon:?}");
            assert!(!icon.name().is_empty());
        }
        assert!(NativeProductIcon::ALL.len() >= 100);
    }

    #[test]
    fn fluent_icons_from_the_fixture() {
        let dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/product-icon-theme");
        let manifest = native_osscode_manifest::Manifest::load(&dir).unwrap();
        let contribution = &manifest.contributes["productIconThemes"][0];
        let theme = ProductIconTheme::load(&dir, contribution).unwrap();
        assert_eq!(theme.label, "Fluent Icons");
        assert!(theme.diagnostics.is_empty(), "{:?}", theme.diagnostics);
        let explorer = theme.icon(NativeProductIcon::ViewExplorer).unwrap();
        assert_eq!(explorer.character, "\u{2710}");
        assert_eq!(
            theme.fonts[&explorer.font_id].sources[0].path,
            PathBuf::from("theme/fluent-icons.ttf")
        );
        assert!(
            theme.coverage().native_resolved > 20,
            "{:?}",
            theme.coverage()
        );
    }
}
