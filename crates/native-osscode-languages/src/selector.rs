//! `vscode.DocumentSelector`: which documents a language feature provider
//! (completion, hover, ...) answers for.

use crate::glob::Glob;

/// `vscode.DocumentFilter`. Every field that is set must match; a filter
/// with none set matches everything, as in VS Code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentFilter {
    /// A language id, or `*` for any.
    pub language: Option<String>,
    /// A URI scheme, such as `file` or `untitled`; `*` for any.
    pub scheme: Option<String>,
    /// A glob on the document's path (case-insensitive, `/` separators). One
    /// without a `/` is matched against the file name alone.
    pub pattern: Option<String>,
}

impl DocumentFilter {
    pub fn language(id: &str) -> Self {
        Self {
            language: Some(id.to_owned()),
            ..Self::default()
        }
    }

    /// Whether a document with this language id, URI scheme and path (the
    /// URI's path component) is selected.
    pub fn matches(&self, language_id: &str, scheme: &str, path: &str) -> bool {
        let wildcard = |wanted: &Option<String>, actual: &str| {
            wanted.as_deref().is_none_or(|w| w == "*" || w == actual)
        };
        if !wildcard(&self.language, language_id) || !wildcard(&self.scheme, scheme) {
            return false;
        }
        match &self.pattern {
            None => true,
            Some(pattern) => Glob::new(pattern).is_some_and(|glob| {
                glob.matches(path)
                    || (!pattern.contains('/')
                        && glob.matches(path.rsplit('/').next().unwrap_or(path)))
            }),
        }
    }
}

/// Whether any filter of a selector selects the document.
pub fn selector_matches(
    selector: &[DocumentFilter],
    language_id: &str,
    scheme: &str,
    path: &str,
) -> bool {
    selector
        .iter()
        .any(|filter| filter.matches(language_id, scheme, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_scheme_and_pattern_combine() {
        let ts = DocumentFilter::language("typescript");
        assert!(ts.matches("typescript", "file", "/a.ts"));
        assert!(!ts.matches("javascript", "file", "/a.ts"));

        let both = DocumentFilter {
            language: Some("typescript".into()),
            scheme: Some("file".into()),
            pattern: None,
        };
        assert!(!both.matches("typescript", "untitled", "Untitled-1"));

        let star = DocumentFilter::language("*");
        assert!(star.matches("anything", "file", "/x"));
        assert!(DocumentFilter::default().matches("x", "y", "/z"));
    }

    #[test]
    fn patterns_match_paths_and_bare_names() {
        let nested = DocumentFilter {
            pattern: Some("**/*.TS".into()),
            ..DocumentFilter::default()
        };
        assert!(nested.matches("x", "file", "/work/src/a.ts"));
        let bare = DocumentFilter {
            pattern: Some("*.json".into()),
            ..DocumentFilter::default()
        };
        assert!(bare.matches("x", "file", "/work/package.json"));
        assert!(!bare.matches("x", "file", "/work/package.jsonc"));
        let named = DocumentFilter {
            pattern: Some("**/Makefile".into()),
            ..DocumentFilter::default()
        };
        assert!(!named.matches("x", "file", "/work/makefile.bak"));
    }

    #[test]
    fn a_selector_is_a_union() {
        let selector = [DocumentFilter::language("a"), DocumentFilter::language("b")];
        assert!(selector_matches(&selector, "b", "file", "/x"));
        assert!(!selector_matches(&selector, "c", "file", "/x"));
        assert!(!selector_matches(&[], "a", "file", "/x"));
    }
}
