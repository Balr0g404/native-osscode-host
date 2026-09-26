//! VS Code themes loaded natively (PLAN.md §16, M9): no JS runtime.

pub mod color;
pub mod color_theme;
pub mod editor_theme;
mod paths;
pub mod textmate;

use std::fmt;
use std::path::PathBuf;

/// Why a theme file could not be loaded.
#[derive(Debug)]
pub enum ThemeError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Not parseable (JSON with comments, or a property list).
    Syntax { path: PathBuf, message: String },
    /// Parseable but not a theme VS Code would load.
    Invalid { path: PathBuf, message: String },
    /// A path that leaves the extension folder.
    OutsideExtension(String),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            ThemeError::Syntax { path, message } => write!(f, "{}: {message}", path.display()),
            ThemeError::Invalid { path, message } => write!(f, "{}: {message}", path.display()),
            ThemeError::OutsideExtension(path) => {
                write!(f, "`{path}` leaves the extension folder")
            }
        }
    }
}

impl std::error::Error for ThemeError {}
