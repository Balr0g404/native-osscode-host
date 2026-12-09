//! Compatibility analyzer (docs/PLAN.md §12–15, M8): what a VS Code extension
//! needs, what native-osscode-host can give it, and how sure the analysis
//! is — without running the extension.

pub mod api;
pub mod report;
pub mod scan;
