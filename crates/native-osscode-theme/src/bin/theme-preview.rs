//! `theme-preview [--json] [--no-color] <extension folder or .vsix>...`
//!
//! Loads every theme an extension contributes, natively (no Node or Deno),
//! and prints what an editor would get from it (docs/PLAN.md §16, M9):
//! - color themes: how many of the theme's color ids map onto editor
//!   surfaces, swatches of the main ones, the syntax highlight names in
//!   their colors;
//! - file icon themes: the icons of a few typical files and folders;
//! - product icon themes: how many of the editor's own icons they style.
//!
//! Exit status 0 once every theme loaded, 2 on bad usage or when a theme or
//! an extension cannot be loaded (the other themes are still shown).

use native_osscode_manifest::Manifest;
use native_osscode_theme::color::Color;
use native_osscode_theme::color_theme::ColorTheme;
use native_osscode_theme::editor_theme::{Appearance, EditorTheme, Slot};
use native_osscode_theme::file_icon_theme::{FileIcon, FileIconTheme, IconQuery};
use native_osscode_theme::product_icon_theme::{NativeProductIcon, ProductIconTheme};
use native_osscode_vsix::{IfInstalled, Installer, Vsix};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: theme-preview [--json] [--no-color] <extension folder or .vsix>...";

/// The surfaces shown as swatches.
const KEY_SLOTS: &[Slot] = &[
    Slot::EditorBackground,
    Slot::EditorForeground,
    Slot::EditorSelection,
    Slot::EditorLineHighlight,
    Slot::EditorCursor,
    Slot::EditorLineNumber,
    Slot::SidebarBackground,
    Slot::ActivityBarBackground,
    Slot::StatusBarBackground,
    Slot::TabActiveBackground,
    Slot::PanelBackground,
    Slot::DiagnosticError,
    Slot::DiagnosticWarning,
    Slot::TerminalAnsiRed,
    Slot::TerminalAnsiGreen,
    Slot::TerminalAnsiBlue,
];

/// Sample files (name, language id) for icon themes.
const SAMPLE_FILES: &[(&str, Option<&str>)] = &[
    ("package.json", Some("json")),
    ("main.rs", Some("rust")),
    ("index.ts", Some("typescript")),
    ("README.md", Some("markdown")),
    (".gitignore", Some("ignore")),
    ("notes.xyz", None),
];

/// Sample folders: (name, expanded).
const SAMPLE_FOLDERS: &[(&str, bool)] = &[
    ("src", false),
    ("src", true),
    (".github", false),
    ("node_modules", false),
];

/// Product icons shown with their glyph.
const SAMPLE_PRODUCT_ICONS: &[NativeProductIcon] = &[
    NativeProductIcon::ViewExplorer,
    NativeProductIcon::ViewSearch,
    NativeProductIcon::ViewSourceControl,
    NativeProductIcon::ViewRunAndDebug,
    NativeProductIcon::ViewExtensions,
    NativeProductIcon::Manage,
    NativeProductIcon::Close,
    NativeProductIcon::TreeItemExpanded,
    NativeProductIcon::Error,
    NativeProductIcon::Warning,
    NativeProductIcon::DebugStart,
    NativeProductIcon::GitBranch,
];

enum Loaded {
    Color {
        path: String,
        theme: EditorTheme,
        diagnostics: Vec<String>,
    },
    FileIcons {
        path: String,
        theme: FileIconTheme,
    },
    ProductIcons {
        path: String,
        theme: ProductIconTheme,
    },
}

