//! Languages merged across extensions (`languagesRegistry.ts`) and the
//! language of a file (`languagesAssociations.ts`, without the user's
//! `files.associations`, which an editor applies first).

use crate::glob::Glob;
use crate::language::{LanguageConfiguration, LanguageContribution, LanguageIcon};
use regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Everything the extensions registered say about one language id.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedLanguage {
    pub id: String,
    /// Display name: the first alias of the last declaration that has
    /// aliases, else the id; `None` when declared with `"aliases": []`.
    pub name: Option<String>,
    pub mimetypes: Vec<String>,
    /// The id first, then every alias.
    pub aliases: Vec<String>,
    /// A declaration with a configuration comes first (the "primary" one).
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    /// Absolute paths, in registration order.
    pub configuration_files: Vec<PathBuf>,
    /// Their contents, in the same order (an unreadable file counts as an
    /// empty configuration).
    pub configurations: Vec<LanguageConfiguration>,
    /// Absolute paths; the first one is used.
    pub icons: Vec<LanguageIcon>,
}

#[derive(Debug, Clone)]
struct Association {
    id: String,
    filename: Option<String>,
    extension: Option<String>,
    /// The pattern, compiled, and whether it is matched against the whole
    /// path (it contains a `/`) rather than the file name.
    pattern: Option<(String, Glob, bool)>,
    first_line: Option<Regex>,
}

impl Association {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            filename: None,
            extension: None,
            pattern: None,
            first_line: None,
        }
    }
}

/// The languages an editor knows: its own and the ones extensions
/// declare, registered in order (later registrations win ties, as in VS
/// Code).
#[derive(Debug, Clone, Default)]
pub struct LanguageRegistry {
    languages: Vec<ResolvedLanguage>,
    index: HashMap<String, usize>,
    associations: Vec<Association>,
    diagnostics: Vec<String>,
}

