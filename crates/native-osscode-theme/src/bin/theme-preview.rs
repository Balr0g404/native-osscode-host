//! `theme-preview [--json] [--no-color] <extension folder or .vsix>...`
//!
//! Loads every color theme an extension contributes, natively (no Node or
//! Deno), and prints what an editor would get from it: how many of the
//! theme's color ids map onto editor surfaces, swatches of the main ones
//! and the syntax highlight names in their colors (PLAN.md §16, M9).
//! Exit status 0 once every theme loaded, 2 on bad usage or failure.

use native_osscode_manifest::Manifest;
use native_osscode_theme::color::Color;
use native_osscode_theme::color_theme::ColorTheme;
use native_osscode_theme::editor_theme::{EditorTheme, Slot};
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

struct Loaded {
    path: String,
    theme: EditorTheme,
    diagnostics: Vec<String>,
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
    for path in &paths {
        match load(path) {
            Ok(themes) => loaded.extend(themes),
            Err(error) => {
                eprintln!("{}: {}", path.display(), printable(&error));
                return ExitCode::from(2);
            }
        }
    }
    let output = if json {
        let themes: Vec<&EditorTheme> = loaded.iter().map(|loaded| &loaded.theme).collect();
        serde_json::to_string_pretty(&themes).expect("themes serialize") + "\n"
    } else {
        let texts: Vec<String> = loaded.iter().map(|loaded| render(loaded, color)).collect();
        texts.join("\n")
    };
    // A reader that stops early (`| head`) is not an error.
    let _ = std::io::stdout().lock().write_all(output.as_bytes());
    ExitCode::SUCCESS
}

/// The color themes of an extension folder, or of a .vsix installed into a
/// temporary folder first (the same checks as a real install).
fn load(path: &Path) -> Result<Vec<Loaded>, String> {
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

fn load_folder(dir: &Path) -> Result<Vec<Loaded>, String> {
    let manifest = Manifest::load(dir).map_err(|error| error.to_string())?;
    let contributions = manifest
        .contributes
        .get("themes")
        .and_then(|themes| themes.as_array())
        .cloned()
        .unwrap_or_default();
    if contributions.is_empty() {
        return Err("the extension contributes no color theme".to_string());
    }
    contributions
        .iter()
        .map(|contribution| {
            let theme = ColorTheme::load(dir, contribution).map_err(|error| error.to_string())?;
            Ok(Loaded {
                path: contribution["path"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                diagnostics: theme.diagnostics.clone(),
                theme: EditorTheme::from_color_theme(&theme),
            })
        })
        .collect()
}

fn render(loaded: &Loaded, color: bool) -> String {
    let theme = &loaded.theme;
    let coverage = &theme.coverage;
    let mut out = String::new();
    let appearance = serde_json::to_value(theme.appearance).expect("appearance serializes");
    let _ = writeln!(
        out,
        "{} ({}) — {}",
        printable(&theme.name),
        appearance.as_str().unwrap_or_default(),
        printable(&loaded.path)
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
    for diagnostic in &loaded.diagnostics {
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
