//! Declarative Extension Loader (docs/PLAN.md §18, M9): what an extension
//! declares in its manifest — color, file icon and product icon themes,
//! languages, grammars, snippets — loaded natively and handed to the
//! editor, with no JS runtime at all.
//!
//! ```text
//! installed extension ─▶ DeclarativeExtension::load ─▶ apply ─▶ EditorHost::contributions()
//! ```
//!
//! A declarative extension needs nothing else. A hybrid one (docs/PLAN.md §5)
//! gets its declarative part from here and its code from an
//! [`crate::ExtensionHost`]: themes and grammars stay native even when the
//! extension also has code.

use native_osscode_api::{ContributingExtension, EditorHost};
use native_osscode_languages::{Grammar, LanguageContribution, LoadError, SnippetFile};
use native_osscode_manifest::{Manifest, ManifestError};
use native_osscode_theme::color_theme::ColorTheme;
use native_osscode_theme::editor_theme::EditorTheme;
use native_osscode_theme::file_icon_theme::FileIconTheme;
use native_osscode_theme::product_icon_theme::ProductIconTheme;
use serde_json::Value;
use std::fmt;
use std::path::{Path, PathBuf};

/// A contribution that could not be loaded; the extension's other
/// contributions still are.
#[derive(Debug)]
pub struct ContributionError {
    /// The contribution point, e.g. `grammars`.
    pub point: &'static str,
    /// The entry in the point's array; `None` when the point itself is not
    /// an array.
    pub index: Option<usize>,
    pub error: LoadError,
}

impl fmt::Display for ContributionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.index {
            Some(index) => write!(f, "contributes.{}[{index}]: {}", self.point, self.error),
            None => write!(f, "contributes.{}: {}", self.point, self.error),
        }
    }
}

impl std::error::Error for ContributionError {}

/// An extension's declarative contributions, loaded.
#[derive(Debug)]
pub struct DeclarativeExtension {
    pub location: PathBuf,
    pub manifest: Manifest,
    pub languages: Vec<LanguageContribution>,
    pub grammars: Vec<Grammar>,
    pub snippets: Vec<SnippetFile>,
    /// Each theme with its translation into editor slots.
    pub color_themes: Vec<(ColorTheme, EditorTheme)>,
    pub file_icon_themes: Vec<FileIconTheme>,
    pub product_icon_themes: Vec<ProductIconTheme>,
    pub errors: Vec<ContributionError>,
}

/// The entries of `contributes.<point>`, or why there are none.
fn entries<'a>(
    manifest: &'a Manifest,
    point: &'static str,
    errors: &mut Vec<ContributionError>,
) -> &'a [Value] {
    match manifest.contributes.get(point) {
        None => &[],
        Some(Value::Array(entries)) => entries,
        Some(_) => {
            errors.push(ContributionError {
                point,
                index: None,
                error: LoadError::Invalid {
                    path: PathBuf::from("package.json"),
                    message: format!("Invalid `contributes.{point}`. Expected an array."),
                },
            });
            &[]
        }
    }
}

/// Loads each entry of `point` with `load`, keeping the errors.
fn load_each<T>(
    location: &Path,
    manifest: &Manifest,
    point: &'static str,
    errors: &mut Vec<ContributionError>,
    load: impl Fn(&Path, &Value) -> Result<T, LoadError>,
) -> Vec<T> {
    let mut loaded = Vec::new();
    for (index, entry) in entries(manifest, point, errors).iter().enumerate() {
        match load(location, entry) {
            Ok(item) => loaded.push(item),
            Err(error) => errors.push(ContributionError {
                point,
                index: Some(index),
                error,
            }),
        }
    }
    loaded
}

impl DeclarativeExtension {
    /// Reads the manifest of the extension installed at `location` (see
    /// `native-osscode-vsix`) and loads its declarative contributions.
    pub fn load(location: &Path) -> Result<Self, ManifestError> {
        Ok(Self::from_manifest(location, Manifest::load(location)?))
    }

    /// Like [`DeclarativeExtension::load`], with the manifest's strings
    /// localized for `locale` (theme labels, language aliases, ...).
    pub fn load_localized(location: &Path, locale: &str) -> Result<Self, ManifestError> {
        Ok(Self::from_manifest(
            location,
            Manifest::load_localized(location, locale)?,
        ))
    }

    /// Loads the declarative contributions `manifest` declares, from the
    /// extension folder `location`.
    pub fn from_manifest(location: &Path, manifest: Manifest) -> Self {
        let mut errors = Vec::new();
        let languages = load_each(
            location,
            &manifest,
            "languages",
            &mut errors,
            LanguageContribution::load,
        );
        let grammars = load_each(location, &manifest, "grammars", &mut errors, Grammar::load);
        let (snippets, snippet_errors) =
            SnippetFile::load_all(location, entries(&manifest, "snippets", &mut errors));
        errors.extend(
            snippet_errors
                .into_iter()
                .map(|(index, error)| ContributionError {
                    point: "snippets",
                    index: Some(index),
                    error,
                }),
        );
        let color_themes = load_each(location, &manifest, "themes", &mut errors, |dir, entry| {
            let theme = ColorTheme::load(dir, entry)?;
            let editor_theme = EditorTheme::from_color_theme(&theme);
            Ok((theme, editor_theme))
        });
        let file_icon_themes = load_each(
            location,
            &manifest,
            "iconThemes",
            &mut errors,
            FileIconTheme::load,
        );
        let product_icon_themes = load_each(
            location,
            &manifest,
            "productIconThemes",
            &mut errors,
            ProductIconTheme::load,
        );
        Self {
            location: location.to_path_buf(),
            manifest,
            languages,
            grammars,
            snippets,
            color_themes,
            file_icon_themes,
            product_icon_themes,
            errors,
        }
    }

    /// Whether nothing loaded (nothing declared, or nothing valid).
    pub fn is_empty(&self) -> bool {
        self.languages.is_empty()
            && self.grammars.is_empty()
            && self.snippets.is_empty()
            && self.color_themes.is_empty()
            && self.file_icon_themes.is_empty()
            && self.product_icon_themes.is_empty()
    }

    /// Hands every loaded contribution to `editor`, languages first.
    pub fn apply(&self, editor: &dyn EditorHost) {
        let host = editor.contributions();
        let id = self.manifest.id();
        let extension = ContributingExtension {
            id: id.as_str(),
            location: &self.location,
        };
        for language in &self.languages {
            host.add_language(extension, language);
        }
        for grammar in &self.grammars {
            host.add_grammar(extension, grammar);
        }
        for snippets in &self.snippets {
            host.add_snippets(extension, snippets);
        }
        for (theme, editor_theme) in &self.color_themes {
            host.add_color_theme(extension, theme, editor_theme);
        }
        for theme in &self.file_icon_themes {
            host.add_file_icon_theme(extension, theme);
        }
        for theme in &self.product_icon_themes {
            host.add_product_icon_theme(extension, theme);
        }
    }
}