/// `regExpLeadsToEndlessLoop`: a pattern that matches the empty string.
fn matches_empty(regex: &Regex) -> bool {
    regex.is_match("")
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a language declaration (`_registerLanguage`, `_mergeLanguage`)
    /// of the extension in `extension_dir`.
    pub fn register(&mut self, extension_dir: &Path, language: &LanguageContribution) {
        let id = language.id.as_str();
        let at = match self.index.get(id) {
            Some(&at) => at,
            None => {
                self.languages.push(ResolvedLanguage {
                    id: id.to_string(),
                    name: None,
                    mimetypes: Vec::new(),
                    aliases: Vec::new(),
                    extensions: Vec::new(),
                    filenames: Vec::new(),
                    configuration_files: Vec::new(),
                    configurations: Vec::new(),
                    icons: Vec::new(),
                });
                self.index.insert(id.to_string(), self.languages.len() - 1);
                self.languages.len() - 1
            }
        };
        let resolved = &mut self.languages[at];

        match language.mimetypes.as_deref() {
            Some(mimetypes) if !mimetypes.is_empty() => {
                resolved.mimetypes.extend(mimetypes.iter().cloned())
            }
            _ => resolved.mimetypes.push(format!("text/x-{id}")),
        }

        let has_configuration = language.configuration.is_some();
        if let Some(extensions) = &language.extensions {
            if has_configuration {
                // The declaration with a configuration is the primary one.
                let mut merged = extensions.clone();
                merged.append(&mut resolved.extensions);
                resolved.extensions = merged;
            } else {
                resolved.extensions.extend(extensions.iter().cloned());
            }
            for extension in extensions {
                self.associations.push(Association {
                    extension: Some(extension.to_lowercase()),
                    ..Association::new(id)
                });
            }
        }
        if let Some(filenames) = &language.filenames {
            for filename in filenames {
                self.associations.push(Association {
                    filename: Some(filename.to_lowercase()),
                    ..Association::new(id)
                });
                resolved.filenames.push(filename.clone());
            }
        }
        for pattern in language.filename_patterns.iter().flatten() {
            match Glob::new(pattern) {
                Some(glob) => self.associations.push(Association {
                    pattern: Some((pattern.clone(), glob, pattern.contains('/'))),
                    ..Association::new(id)
                }),
                None => self.diagnostics.push(format!(
                    "[{id}]: file name pattern `{pattern}` cannot be used"
                )),
            }
        }
        if let Some(first_line) = language
            .first_line
            .as_deref()
            .filter(|line| !line.is_empty())
        {
            let anchored = if first_line.starts_with('^') {
                first_line.to_string()
            } else {
                format!("^{first_line}")
            };
            match Regex::new(&anchored) {
                Ok(regex) if !matches_empty(&regex) => self.associations.push(Association {
                    first_line: Some(regex),
                    ..Association::new(id)
                }),
                Ok(_) => {}
                Err(error) => self.diagnostics.push(format!(
                    "[{id}]: Invalid regular expression `{anchored}`: {error}"
                )),
            }
        }

        resolved.aliases.push(id.to_string());
        // `"aliases": []` asks for no name at all.
        let no_name = language.aliases.as_ref().is_some_and(Vec::is_empty);
        let aliases = language.aliases.as_deref().unwrap_or_default();
        resolved
            .aliases
            .extend(aliases.iter().filter(|alias| !alias.is_empty()).cloned());
        if !no_name {
            let best = aliases
                .first()
                .filter(|alias| !alias.is_empty())
                .cloned()
                .unwrap_or_else(|| id.to_string());
            if !aliases.is_empty() || resolved.name.is_none() {
                resolved.name = Some(best);
            }
        }

        if let Some(configuration) = &language.configuration {
            if let Some(path) = &language.configuration_path {
                resolved.configuration_files.push(extension_dir.join(path));
            }
            resolved.configurations.push(configuration.clone());
        }
        if let Some(icon) = &language.icon {
            resolved.icons.push(LanguageIcon {
                light: extension_dir.join(&icon.light),
                dark: extension_dir.join(&icon.dark),
            });
        }
        self.diagnostics
            .extend(language.diagnostics.iter().cloned());
    }

    /// `isRegisteredLanguageId`.
    pub fn is_registered(&self, id: &str) -> bool {
        !id.is_empty() && self.index.contains_key(id)
    }

    pub fn language(&self, id: &str) -> Option<&ResolvedLanguage> {
        self.index.get(id).map(|&at| &self.languages[at])
    }

    /// In the order they were first registered.
    pub fn languages(&self) -> &[ResolvedLanguage] {
        &self.languages
    }

    /// `getLanguageIdByLanguageName`: by alias (or id), ignoring case.
    pub fn language_by_name(&self, name: &str) -> Option<&str> {
        let name = name.to_lowercase();
        self.languages
            .iter()
            .rev()
            .find(|language| {
                language
                    .aliases
                    .iter()
                    .any(|alias| alias.to_lowercase() == name)
            })
            .map(|language| language.id.as_str())
    }

    /// `getLanguageIdByMimeType`.
    pub fn language_by_mime_type(&self, mime_type: &str) -> Option<&str> {
        self.languages
            .iter()
            .rev()
            .find(|language| language.mimetypes.iter().any(|mime| mime == mime_type))
            .map(|language| language.id.as_str())
    }

    /// The language's configuration files combined, later ones winning
    /// part by part.
    pub fn configuration(&self, id: &str) -> Option<LanguageConfiguration> {
        let language = self.language(id)?;
        Some(LanguageConfiguration::combine(&language.configurations))
    }

    /// The language of the file at `path` (`getLanguageIds` without user
    /// associations): exact file name first, then the longest matching
    /// pattern, then the longest matching extension, each time preferring
    /// the latest registration; failing that, `first_line`. `None` is VS
    /// Code's `unknown`.
    pub fn detect(&self, path: &str, first_line: Option<&str>) -> Option<&str> {
        let path = path.replace('\\', "/").to_lowercase();
        let filename = path.rsplit('/').next().unwrap_or_default();
        let mut pattern_match: Option<&Association> = None;
        let mut extension_match: Option<&Association> = None;
        for association in self.associations.iter().rev() {
            if association.filename.as_deref() == Some(filename) {
                return Some(&association.id);
            }
            if let Some((pattern, glob, on_path)) = &association.pattern {
                let longer = pattern_match.is_none_or(|best| {
                    pattern.chars().count() > best.pattern.as_ref().unwrap().0.chars().count()
                });
                if longer && glob.matches(if *on_path { &path } else { filename }) {
                    pattern_match = Some(association);
                }
            }
            if let Some(extension) = &association.extension {
                let longer = extension_match.is_none_or(|best| {
                    extension.chars().count() > best.extension.as_ref().unwrap().chars().count()
                });
                if longer && filename.ends_with(extension.as_str()) {
                    extension_match = Some(association);
                }
            }
        }
        if let Some(association) = pattern_match.or(extension_match) {
            return Some(&association.id);
        }
        let first_line = first_line?;
        let first_line = first_line.strip_prefix('\u{feff}').unwrap_or(first_line);
        if first_line.is_empty() {
            return None;
        }
        self.associations
            .iter()
            .rev()
            .find(|association| {
                association
                    .first_line
                    .as_ref()
                    .is_some_and(|regex| regex.is_match(first_line))
            })
            .map(|association| association.id.as_str())
    }

    /// Patterns that could not be compiled, and the languages' own
    /// diagnostics (configuration files).
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }
}
