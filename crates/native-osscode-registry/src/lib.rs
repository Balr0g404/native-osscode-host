//! Extension registries (docs/PLAN.md §10, M19): Open VSX, or any server that
//! speaks its API (a private registry, a mirror).
//!
//! What this crate does, and does not:
//!
//! * **Search and lookup**: [`OpenVsx::search`], [`OpenVsx::release`]. A
//!   release is the one version of an extension, for one platform, that the
//!   caller can install: not a pre-release unless asked, built for the
//!   platform or universal, and with an `engines.vscode` the product meets.
//! * **Download and install**: [`install`] downloads the VSIX, checks it
//!   against the SHA-256 the registry publishes, checks that the package is
//!   the extension and version that was asked for, and installs it with
//!   `native-osscode-vsix`.
//! * **No HTTP client.** The embedding editor supplies one ([`HttpGet`]):
//!   Zed has its own, and the TLS stacks usual in Rust are outside the
//!   host's license policy. The editor's client follows redirects (Open VSX
//!   serves files from another domain).
//!
//! The checksum protects against a corrupted or swapped download, not
//! against a registry that lies: it comes from the same server as the file.
//! The publisher's signature (`.sigzip`) is reported but not checked yet
//! ([`Installed::signature_checked`]).
//!
//! Everything a registry or the network returns is untrusted: identifiers
//! are validated before they go in a URL, responses and downloads are
//! bounded ([`Limits`]), and a package that is not the one that was asked
//! for is refused.

mod http;
mod install;
mod model;
mod openvsx;

pub use http::{HttpError, HttpGet};
pub use install::{install, InstallError, Installed};
pub use model::{
    ExtensionDetails, ExtensionRef, ExtensionSummary, Platform, Release, ReleaseQuery, SearchPage,
    SearchQuery, VersionSelector,
};
pub use openvsx::{Limits, OpenVsx, RegistryError, DEFAULT_ENDPOINT};
