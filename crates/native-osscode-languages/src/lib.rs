//! The language side of declarative extensions (docs/PLAN.md §18, M9), loaded
//! natively without any JS runtime, following VS Code's own rules:
//!
//! - [`language`]: `contributes.languages` entries and their
//!   `language-configuration.json` (`languageService.ts`,
//!   `languageConfigurationExtensionPoint.ts`);
//! - [`registry`]: languages merged across extensions and a file's
//!   language detected from its name or first line (`languagesRegistry.ts`,
//!   `languagesAssociations.ts`);
//! - [`grammar`]: `contributes.grammars`, TextMate grammars handed as data
//!   to an editor's tokenizer (`TMGrammars.ts`,
//!   `textMateTokenizationFeatureImpl.ts`);
//! - [`snippets`]: `contributes.snippets` files and which snippets a
//!   language gets (`snippetsService.ts`, `snippetsFile.ts`).
//!
//! Paths are resolved and files read like the theme loaders do: a path
//! leaving the extension folder is an error, and files are bounded
//! ([`native_osscode_theme::MAX_THEME_FILE`]).
//!
//! Regular expressions (language configurations, `firstLine`) are
//! JavaScript ones: they are kept as written for an editor to compile with
//! its own engine. Only `firstLine` and file name patterns are compiled
//! here, for [`registry::LanguageRegistry::detect`], with Rust's `regex`
//! crate; a pattern it cannot compile (look-around, back-references) is
//! skipped with a diagnostic.

pub mod glob;
pub mod grammar;
mod js;
pub mod language;
pub mod registry;
pub mod selector;
pub mod snippets;

pub use grammar::{Grammar, TokenType};
pub use language::{LanguageConfiguration, LanguageContribution};
pub use native_osscode_theme::ThemeError as LoadError;
pub use registry::LanguageRegistry;
pub use selector::{selector_matches, DocumentFilter};
pub use snippets::{Snippet, SnippetFile};
