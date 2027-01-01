use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::sync::Arc;

use native_osscode_manifest::engine::EngineRequirement;
use serde::Deserialize;

use crate::http::{fetch, HttpError, HttpGet};
use crate::model::{
    check_segment, ExtensionDetails, ExtensionRef, ExtensionSummary, Platform, Release,
    ReleaseQuery, SearchPage, SearchQuery, VersionSelector,
};

pub const DEFAULT_ENDPOINT: &str = "https://open-vsx.org";

/// What a registry may send, bounded.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Longest JSON response read.
    pub max_json_bytes: u64,
    /// Longest VSIX downloaded.
    pub max_download_bytes: u64,
    /// Most versions looked at, newest first, to find one that can be
    /// installed. Some extensions publish pre-releases so often that the
    /// newest stable version is hundreds of versions back.
    pub max_versions_tried: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_json_bytes: 8 << 20,
            max_download_bytes: 512 << 20,
            max_versions_tried: 200,
        }
    }
}

#[derive(Debug)]
pub enum RegistryError {
    /// The request or an identifier is not acceptable.
    Invalid(String),
    Http {
        url: String,
        error: HttpError,
    },
    /// No such extension (or version).
    NotFound(String),
    /// The registry's answer is not what its API says.
    Malformed(String),
    /// The registry reported an error of its own.
    Registry(String),
    /// The extension has no build for this platform, nor a universal one
    /// (or there is no such extension).
    NoBuild {
        extension: String,
        platform: String,
    },
    /// No version can be installed here (pre-release, or a newer VS Code
    /// than this product).
    NoCompatibleVersion {
        tried: Vec<String>,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::Invalid(message) => write!(f, "invalid request: {message}"),
            RegistryError::Http { url, error } => write!(f, "{url}: {error}"),
            RegistryError::NotFound(what) => write!(f, "not found: {what}"),
            RegistryError::Malformed(message) => write!(f, "unexpected answer: {message}"),
            RegistryError::Registry(message) => write!(f, "the registry says: {message}"),
            RegistryError::NoBuild {
                extension,
                platform,
            } => write!(
                f,
                "{extension} has no build for {platform}, nor a universal one (or does not exist)"
            ),
            RegistryError::NoCompatibleVersion { tried } => {
                let shown: Vec<&str> = tried.iter().take(5).map(String::as_str).collect();
                write!(f, "no installable version (")?;
                if tried.is_empty() {
                    f.write_str("none found")?;
                } else {
                    write!(f, "looked at {}", shown.join(", "))?;
                    if tried.len() > shown.len() {
                        write!(f, " and {} more", tried.len() - shown.len())?;
                    }
                }
                f.write_str(")")
            }
        }
    }
}

