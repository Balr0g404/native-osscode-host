use std::fmt;

use native_osscode_manifest::ProductVersion;

/// What identifies an extension in a registry: `namespace.name`. Both are
/// validated: they go into URLs and into file names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionRef {
    namespace: String,
    name: String,
}

impl ExtensionRef {
    pub fn new(namespace: &str, name: &str) -> Result<Self, String> {
        check_segment("namespace", namespace)?;
        check_segment("name", name)?;
        Ok(Self {
            namespace: namespace.to_string(),
            name: name.to_string(),
        })
    }

    /// `publisher.name`, as extensions are written.
    pub fn parse(id: &str) -> Result<Self, String> {
        let (namespace, name) = id
            .split_once('.')
            .ok_or_else(|| format!("{id:?} is not publisher.name"))?;
        Self::new(namespace, name)
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Lower-cased `namespace.name`, how extensions are compared.
    pub fn key(&self) -> String {
        format!("{}.{}", self.namespace, self.name).to_lowercase()
    }
}

impl fmt::Display for ExtensionRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.namespace, self.name)
    }
}

/// A path segment that is safe in a URL and in a file name: letters, digits,
/// `.`, `_`, `-` and `+` (for versions), not starting with a dot, bounded.
pub(crate) fn check_segment(what: &str, value: &str) -> Result<(), String> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+'));
    if valid {
        Ok(())
    } else {
        Err(format!("{what} {value:?} is not a valid identifier"))
    }
}

/// A target platform, as VS Code names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform(String);

impl Platform {
    /// `linux-x64`, `win32-arm64`, `darwin-arm64`, `alpine-x64`, ...
    pub fn new(name: &str) -> Result<Self, String> {
        check_segment("platform", name)?;
        Ok(Self(name.to_string()))
    }

    pub fn universal() -> Self {
        Self("universal".to_string())
    }

    /// The platform this build runs on, when VS Code has a name for it.
    pub fn current() -> Option<Self> {
        let os = match std::env::consts::OS {
            "linux" => "linux",
            "windows" => "win32",
            "macos" => "darwin",
            _ => return None,
        };
        let architecture = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => return None,
        };
        Some(Self(format!("{os}-{architecture}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_universal(&self) -> bool {
        self.0 == "universal"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    /// Results per page, 1 to 100.
    pub size: u32,
    pub offset: u32,
}

impl SearchQuery {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            size: 20,
            offset: 0,
        }
    }
}

/// One search hit.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionSummary {
    pub extension: ExtensionRef,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub version: String,
    pub download_count: u64,
    pub average_rating: Option<f64>,
    pub deprecated: bool,
    pub pre_release: bool,
    pub verified: bool,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionDetails {
    pub extension: ExtensionRef,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub version: String,
    pub license: Option<String>,
    pub categories: Vec<String>,
    pub tags: Vec<String>,
    pub homepage: Option<String>,
    pub repository: Option<String>,
    pub bugs: Option<String>,
    /// The publisher's display name.
    pub publisher: Option<String>,
    pub published_at: Option<String>,
    pub download_count: u64,
    pub review_count: u64,
    pub average_rating: Option<f64>,
    pub deprecated: bool,
    pub pre_release: bool,
    pub verified: bool,
    /// `engines.vscode`.
    pub engine: Option<String>,
    pub icon_url: Option<String>,
    pub readme_url: Option<String>,
    pub changelog_url: Option<String>,
    pub license_url: Option<String>,
    /// As `publisher.name`.
    pub dependencies: Vec<String>,
    pub bundled_extensions: Vec<String>,
}

/// A page of search results.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchPage {
    /// How many extensions match in all.
    pub total: u64,
    pub offset: u64,
    pub results: Vec<ExtensionSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionSelector {
    /// The newest version that can be installed.
    Latest,
    Exact(String),
}

#[derive(Debug, Clone)]
pub struct ReleaseQuery {
    pub extension: ExtensionRef,
    pub version: VersionSelector,
    /// The platform to install on; its own build is preferred to the
    /// universal one.
    pub platform: Platform,
    /// When set, a version whose `engines.vscode` this product does not meet
    /// is skipped (for `Latest`) or refused (for `Exact`).
    pub product: Option<ProductVersion>,
    pub allow_pre_release: bool,
}

impl ReleaseQuery {
    pub fn latest(extension: ExtensionRef) -> Self {
        Self {
            extension,
            version: VersionSelector::Latest,
            platform: Platform::current().unwrap_or_else(Platform::universal),
            product: None,
            allow_pre_release: false,
        }
    }
}

/// One version of an extension, for one platform, as a registry describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub extension: ExtensionRef,
    pub version: String,
    pub target_platform: String,
    /// `engines.vscode`.
    pub engine: Option<String>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub license: Option<String>,
    pub pre_release: bool,
    pub deprecated: bool,
    pub verified: bool,
    /// Extensions it needs, as `publisher.name`: installing it does not
    /// install them.
    pub dependencies: Vec<String>,
    /// Extensions it brings along (an extension pack).
    pub bundled_extensions: Vec<String>,
    pub download_url: String,
    pub sha256_url: Option<String>,
    pub signature_url: Option<String>,
    /// The key the signature was made with, as the registry publishes it.
    pub public_key_url: Option<String>,
}
