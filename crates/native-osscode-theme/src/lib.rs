//! VS Code themes loaded natively (docs/PLAN.md §16, M9): no JS runtime.

pub mod color;
pub mod color_theme;
mod css;
mod css_color;
pub mod editor_theme;
pub mod file_icon_theme;
mod icon_registry;

/// Reading an extension's files the way the theme loaders do, for the
/// other declarative loaders (grammars, snippets, language configurations).
pub mod files {
    pub use crate::color_theme::parse_xml_plist;
    pub use crate::ordered::{Json, Object};
    pub use crate::paths::{read, resolve};
}
mod ordered;
mod paths;
pub mod product_icon_theme;
pub mod textmate;

/// Largest theme file read. Real ones are well under a megabyte.
pub const MAX_THEME_FILE: u64 = 16 * 1024 * 1024;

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