impl std::error::Error for RegistryError {}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ExtensionJson {
    namespace: String,
    name: String,
    version: String,
    target_platform: Option<String>,
    display_name: Option<String>,
    description: Option<String>,
    license: Option<String>,
    timestamp: Option<String>,
    pre_release: bool,
    deprecated: bool,
    verified: bool,
    download_count: u64,
    average_rating: Option<f64>,
    review_count: u64,
    categories: Vec<String>,
    tags: Vec<String>,
    homepage: Option<String>,
    repository: Option<String>,
    bugs: Option<String>,
    namespace_display_name: Option<String>,
    engines: HashMap<String, String>,
    files: FilesJson,
    downloads: HashMap<String, String>,
    all_versions: HashMap<String, String>,
    dependencies: Vec<RefJson>,
    bundled_extensions: Vec<RefJson>,
    error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FilesJson {
    download: Option<String>,
    sha256: Option<String>,
    signature: Option<String>,
    #[serde(rename = "publicKey")]
    public_key: Option<String>,
    icon: Option<String>,
    readme: Option<String>,
    changelog: Option<String>,
    license: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RefJson {
    namespace: String,
    extension: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct SearchJson {
    offset: u64,
    total_size: u64,
    extensions: Vec<ExtensionJson>,
    error: Option<String>,
}

/// A registry that speaks the Open VSX API.
pub struct OpenVsx {
    endpoint: String,
    http: Arc<dyn HttpGet>,
    limits: Limits,
    allow_loopback_http: bool,
}

impl OpenVsx {
    /// `endpoint` is the registry's base URL (no path): [`DEFAULT_ENDPOINT`],
    /// or a private registry or mirror. It must be `https`.
    pub fn new(endpoint: &str, http: Arc<dyn HttpGet>) -> Result<Self, RegistryError> {
        Self::build(endpoint, http, false)
    }

    /// Like [`OpenVsx::new`], also accepting `http://localhost` and
    /// `http://127.0.0.1` — for tests and a registry run on the same machine.
    pub fn new_allowing_loopback_http(
        endpoint: &str,
        http: Arc<dyn HttpGet>,
    ) -> Result<Self, RegistryError> {
        Self::build(endpoint, http, true)
    }

    fn build(
        endpoint: &str,
        http: Arc<dyn HttpGet>,
        allow_loopback_http: bool,
    ) -> Result<Self, RegistryError> {
        let endpoint = endpoint.trim_end_matches('/').to_string();
        check_url(&endpoint, allow_loopback_http).map_err(RegistryError::Invalid)?;
        Ok(Self {
            endpoint,
            http,
            limits: Limits::default(),
            allow_loopback_http,
        })
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// GETs a URL the registry's API gave us, after checking it is one we
    /// may fetch.
    pub(crate) fn fetch_checked<W: Write>(
        &self,
        url: &str,
        limit: u64,
        sink: W,
    ) -> Result<W, RegistryError> {
        check_url(url, self.allow_loopback_http).map_err(RegistryError::Malformed)?;
        fetch(&*self.http, url, limit, sink)
            .map(|limited| limited.inner)
            .map_err(|error| match error {
                HttpError::Status(404) => RegistryError::NotFound(url.to_string()),
                error => RegistryError::Http {
                    url: url.to_string(),
                    error,
                },
            })
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T, RegistryError> {
        let body = self.fetch_checked(url, self.limits.max_json_bytes, Vec::new())?;
        serde_json::from_slice(&body).map_err(|error| {
            RegistryError::Malformed(format!("{url}: not the JSON the API describes: {error}"))
        })
    }

    /// Whether `url` is on the registry's own host. A page that shows images
    /// the registry points to (icons) loads only those: the registry could
    /// otherwise make the application fetch any address.
    pub fn is_own_url(&self, url: &str) -> bool {
        fn authority(url: &str) -> Option<String> {
            let rest = url.split_once("://")?.1;
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            Some(rest[..end].to_ascii_lowercase())
        }
        match (authority(&self.endpoint), authority(url)) {
            (Some(own), Some(other)) => own == other && !other.contains('@'),
            _ => false,
        }
    }

    /// What the registry says about the latest version of an extension: what
    /// its page shows (description, categories, links, rating, where its
    /// README is). Links that would not pass the same checks as a download
    /// are left out.
    pub fn details(&self, extension: &ExtensionRef) -> Result<ExtensionDetails, RegistryError> {
        let url = format!(
            "{}/api/{}/{}",
            self.endpoint,
            extension.namespace(),
            extension.name()
        );
        let found: ExtensionJson = self.json(&url)?;
        check_answer(&found, extension)?;
        let checked = |link: Option<String>| {
            link.filter(|link| check_url(link, self.allow_loopback_http).is_ok())
        };
        let references = |list: Vec<RefJson>| {
            list.into_iter()
                .map(|reference| format!("{}.{}", reference.namespace, reference.extension))
                .collect()
        };
        Ok(ExtensionDetails {
            extension: extension.clone(),
            display_name: found.display_name,
            description: found.description,
            version: found.version,
            license: found.license,
            categories: found.categories,
            tags: found.tags,
            homepage: found.homepage,
            repository: found.repository,
            bugs: found.bugs,
            publisher: found.namespace_display_name,
            published_at: found.timestamp,
            download_count: found.download_count,
            review_count: found.review_count,
            average_rating: found.average_rating,
            deprecated: found.deprecated,
            pre_release: found.pre_release,
            verified: found.verified,
            engine: found.engines.get("vscode").cloned(),
            icon_url: checked(found.files.icon),
            readme_url: checked(found.files.readme),
            changelog_url: checked(found.files.changelog),
            license_url: checked(found.files.license),
            dependencies: references(found.dependencies),
            bundled_extensions: references(found.bundled_extensions),
        })
    }

    /// A text the registry serves (a README, a changelog), read as UTF-8
    /// (invalid bytes become U+FFFD). Longer than `max_bytes` is an error, as
    /// for any download. The link goes through the same checks as every download.
    pub fn text(&self, url: &str, max_bytes: u64) -> Result<String, RegistryError> {
        let mut body = Vec::new();
        self.fetch_checked(url, max_bytes, &mut body)?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    pub fn search(&self, query: &SearchQuery) -> Result<SearchPage, RegistryError> {
        if query.size == 0 || query.size > 100 {
            return Err(RegistryError::Invalid(format!(
                "a page has 1 to 100 results, not {}",
                query.size
            )));
        }
        let url = format!(
            "{}/api/-/search?query={}&size={}&offset={}",
            self.endpoint,
            percent_encode(&query.text),
            query.size,
            query.offset
        );
        let page: SearchJson = self.json(&url)?;
        if let Some(error) = page.error {
            return Err(RegistryError::Registry(error));
        }
        Ok(SearchPage {
            total: page.total_size,
            offset: page.offset,
            // A result with an identifier we would not put in a URL is
            // dropped, not trusted.
            results: page
                .extensions
                .into_iter()
                .filter_map(|found| {
                    let extension = ExtensionRef::new(&found.namespace, &found.name).ok()?;
                    Some(ExtensionSummary {
                        extension,
                        display_name: found.display_name,
                        description: found.description,
                        version: found.version,
                        download_count: found.download_count,
                        average_rating: found.average_rating,
                        deprecated: found.deprecated,
                        pre_release: found.pre_release,
                        verified: found.verified,
                        icon_url: found
                            .files
                            .icon
                            .filter(|icon| check_url(icon, self.allow_loopback_http).is_ok()),
                    })
                })
                .collect(),
        })
    }

    /// The version of an extension that `query` asks for. For
    /// [`VersionSelector::Latest`], the newest version that can be
    /// installed: older ones are looked at when the newest is a pre-release
    /// or needs a newer VS Code than `query.product`, up to
    /// [`Limits::max_versions_tried`].
    pub fn release(&self, query: &ReleaseQuery) -> Result<Release, RegistryError> {
        match &query.version {
            VersionSelector::Exact(version) => {
                // Aliases are not versions: `Latest` is the way to ask for them.
                if matches!(version.as_str(), "latest" | "pre-release") {
                    return Err(RegistryError::Invalid(format!(
                        "{version:?} is not a version; ask for the latest one"
                    )));
                }
                let release = self.resolve(&query.extension, Some(version), &query.platform)?;
                acceptable(&release, query).map_err(|reason| {
                    RegistryError::NoCompatibleVersion {
                        tried: vec![format!("{version} ({reason})")],
                    }
                })?;
                Ok(release)
            }
            VersionSelector::Latest => self.latest(query),
        }
    }

    /// Walks the versions of the extension, newest first, with Open VSX's
    /// query API: one request gives a page of builds with their pre-release
    /// flag, `engines` and files.
    ///
    /// The platform's own builds and the universal ones are two lists; they
    /// are merged by publication date, so that the newest installable
    /// *version* wins, and for one version the platform's build.
    fn latest(&self, query: &ReleaseQuery) -> Result<Release, RegistryError> {
        check_segment("platform", query.platform.as_str()).map_err(RegistryError::Invalid)?;
        let mut own = BuildList::new(self, &query.extension, query.platform.as_str());
        let mut universal = if query.platform.is_universal() {
            None
        } else {
            Some(BuildList::new(self, &query.extension, "universal"))
        };
        let mut seen = std::collections::HashSet::new();
        let mut tried = Vec::new();
        // A registry could repeat one version for ever: builds are bounded
        // too, not only distinct versions.
        let mut builds_left = self
            .limits
            .max_versions_tried
            .saturating_mul(BUILDS_PER_VERSION);
        while seen.len() < self.limits.max_versions_tried && builds_left > 0 {
            let take_own = match (
                own.peek()?,
                universal
                    .as_mut()
                    .map(BuildList::peek)
                    .transpose()?
                    .flatten(),
            ) {
                (None, None) => break,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                // The same version: the platform's own build, whatever the
                // order they were published in. Otherwise the newer one.
                (Some(a), Some(b)) => a.version == b.version || a.timestamp >= b.timestamp,
            };
            let (found, platform) = if take_own {
                (own.take(), query.platform.as_str())
            } else {
                (universal.as_mut().and_then(BuildList::take), "universal")
            };
            let Some(found) = found else { break };
            builds_left -= 1;
            check_answer(&found, &query.extension)?;
            if !seen.insert(found.version.clone()) {
                continue;
            }
            let version = found.version.clone();
            let release = self.release_from(&query.extension, found, platform.to_string())?;
            match acceptable(&release, query) {
                Ok(()) => return Ok(release),
                Err(reason) => tried.push(format!("{version} ({reason})")),
            }
        }
        if seen.is_empty() {
            Err(RegistryError::NoBuild {
                extension: query.extension.to_string(),
                platform: query.platform.as_str().to_string(),
            })
        } else {
            Err(RegistryError::NoCompatibleVersion { tried })
        }
    }

    /// One version, built for `platform` or, failing that, universal.
    fn resolve(
        &self,
        extension: &ExtensionRef,
        version: Option<&str>,
        platform: &Platform,
    ) -> Result<Release, RegistryError> {
        if let Some(version) = version {
            check_segment("version", version).map_err(RegistryError::Invalid)?;
        }
        let version_part = version.map(|v| format!("/{v}")).unwrap_or_default();
        let base = format!(
            "{}/api/{}/{}{}",
            self.endpoint,
            extension.namespace(),
            extension.name(),
            version_part
        );
        let first: ExtensionJson = self.json(&base)?;
        check_answer(&first, extension)?;
        // The registry answers for the version that was asked, or it lies.
        if version.is_some_and(|asked| !first.version.eq_ignore_ascii_case(asked)) {
            return Err(RegistryError::Malformed(format!(
                "asked for version {}, got {}",
                version.unwrap_or_default(),
                first.version
            )));
        }

        // Which builds this version has: the `downloads` map, or just the
        // one the answer describes.
        let described = first
            .target_platform
            .clone()
            .unwrap_or_else(|| "universal".into());
        let available: Vec<&str> = if first.downloads.is_empty() {
            vec![described.as_str()]
        } else {
            first.downloads.keys().map(String::as_str).collect()
        };
        let chosen = if available.contains(&platform.as_str()) {
            platform.as_str().to_string()
        } else if available.contains(&"universal") {
            "universal".to_string()
        } else {
            return Err(RegistryError::NoBuild {
                extension: extension.to_string(),
                platform: platform.as_str().to_string(),
            });
        };

        let details = if chosen == described {
            first
        } else {
            check_segment("platform", &chosen).map_err(RegistryError::Malformed)?;
            check_segment("version", &first.version).map_err(RegistryError::Malformed)?;
            let url = format!(
                "{}/api/{}/{}/{}/{}",
                self.endpoint,
                extension.namespace(),
                extension.name(),
                chosen,
                first.version
            );
            let platform_build: ExtensionJson = self.json(&url)?;
            check_answer(&platform_build, extension)?;
            if !platform_build.version.eq_ignore_ascii_case(&first.version) {
                return Err(RegistryError::Malformed(format!(
                    "asked for version {}, got {}",
                    first.version, platform_build.version
                )));
            }
            platform_build
        };
        self.release_from(extension, details, chosen)
    }

    fn release_from(
        &self,
        extension: &ExtensionRef,
        details: ExtensionJson,
        target_platform: String,
    ) -> Result<Release, RegistryError> {
        check_segment("version", &details.version).map_err(RegistryError::Malformed)?;
        let url = |what: &str, value: Option<String>| -> Result<Option<String>, RegistryError> {
            match value {
                None => Ok(None),
                Some(url) => check_url(&url, self.allow_loopback_http)
                    .map(|()| Some(url))
                    .map_err(|reason| RegistryError::Malformed(format!("{what}: {reason}"))),
            }
        };
        let download_url = url("download", details.files.download)?.ok_or_else(|| {
            RegistryError::Malformed("the release has no download URL".to_string())
        })?;
        let references = |list: Vec<RefJson>| -> Vec<String> {
            list.into_iter()
                .filter(|item| ExtensionRef::new(&item.namespace, &item.extension).is_ok())
                .map(|item| format!("{}.{}", item.namespace, item.extension))
                .collect()
        };
        Ok(Release {
            extension: extension.clone(),
            version: details.version,
            target_platform,
            engine: details.engines.get("vscode").cloned(),
            display_name: details.display_name,
            description: details.description,
            license: details.license,
            pre_release: details.pre_release,
            deprecated: details.deprecated,
            verified: details.verified,
            dependencies: references(details.dependencies),
            bundled_extensions: references(details.bundled_extensions),
            download_url,
            sha256_url: url("sha256", details.files.sha256)?,
            signature_url: url("signature", details.files.signature)?,
            public_key_url: url("public key", details.files.public_key)?,
        })
    }
}

/// Builds looked at per version wanted: its own platform's and the universal
/// one, with some room for the registry's habits.
const BUILDS_PER_VERSION: usize = 4;

/// The builds of an extension for one target platform, newest first,
/// fetched a page at a time.
struct BuildList<'a> {
    registry: &'a OpenVsx,
    extension: &'a ExtensionRef,
    platform: &'a str,
    offset: u64,
    total: u64,
    page: std::collections::VecDeque<ExtensionJson>,
    exhausted: bool,
}

impl<'a> BuildList<'a> {
    const PAGE: u64 = 50;

    fn new(registry: &'a OpenVsx, extension: &'a ExtensionRef, platform: &'a str) -> Self {
        Self {
            registry,
            extension,
            platform,
            offset: 0,
            total: 0,
            page: Default::default(),
            exhausted: false,
        }
    }

    /// The newest build not taken yet, fetching the next page when needed.
    fn peek(&mut self) -> Result<Option<&ExtensionJson>, RegistryError> {
        if self.page.is_empty() && !self.exhausted {
            let url = format!(
                "{}/api/-/query?namespaceName={}&extensionName={}&includeAllVersions=true&targetPlatform={}&size={}&offset={}",
                self.registry.endpoint,
                self.extension.namespace(),
                self.extension.name(),
                self.platform,
                Self::PAGE,
                self.offset
            );
            // A registry that answers 404 for "nothing" is read as an empty list.
            let page: SearchJson = match self.registry.json(&url) {
                Err(RegistryError::NotFound(_)) => SearchJson::default(),
                other => other?,
            };
            if let Some(error) = page.error {
                return Err(RegistryError::Registry(error));
            }
            self.total = page.total_size;
            self.offset += Self::PAGE;
            self.exhausted = page.extensions.is_empty() || self.offset >= self.total;
            self.page = page.extensions.into();
        }
        Ok(self.page.front())
    }

    fn take(&mut self) -> Option<ExtensionJson> {
        self.page.pop_front()
    }
}

/// Why a release cannot be installed under `query`, or `Ok`.
fn acceptable(release: &Release, query: &ReleaseQuery) -> Result<(), String> {
    if release.pre_release && !query.allow_pre_release {
        return Err("pre-release".into());
    }
    if let (Some(product), Some(engine)) = (&query.product, &release.engine) {
        EngineRequirement::parse(engine)
            .check_install(product)
            .map_err(|mismatch| format!("needs VS Code {engine}: {mismatch:?}"))?;
    }
    Ok(())
}

/// The answer is about the extension that was asked for (a registry, or a
/// man in the middle, could send another), and is not an error.
fn check_answer(answer: &ExtensionJson, asked: &ExtensionRef) -> Result<(), RegistryError> {
    if let Some(error) = &answer.error {
        return Err(RegistryError::Registry(error.clone()));
    }
    let same = answer.namespace.eq_ignore_ascii_case(asked.namespace())
        && answer.name.eq_ignore_ascii_case(asked.name());
    if same {
        Ok(())
    } else {
        Err(RegistryError::Malformed(format!(
            "asked for {asked}, got {}.{}",
            answer.namespace, answer.name
        )))
    }
}

/// A URL the registry gave us (or the endpoint): `https`, with a host, no
/// credentials, nothing a URL should not contain. `http` only for loopback,
/// when allowed.
pub(crate) fn check_url(url: &str, allow_loopback_http: bool) -> Result<(), String> {
    if url.len() > 2048 || url.bytes().any(|byte| byte <= b' ' || byte == 0x7f) {
        return Err(format!("{url:.80?} is not a usable URL"));
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("{url:.80?} is not an absolute URL"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(format!("{url:.80?} has no host, or has credentials"));
    }
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, port)| {
            if port.bytes().all(|b| b.is_ascii_digit()) {
                host
            } else {
                authority
            }
        });
    match scheme {
        "https" => Ok(()),
        "http" if allow_loopback_http && matches!(host, "localhost" | "127.0.0.1" | "[::1]") => {
            Ok(())
        }
        _ => Err(format!("{url:.80?} is not an https URL")),
    }
}

/// Percent-encodes everything but unreserved characters.
fn percent_encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_urls_without_credentials_are_fetched() {
        for ok in ["https://open-vsx.org", "https://host:8443/a/b?c=d"] {
            assert!(check_url(ok, false).is_ok(), "{ok}");
        }
        for bad in [
            "http://open-vsx.org",
            "ftp://x/y",
            "file:///etc/passwd",
            "https://user:pw@host/",
            "https://",
            "https:///path",
            "//host/path",
            "https://host/a b",
            "https://host\\evil/",
            "javascript:alert(1)",
        ] {
            assert!(check_url(bad, false).is_err(), "{bad}");
        }
        assert!(check_url("http://127.0.0.1:8080/x", true).is_ok());
        assert!(check_url("http://localhost/x", true).is_ok());
        assert!(check_url("http://127.0.0.1.evil.com/x", true).is_err());
        assert!(check_url("http://127.0.0.1:8080/x", false).is_err());
    }

    #[test]
    fn search_text_is_percent_encoded() {
        assert_eq!(percent_encode("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
        assert_eq!(percent_encode("rust-analyzer_1.0~x"), "rust-analyzer_1.0~x");
    }
}
