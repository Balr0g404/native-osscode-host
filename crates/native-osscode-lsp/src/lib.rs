//! A language server over VS Code extensions.
//!
//! Any editor that speaks the Language Server Protocol gets the language
//! features of the VS Code extensions installed on the machine — formatting
//! (Prettier), completion, hover, definition, code actions, diagnostics —
//! without a binding of its own per feature or per extension: the extensions
//! run in the host's runtime, the editor talks LSP to this server.

mod asks;
mod contexts;
mod convert;
mod debug;
mod decorations;
mod framing;
mod hub;
mod permissions;
mod relay;
mod server;
mod status;
mod testing;
mod trees;
mod webviews;

pub use framing::{read_message, write_message, MAX_MESSAGE_BYTES};
pub use hub::Hub;
pub use native_osscode_runtime::{Access, Permissions, RuntimeKind, Storage};
pub use permissions::PermissionRules;
pub use relay::relay_to_socket;
pub use server::{Server, ServerConfig};
pub use trees::TreeMenu;
