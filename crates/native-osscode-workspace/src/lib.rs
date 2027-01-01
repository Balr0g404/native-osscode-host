//! The data model behind `vscode.workspace` (docs/PLAN.md §29, M10): [`Uri`],
//! [`Position`], [`Range`], [`TextDocument`], [`TextEdit`] and
//! [`WorkspaceEdit`], plus a [`DocumentStore`] that tracks open documents
//! and turns `open` / `change` / `save` / `close` into [`DocumentEvent`]s.
//!
//! Nothing here touches the filesystem or an editor: the editor owns its
//! buffers and tells the store what happened; the store gives extensions the
//! VS Code view of it (UTF-16 columns, `\r\n` handling, URI normalization).

pub mod document;
pub mod edit;
pub mod features;
pub mod language;
pub mod position;
pub mod store;
pub mod uri;

pub use document::{EndOfLine, TextDocument};
pub use edit::{apply_edits, EditError, FileOperation, TextEdit, WorkspaceEdit};
pub use position::{Position, Range, Selection};
pub use store::{DocumentEvent, DocumentStore, PathPolicy, StoreError};
pub use uri::{Uri, UriError};