fn main() -> ExitCode {
    let mut json = false;
    let mut color = true;
    let mut paths = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            "--no-color" => color = false,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }

    let mut loaded = Vec::new();
    let mut failed = false;
    for path in &paths {
        match load(path) {
            Ok((themes, errors)) => {
                loaded.extend(themes);
                for error in &errors {
                    eprintln!("{}: {}", path.display(), printable(error));
                }
                failed |= !errors.is_empty();
            }
            Err(error) => {
                eprintln!("{}: {}", path.display(), printable(&error));
                failed = true;
            }
        }
    }
    let output = if json {
        let mut color_themes = Vec::new();
        let mut file_icon_themes = Vec::new();
        let mut product_icon_themes = Vec::new();
        for loaded in &loaded {
            match loaded {
                Loaded::Color { theme, .. } => {
                    color_themes.push(serde_json::to_value(theme).expect("theme serializes"))
                }
                Loaded::FileIcons { theme, .. } => file_icon_themes.push(file_icons_json(theme)),
                Loaded::ProductIcons { theme, .. } => product_icon_themes.push(serde_json::json!({
                    "id": theme.id,
                    "label": theme.label,
                    "fonts": theme.fonts,
                    "definitions": theme.definitions,
                    "coverage": theme.coverage(),
                    "diagnostics": theme.diagnostics,
                })),
            }
        }
        let all = serde_json::json!({
            "color_themes": color_themes,
            "file_icon_themes": file_icon_themes,
            "product_icon_themes": product_icon_themes,
        });
        serde_json::to_string_pretty(&all).expect("themes serialize") + "\n"
    } else {
        let texts: Vec<String> = loaded.iter().map(|loaded| render(loaded, color)).collect();
        texts.join("\n")
    };
    // A reader that stops early (`| head`) is not an error.
    let _ = std::io::stdout().lock().write_all(output.as_bytes());
    if failed {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

/// The themes of an extension folder, or of a .vsix installed into a
/// temporary folder first (the same checks as a real install).
/// The themes that loaded, and why the others did not.
type Themes = (Vec<Loaded>, Vec<String>);

fn load(path: &Path) -> Result<Themes, String> {
    if path
        .extension()
        .is_some_and(|extension| extension == "vsix")
    {
        let vsix = Vsix::open(path).map_err(|error| error.to_string())?;
        let dir =
            TempDir::new().map_err(|error| format!("cannot create a temporary folder: {error}"))?;
        Installer::new(&dir.0)
            .install(&vsix, IfInstalled::Replace)
            .map_err(|error| error.to_string())
            .and_then(|installed| load_folder(&installed.location))
    } else {
        load_folder(path)
    }
}

/// A new folder only this user can enter (another user cannot have put a
/// link in its place), removed when dropped, panics included.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        let mut attempt = 0;
        loop {
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-theme-preview-{}-{nanos}-{attempt}",
                std::process::id()
            ));
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(error)
                    if error.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 =>
                {
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Text from a theme with control characters (terminal escapes) and
/// bidirectional overrides shown as `\u{..}` rather than sent to the
/// terminal.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            let hidden = c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            if hidden {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

fn load_folder(dir: &Path) -> Result<Themes, String> {
    let manifest = Manifest::load(dir).map_err(|error| error.to_string())?;
    let contributions = |point: &str| {
        manifest
            .contributes
            .get(point)
            .and_then(|themes| themes.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let path = |contribution: &serde_json::Value| {
        contribution["path"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let mut loaded = Vec::new();
    let mut errors = Vec::new();
    let all = ["themes", "iconThemes", "productIconThemes"]
        .into_iter()
        .flat_map(|point| contributions(point).into_iter().map(move |c| (point, c)))
        .collect::<Vec<_>>();
    if all.is_empty() {
        return Err("the extension contributes no theme".to_string());
    }
    for (point, contribution) in all {
        let path = path(&contribution);
        let result = match point {
            "themes" => ColorTheme::load(dir, &contribution).map(|theme| Loaded::Color {
                path: path.clone(),
                diagnostics: theme.diagnostics.clone(),
                theme: EditorTheme::from_color_theme(&theme),
            }),
            "iconThemes" => {
                FileIconTheme::load(dir, &contribution).map(|theme| Loaded::FileIcons {
                    path: path.clone(),
                    theme,
                })
            }
            _ => ProductIconTheme::load(dir, &contribution).map(|theme| Loaded::ProductIcons {
                path: path.clone(),
                theme,
            }),
        };
        match result {
            Ok(theme) => loaded.push(theme),
            Err(error) => errors.push(format!("{point} `{path}`: {error}")),
        }
    }
    Ok((loaded, errors))
}

/// The sample items and their icons, under a dark color theme.
fn samples(theme: &FileIconTheme) -> Vec<(String, Option<FileIcon>)> {
    let dark = Appearance::Dark;
    let mut out = Vec::new();
    for (name, language) in SAMPLE_FILES {
        let mut query = IconQuery::file(name);
        if let Some(language) = language {
            query = query.language(language);
        }
        out.push((name.to_string(), theme.icon(&query, dark)));
    }
    for (name, expanded) in SAMPLE_FOLDERS {
        let mut query = IconQuery::folder(name);
        if *expanded {
            query = query.expanded();
        }
        let label = format!("{name}/{}", if *expanded { " (open)" } else { "" });
        out.push((label, theme.icon(&query, dark)));
    }
    out
}

fn file_icons_json(theme: &FileIconTheme) -> serde_json::Value {
    let samples: Vec<serde_json::Value> = samples(theme)
        .into_iter()
        .map(|(item, icon)| serde_json::json!({ "item": item, "icon": icon }))
        .collect();
    serde_json::json!({
        "id": theme.id,
        "label": theme.label,
        "has_file_icons": theme.has_file_icons,
        "has_folder_icons": theme.has_folder_icons,
        "hides_explorer_arrows": theme.hides_explorer_arrows,
        "show_language_mode_icons": theme.show_language_mode_icons,
        "fonts": theme.fonts,
        "samples": samples,
        "diagnostics": theme.diagnostics,
    })
}

fn code_points(text: &str) -> String {
    text.chars()
        .map(|c| format!("U+{:04X}", u32::from(c)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn describe_icon(icon: &Option<FileIcon>, color: bool) -> String {
    let Some(icon) = icon else {
        return "none".to_string();
    };
    let mut parts = Vec::new();
    if let Some(glyph) = &icon.glyph {
        let font = icon.font_id.as_deref().unwrap_or("?");
        parts.push(format!(
            "glyph {} ({})",
            code_points(glyph),
            printable(font)
        ));
    }
    if let Some(value) = icon.color {
        let swatch = if color {
            format!("{}  \x1b[0m ", background(value))
        } else {
            String::new()
        };
        parts.push(format!("{swatch}{value}"));
    }
    if let Some(image) = &icon.image {
        let kind = if image.mask { "mask" } else { "image" };
        parts.push(format!(
            "{kind} {}",
            printable(&image.path.to_string_lossy())
        ));
    }
    if parts.is_empty() {
        "blank".to_string()
    } else {
        parts.join(", ")
    }
}

fn render(loaded: &Loaded, color: bool) -> String {
    match loaded {
        Loaded::Color {
            path,
            theme,
            diagnostics,
        } => render_color(path, theme, diagnostics, color),
        Loaded::FileIcons { path, theme } => {
            let mut out = String::new();
            let _ = writeln!(
                out,
                "{} (file icons) — {}",
                printable(&theme.label),
                printable(path)
            );
            let _ = writeln!(
                out,
                "  file icons: {}, folder icons: {}, {} font(s)",
                theme.has_file_icons,
                theme.has_folder_icons,
                theme.fonts.len()
            );
            let samples = samples(theme);
            let width = samples
                .iter()
                .map(|(item, _)| item.chars().count())
                .max()
                .unwrap_or(0);
            for (item, icon) in &samples {
                let _ = writeln!(out, "  {item:width$}  {}", describe_icon(icon, color));
            }
            for diagnostic in &theme.diagnostics {
                let _ = writeln!(out, "  warning: {}", printable(diagnostic));
            }
            out
        }
        Loaded::ProductIcons { path, theme } => {
            let mut out = String::new();
            let coverage = theme.coverage();
            let _ = writeln!(
                out,
                "{} (product icons) — {}",
                printable(&theme.label),
                printable(path)
            );
            let _ = writeln!(
                out,
                "  {} icons, {} font(s); {} / {} editor icons styled",
                coverage.definitions,
                theme.fonts.len(),
                coverage.native_resolved,
                coverage.native_total
            );
            for icon in SAMPLE_PRODUCT_ICONS {
                let glyph = theme
                    .icon(*icon)
                    .map_or("—".to_string(), |icon| code_points(&icon.character));
                let _ = writeln!(out, "  {:24}  {glyph}", icon.name());
            }
            if !coverage.unknown.is_empty() {
                let unknown: Vec<String> =
                    coverage.unknown.iter().map(|id| printable(id)).collect();
                let _ = writeln!(out, "  ids VS Code does not know: {}", unknown.join(", "));
            }
            for diagnostic in &theme.diagnostics {
                let _ = writeln!(out, "  warning: {}", printable(diagnostic));
            }
            out
        }
    }
}

fn render_color(path: &str, theme: &EditorTheme, diagnostics: &[String], color: bool) -> String {
    let coverage = &theme.coverage;
    let mut out = String::new();
    let appearance = serde_json::to_value(theme.appearance).expect("appearance serializes");
    let _ = writeln!(
        out,
        "{} ({}) — {}",
        printable(&theme.name),
        appearance.as_str().unwrap_or_default(),
        printable(path)
    );
    let percent = if coverage.theme_colors == 0 {
        "none set".to_string()
    } else {
        format!(
            "{:.1} %",
            coverage.mapped as f64 * 100.0 / coverage.theme_colors as f64
        )
    };
    let _ = writeln!(
        out,
        "  {} / {} color IDs mapped ({percent}), {} / {} editor slots filled",
        coverage.mapped,
        coverage.theme_colors,
        coverage.slots_filled,
        Slot::ALL.len()
    );
    let base = theme
        .colors
        .get(&Slot::EditorBackground)
        .copied()
        .or(theme.syntax_default.background);
    for slot in KEY_SLOTS {
        let Some(value) = theme.colors.get(slot) else {
            continue;
        };
        let swatch = if color {
            // A translucent color is drawn over the editor background.
            format!("{}  \x1b[0m ", background(over(*value, base)))
        } else {
            String::new()
        };
        let _ = writeln!(out, "  {swatch}{}  {value}", slot.name());
    }

    let _ = write!(out, "  syntax:");
    for (name, style) in &theme.syntax {
        let Some(value) = style.color else { continue };
        if color {
            let mut sgr = foreground(over(value, base));
            if let Some(base) = base {
                sgr.push_str(&background(base));
            }
            if style.bold {
                sgr.push_str("\x1b[1m");
            }
            if style.italic {
                sgr.push_str("\x1b[3m");
            }
            let _ = write!(out, " {sgr}{name}\x1b[0m");
        } else {
            let _ = write!(out, " {name}={value}");
        }
    }
    let _ = writeln!(out);
    for diagnostic in diagnostics {
        let _ = writeln!(out, "  warning: {}", printable(diagnostic));
    }
    out
}

/// `color` composited over `base` (opaque black without one).
fn over(color: Color, base: Option<Color>) -> Color {
    let base = base.unwrap_or(Color::rgba(0, 0, 0, 0xff));
    let mix = |top: u8, bottom: u8| {
        ((u16::from(top) * u16::from(color.a) + u16::from(bottom) * (255 - u16::from(color.a)))
            / 255) as u8
    };
    Color::rgba(
        mix(color.r, base.r),
        mix(color.g, base.g),
        mix(color.b, base.b),
        0xff,
    )
}

fn foreground(color: Color) -> String {
    format!("\x1b[38;2;{};{};{}m", color.r, color.g, color.b)
}

fn background(color: Color) -> String {
    format!("\x1b[48;2;{};{};{}m", color.r, color.g, color.b)
}
