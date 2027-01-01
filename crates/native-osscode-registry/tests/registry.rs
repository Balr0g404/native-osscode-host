//! The registry client against a fake Open VSX server on loopback, serving the
//! repository's real VSIX fixtures.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use native_osscode_manifest::ProductVersion;
use native_osscode_registry::{
    install, install_signed, ExtensionDetails, ExtensionRef, HttpError, HttpGet, InstallError,
    Limits, OpenVsx, Platform, RegistryError, Release, ReleaseQuery, SearchQuery, SignatureError,
    Unsigned, VersionSelector,
};
use native_osscode_vsix::{IfInstalled, Installer};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/vsix")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("registry-test-{label}-{}", std::process::id()));
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// What the fake server answers: path (with query) -> (status, body, location).
type Answers = HashMap<String, (u16, Vec<u8>, Option<String>)>;

#[derive(Clone, Default)]
struct Routes(Arc<Mutex<Answers>>, Arc<AtomicUsize>);

impl Routes {
    fn json(&self, path: &str, value: Value) {
        self.0
            .lock()
            .unwrap()
            .insert(path.into(), (200, value.to_string().into_bytes(), None));
    }
    fn bytes(&self, path: &str, body: Vec<u8>) {
        self.0
            .lock()
            .unwrap()
            .insert(path.into(), (200, body, None));
    }
    fn requests(&self) -> usize {
        self.1.load(Ordering::Relaxed)
    }
    fn redirect(&self, path: &str, to: &str) {
        self.0
            .lock()
            .unwrap()
            .insert(path.into(), (302, Vec::new(), Some(to.into())));
    }
}

fn serve(routes: Routes) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let routes = routes.clone();
            std::thread::spawn(move || answer(stream, routes));
        }
    });
    format!("http://127.0.0.1:{}", address.port())
}

fn answer(mut stream: TcpStream, routes: Routes) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(count) => request.extend_from_slice(&buffer[..count]),
        }
    }
    routes.1.fetch_add(1, Ordering::Relaxed);
    let line = String::from_utf8_lossy(&request);
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let found = routes.0.lock().unwrap().get(&path).cloned();
    let (status, body, location) = found.unwrap_or((404, b"{\"error\":\"nope\"}".to_vec(), None));
    let mut head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(location) = location {
        head.push_str(&format!("Location: {location}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).ok();
    stream.write_all(&body).ok();
}

/// A blocking HTTP/1.1 client for the fake server; follows redirects.
struct Loopback;

impl HttpGet for Loopback {
    fn get(&self, url: &str, max_bytes: u64, sink: &mut dyn Write) -> Result<(), HttpError> {
        let mut url = url.to_string();
        for _ in 0..5 {
            let rest = url
                .strip_prefix("http://")
                .ok_or_else(|| HttpError::Other(format!("not http: {url}")))?;
            let (host, path) = rest
                .split_once('/')
                .map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
            let mut stream = TcpStream::connect(host).map_err(HttpError::Io)?;
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
            )
            .map_err(HttpError::Io)?;
            let mut response = Vec::new();
            stream.read_to_end(&mut response).map_err(HttpError::Io)?;
            let split = response
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .ok_or_else(|| HttpError::Other("no headers".into()))?;
            let head = String::from_utf8_lossy(&response[..split]).to_string();
            let status: u16 = head
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if status == 302 {
                let location = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Location: "))
                    .unwrap_or("");
                url = if location.starts_with("http") {
                    location.to_string()
                } else {
                    format!("http://{host}{location}")
                };
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(HttpError::Status(status));
            }
            let body = &response[split + 4..];
            // A client that cannot write all of it reports it, as the contract says.
            for chunk in body.chunks(8192) {
                sink.write_all(chunk).map_err(HttpError::Io)?;
            }
            let _ = max_bytes;
            return Ok(());
        }
        Err(HttpError::Other("too many redirects".into()))
    }
}

fn registry(routes: &Routes) -> (OpenVsx, String) {
    let base = serve(routes.clone());
    (
        OpenVsx::new_allowing_loopback_http(&base, Arc::new(Loopback)).unwrap(),
        base,
    )
}

/// An Open VSX extension document.
fn extension(
    base: &str,
    ns: &str,
    name: &str,
    version: &str,
    platform: &str,
    extra: Value,
) -> Value {
    let mut value = json!({
        "namespace": ns, "name": name, "version": version, "targetPlatform": platform,
        "displayName": name, "engines": { "vscode": "^1.0.0" },
        "files": {
            "download": format!("{base}/files/{ns}.{name}-{version}.vsix"),
            "sha256": format!("{base}/files/{ns}.{name}-{version}.sha256"),
            "signature": format!("{base}/files/{ns}.{name}-{version}.sigzip"),
        },
        "allVersions": {}, "downloads": {},
    });
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    value
}

/// One page of Open VSX's query API, newest version first.
fn versions_page(
    routes: &Routes,
    ns: &str,
    name: &str,
    platform: &str,
    offset: u32,
    total: u32,
    docs: Vec<Value>,
) {
    routes.json(
        &format!("/api/-/query?namespaceName={ns}&extensionName={name}&includeAllVersions=true&targetPlatform={platform}&size=50&offset={offset}"),
        json!({ "offset": offset, "totalSize": total, "extensions": docs }),
    );
}

fn catppuccin_release_routes(routes: &Routes, base: &str) -> Vec<u8> {
    let vsix = fixture("Catppuccin.catppuccin-vsc-3.19.0.vsix");
    versions_page(
        routes,
        "Catppuccin",
        "catppuccin-vsc",
        "linux-x64",
        0,
        0,
        vec![],
    );
    versions_page(
        routes,
        "Catppuccin",
        "catppuccin-vsc",
        "universal",
        0,
        1,
        vec![extension(
            base,
            "Catppuccin",
            "catppuccin-vsc",
            "3.19.0",
            "universal",
            json!({}),
        )],
    );
    // The download goes through a redirect, as Open VSX's does.
    routes.redirect(
        "/files/Catppuccin.catppuccin-vsc-3.19.0.vsix",
        &format!("{base}/cdn/c.vsix"),
    );
    routes.bytes("/cdn/c.vsix", vsix.clone());
    routes.bytes(
        "/files/Catppuccin.catppuccin-vsc-3.19.0.sha256",
        format!("{}\n", sha256(&vsix)).into_bytes(),
    );
    vsix
}

fn query(id: &str) -> ReleaseQuery {
    let mut query = ReleaseQuery::latest(ExtensionRef::parse(id).unwrap());
    query.platform = Platform::new("linux-x64").unwrap();
    query
}

#[test]
fn search_returns_hits_and_drops_those_with_unusable_identifiers() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    routes.json(
        "/api/-/search?query=cat%20ppu&size=2&offset=0",
        json!({ "offset": 0, "totalSize": 29, "extensions": [
            extension(&base, "Catppuccin", "catppuccin-vsc", "3.19.0", "universal", json!({"downloadCount": 5, "averageRating": 4.5, "verified": true})),
            extension(&base, "../evil", "x", "1.0.0", "universal", json!({})),
            extension(&base, "ok", "a/b", "1.0.0", "universal", json!({})),
        ]}),
    );
    let mut search = SearchQuery::new("cat ppu");
    search.size = 2;
    let page = registry.search(&search).unwrap();
    assert_eq!((page.total, page.results.len()), (29, 1));
    assert_eq!(
        page.results[0].extension.to_string(),
        "Catppuccin.catppuccin-vsc"
    );
    assert!(page.results[0].verified && page.results[0].download_count == 5);

    search.size = 101;
    assert!(matches!(
        registry.search(&search),
        Err(RegistryError::Invalid(_))
    ));
}

#[test]
fn identifiers_that_could_escape_a_url_or_a_path_are_refused() {
    for (namespace, name) in [
        ("..", "x"),
        ("a", ".."),
        ("a/b", "c"),
        ("a", "b?c"),
        ("a b", "c"),
        ("", "c"),
        (".hidden", "c"),
        ("a", "b%2e"),
    ] {
        assert!(
            ExtensionRef::new(namespace, name).is_err(),
            "{namespace}.{name}"
        );
    }
    assert!(ExtensionRef::parse("no-dot").is_err());
    assert_eq!(
        ExtensionRef::parse("ms-python.python").unwrap().key(),
        "ms-python.python"
    );
}

#[test]
fn a_platform_build_is_preferred_to_the_universal_one() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let mut linux = extension(&base, "ns", "ext", "2.0.0", "linux-x64", json!({}));
    linux["files"]["download"] = json!(format!("{base}/files/linux.vsix"));
    versions_page(&routes, "ns", "ext", "linux-x64", 0, 1, vec![linux]);
    versions_page(&routes, "ns", "ext", "win32-x64", 0, 0, vec![]);
    versions_page(
        &routes,
        "ns",
        "ext",
        "universal",
        0,
        1,
        vec![extension(
            &base,
            "ns",
            "ext",
            "2.0.0",
            "universal",
            json!({}),
        )],
    );

    let release = registry.release(&query("ns.ext")).unwrap();
    assert_eq!(release.target_platform, "linux-x64");
    assert!(release.download_url.ends_with("/files/linux.vsix"));

    // A platform without its own build gets the universal one.
    let mut other = query("ns.ext");
    other.platform = Platform::new("win32-x64").unwrap();
    assert_eq!(
        registry.release(&other).unwrap().target_platform,
        "universal"
    );
}

#[test]
fn an_extension_with_no_build_for_the_platform_is_reported() {
    let routes = Routes::default();
    let (registry, _base) = registry(&routes);
    versions_page(&routes, "ns", "ext", "linux-x64", 0, 0, vec![]);
    versions_page(&routes, "ns", "ext", "universal", 0, 0, vec![]);
    assert!(matches!(
        registry.release(&query("ns.ext")),
        Err(RegistryError::NoBuild { .. })
    ));
}

#[test]
fn latest_skips_pre_releases_and_versions_needing_a_newer_vs_code() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    versions_page(&routes, "ns", "ext", "linux-x64", 0, 0, vec![]);
    // 3.0.0 is a pre-release, 2.1.0 wants VS Code 1.95, 2.0.0 is fine.
    versions_page(
        &routes,
        "ns",
        "ext",
        "universal",
        0,
        3,
        vec![
            extension(
                &base,
                "ns",
                "ext",
                "3.0.0",
                "universal",
                json!({"preRelease": true}),
            ),
            extension(
                &base,
                "ns",
                "ext",
                "2.1.0",
                "universal",
                json!({"engines": {"vscode": "^1.95.0"}}),
            ),
            extension(
                &base,
                "ns",
                "ext",
                "2.0.0",
                "universal",
                json!({"engines": {"vscode": "^1.80.0"}}),
            ),
        ],
    );

    let mut wanted = query("ns.ext");
    wanted.product = ProductVersion::parse("1.90.0");
    assert_eq!(registry.release(&wanted).unwrap().version, "2.0.0");

    // Without a product to check, only the pre-release is skipped.
    wanted.product = None;
    assert_eq!(registry.release(&wanted).unwrap().version, "2.1.0");

    // Pre-releases are installable when asked for.
    wanted.allow_pre_release = true;
    assert_eq!(registry.release(&wanted).unwrap().version, "3.0.0");

    // By version: the pre-release needs to be allowed.
    routes.json(
        "/api/ns/ext/3.0.0",
        extension(
            &base,
            "ns",
            "ext",
            "3.0.0",
            "universal",
            json!({"preRelease": true}),
        ),
    );
    let mut exact = query("ns.ext");
    exact.version = VersionSelector::Exact("3.0.0".into());
    assert!(matches!(
        registry.release(&exact),
        Err(RegistryError::NoCompatibleVersion { .. })
    ));
    exact.allow_pre_release = true;
    assert_eq!(registry.release(&exact).unwrap().version, "3.0.0");
}

#[test]
fn the_newest_version_wins_and_for_one_version_the_platform_build() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let at = |month: &str| json!({ "timestamp": format!("2026-{month}-01T00:00:00Z") });
    // The platform has 1.0.0 only; the universal list has the newer 2.0.0.
    versions_page(
        &routes,
        "ns",
        "ext",
        "linux-x64",
        0,
        1,
        vec![extension(
            &base,
            "ns",
            "ext",
            "1.0.0",
            "linux-x64",
            at("01"),
        )],
    );
    versions_page(
        &routes,
        "ns",
        "ext",
        "universal",
        0,
        2,
        vec![
            extension(&base, "ns", "ext", "2.0.0", "universal", at("06")),
            extension(&base, "ns", "ext", "1.0.0", "universal", at("01")),
        ],
    );
    let release = registry.release(&query("ns.ext")).unwrap();
    assert_eq!(
        (release.version.as_str(), release.target_platform.as_str()),
        ("2.0.0", "universal")
    );

    // Once the platform has 2.0.0 too, its build is the one.
    versions_page(
        &routes,
        "ns",
        "ext",
        "linux-x64",
        0,
        2,
        vec![
            extension(&base, "ns", "ext", "2.0.0", "linux-x64", at("06")),
            extension(&base, "ns", "ext", "1.0.0", "linux-x64", at("01")),
        ],
    );
    let release = registry.release(&query("ns.ext")).unwrap();
    assert_eq!(
        (release.version.as_str(), release.target_platform.as_str()),
        ("2.0.0", "linux-x64")
    );

    // A pre-release platform build does not hide an older stable universal one
    // when it is the platform's only recent build.
    versions_page(
        &routes,
        "ns",
        "ext",
        "linux-x64",
        0,
        1,
        vec![extension(&base, "ns", "ext", "3.0.0", "linux-x64", {
            let mut v = at("09");
            v["preRelease"] = json!(true);
            v
        })],
    );
    let release = registry.release(&query("ns.ext")).unwrap();
    assert_eq!(
        (release.version.as_str(), release.target_platform.as_str()),
        ("2.0.0", "universal")
    );
}

#[test]
fn the_search_for_an_installable_version_goes_through_pages_and_stops_at_the_limit() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    // 120 pre-releases, then one stable version: pages of 50.
    let nightly = |n: u32| {
        extension(
            &base,
            "ns",
            "ext",
            &format!("1.0.{n}"),
            "universal",
            json!({"preRelease": true}),
        )
    };
    let page = |from: u32, to: u32| (from..to).map(nightly).collect::<Vec<_>>();
    versions_page(&routes, "ns", "ext", "linux-x64", 0, 0, vec![]);
    versions_page(&routes, "ns", "ext", "universal", 0, 121, page(0, 50));
    versions_page(&routes, "ns", "ext", "universal", 50, 121, page(50, 100));
    let mut last = page(100, 120);
    last.push(extension(
        &base,
        "ns",
        "ext",
        "0.9.0",
        "universal",
        json!({}),
    ));
    versions_page(&routes, "ns", "ext", "universal", 100, 121, last);

    assert_eq!(registry.release(&query("ns.ext")).unwrap().version, "0.9.0");

    // Told not to look further than two pages, it does not find the stable one.
    let limited = OpenVsx::new_allowing_loopback_http(&base, Arc::new(Loopback))
        .unwrap()
        .with_limits(Limits {
            max_versions_tried: 100,
            ..Limits::default()
        });
    match limited.release(&query("ns.ext")) {
        Err(RegistryError::NoCompatibleVersion { tried }) => assert_eq!(tried.len(), 100),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_answer_about_another_extension_or_with_unusable_urls_is_refused() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    versions_page(
        &routes,
        "ns",
        "ext",
        "linux-x64",
        0,
        1,
        vec![extension(
            &base,
            "other",
            "thing",
            "1.0.0",
            "linux-x64",
            json!({}),
        )],
    );
    assert!(matches!(
        registry.release(&query("ns.ext")),
        Err(RegistryError::Malformed(_))
    ));

    for bad in [
        "file:///etc/passwd",
        "ftp://host/x.vsix",
        "https://user:pw@host/x",
        "javascript:alert(1)",
    ] {
        let mut document = extension(&base, "ns", "ext2", "1.0.0", "linux-x64", json!({}));
        document["files"]["download"] = json!(bad);
        versions_page(&routes, "ns", "ext2", "linux-x64", 0, 1, vec![document]);
        assert!(
            matches!(
                registry.release(&query("ns.ext2")),
                Err(RegistryError::Malformed(_))
            ),
            "{bad}"
        );
    }
    // A version number that could escape its path segment.
    let evil = extension(&base, "ns", "ext3", "../../etc", "linux-x64", json!({}));
    versions_page(&routes, "ns", "ext3", "linux-x64", 0, 1, vec![evil]);
    assert!(matches!(
        registry.release(&query("ns.ext3")),
        Err(RegistryError::Malformed(_))
    ));

    // An error from the registry is reported as such.
    routes.json(
        "/api/-/query?namespaceName=ns&extensionName=gone&includeAllVersions=true&targetPlatform=linux-x64&size=50&offset=0",
        json!({"error": "Extension not found: ns.gone"}),
    );
    assert!(matches!(
        registry.release(&query("ns.gone")),
        Err(RegistryError::Registry(_))
    ));
    // By exact version, an unknown one is just not found.
    let mut exact = query("ns.unknown");
    exact.version = VersionSelector::Exact("1.0.0".into());
    assert!(matches!(
        registry.release(&exact),
        Err(RegistryError::NotFound(_))
    ));
}

#[test]
fn a_registry_that_repeats_one_version_for_ever_is_cut_short() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let registry = registry.with_limits(Limits {
        max_versions_tried: 10,
        ..Limits::default()
    });
    // Every page: the same 50 builds of one pre-release, and a total that never ends.
    let page = |platform: &str| -> Vec<Value> {
        (0..50)
            .map(|_| {
                extension(
                    &base,
                    "ns",
                    "ext",
                    "1.0.0",
                    platform,
                    json!({"preRelease": true}),
                )
            })
            .collect()
    };
    for offset in (0..2000).step_by(50) {
        versions_page(
            &routes,
            "ns",
            "ext",
            "linux-x64",
            offset,
            u32::MAX,
            page("linux-x64"),
        );
        versions_page(
            &routes,
            "ns",
            "ext",
            "universal",
            offset,
            u32::MAX,
            page("universal"),
        );
    }
    assert!(matches!(
        registry.release(&query("ns.ext")),
        Err(RegistryError::NoCompatibleVersion { .. })
    ));
    assert!(routes.requests() <= 6, "{} requests", routes.requests());
}

#[test]
fn an_exact_version_must_be_the_one_the_registry_answers_for() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    // Asked for 1.0.0, the registry offers 9.9.9.
    routes.json(
        "/api/a/b/1.0.0",
        extension(&base, "a", "b", "9.9.9", "universal", json!({})),
    );
    let mut exact = query("a.b");
    exact.version = VersionSelector::Exact("1.0.0".into());
    assert!(matches!(
        registry.release(&exact),
        Err(RegistryError::Malformed(_))
    ));

    // Same through the platform's own build.
    routes.json(
        "/api/a/c/1.0.0",
        extension(
            &base,
            "a",
            "c",
            "1.0.0",
            "universal",
            json!({"downloads": {"linux-x64": "x", "universal": "x"}}),
        ),
    );
    routes.json(
        "/api/a/c/linux-x64/1.0.0",
        extension(&base, "a", "c", "2.0.0", "linux-x64", json!({})),
    );
    exact.extension = ExtensionRef::parse("a.c").unwrap();
    assert!(matches!(
        registry.release(&exact),
        Err(RegistryError::Malformed(_))
    ));

    // An alias is not a version.
    for alias in ["latest", "pre-release"] {
        exact.version = VersionSelector::Exact(alias.into());
        assert!(
            matches!(registry.release(&exact), Err(RegistryError::Invalid(_))),
            "{alias}"
        );
    }
}

#[test]
fn the_platform_build_wins_for_a_version_even_if_published_before_the_universal_one() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let at = |time: &str| json!({ "timestamp": format!("2026-06-01T00:00:{time}Z") });
    versions_page(
        &routes,
        "ns",
        "ext",
        "linux-x64",
        0,
        1,
        vec![extension(
            &base,
            "ns",
            "ext",
            "2.0.0",
            "linux-x64",
            at("01"),
        )],
    );
    versions_page(
        &routes,
        "ns",
        "ext",
        "universal",
        0,
        1,
        vec![extension(
            &base,
            "ns",
            "ext",
            "2.0.0",
            "universal",
            at("05"),
        )],
    );
    assert_eq!(
        registry.release(&query("ns.ext")).unwrap().target_platform,
        "linux-x64"
    );
}

#[test]
fn an_endpoint_must_be_https() {
    for endpoint in [
        "http://open-vsx.org",
        "ftp://x",
        "open-vsx.org",
        "https://user@host",
    ] {
        assert!(
            OpenVsx::new(endpoint, Arc::new(Loopback)).is_err(),
            "{endpoint}"
        );
    }
    assert!(OpenVsx::new("https://open-vsx.org/", Arc::new(Loopback)).is_ok());
    assert!(OpenVsx::new("http://127.0.0.1:1", Arc::new(Loopback)).is_err());
}

fn installer(dir: &TempDir) -> (Installer, PathBuf, PathBuf) {
    let extensions = dir.0.join("extensions");
    let scratch = dir.0.join("downloads");
    (Installer::new(&extensions), extensions, scratch)
}

fn leftovers(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[test]
fn a_release_is_downloaded_verified_and_installed() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let vsix = catppuccin_release_routes(&routes, &base);
    let dir = TempDir::new("install");
    let (installer, extensions, scratch) = installer(&dir);

    let release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();
    let installed = install(
        &registry,
        &installer,
        &scratch,
        &release,
        IfInstalled::Replace,
    )
    .unwrap();
    assert_eq!(installed.sha256, sha256(&vsix));
    assert!(!installed.signature_checked);
    assert_eq!(installed.extension.manifest.version, "3.19.0");
    assert!(installed.extension.location.starts_with(&extensions));
    assert!(installed.extension.location.join("package.json").is_file());
    assert_eq!(leftovers(&scratch), 0, "the download does not stay");
}

#[test]
fn a_download_that_does_not_match_its_checksum_installs_nothing() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let mut vsix = catppuccin_release_routes(&routes, &base);
    let release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();
    // Tampered in transit: the file changes, the published checksum does not.
    *vsix.last_mut().unwrap() ^= 1;
    routes.bytes("/cdn/c.vsix", vsix);
    let dir = TempDir::new("tampered");
    let (installer, extensions, scratch) = installer(&dir);

    let error = install(
        &registry,
        &installer,
        &scratch,
        &release,
        IfInstalled::Replace,
    )
    .unwrap_err();
    assert!(
        matches!(error, InstallError::ChecksumMismatch { .. }),
        "{error}"
    );
    assert_eq!(leftovers(&extensions), 0, "nothing was installed");
    assert_eq!(leftovers(&scratch), 0, "the download does not stay");
}

/// The archive Open VSX makes of a signature of `signed`, by a key of `seed`,
/// and that key.
fn signature_of(signed: &[u8], seed: u8) -> (Vec<u8>, Vec<u8>) {
    let pair = ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new([seed; 32]));
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file(".signature.manifest", options).unwrap();
    std::io::Write::write_all(&mut archive, b"{}").unwrap();
    archive.start_file(".signature.sig", options).unwrap();
    std::io::Write::write_all(&mut archive, &pair.sk.sign(signed, None)[..]).unwrap();
    (
        archive.finish().unwrap().into_inner(),
        pair.pk.to_pem().into_bytes(),
    )
}

#[test]
fn a_signature_is_checked_against_the_download() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let vsix = catppuccin_release_routes(&routes, &base);
    let dir = TempDir::new("signed");
    let (installer, extensions, scratch) = installer(&dir);
    let mut release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();
    let install = |release: &Release, unsigned| {
        install_signed(
            &registry,
            &installer,
            &scratch,
            release,
            IfInstalled::Replace,
            unsigned,
        )
    };
    // No key: as if it were not signed.
    let refused = install(&release, Unsigned::Refuse).unwrap_err();
    assert!(matches!(refused, InstallError::NotSigned), "{refused}");

    release.public_key_url = Some(format!("{base}/key"));
    let archive = "/files/Catppuccin.catppuccin-vsc-3.19.0.sigzip";
    let (good, key) = signature_of(&vsix, 1);
    let (of_another_file, _) = signature_of(b"another file", 1);
    let (by_another_key, _) = signature_of(&vsix, 2);
    for (signature, key, mismatch) in [
        (&of_another_file, &key, true),
        (&by_another_key, &key, true),
        (&b"not a zip".to_vec(), &key, false),
        (&good, &b"not a key".to_vec(), false),
    ] {
        routes.bytes(archive, signature.clone());
        routes.bytes("/key", key.clone());
        let error = install(&release, Unsigned::Accept).unwrap_err();
        let InstallError::Signature(reason) = &error else {
            panic!("{error}");
        };
        assert_eq!(*reason == SignatureError::Mismatch, mismatch, "{error}");
    }
    assert_eq!(leftovers(&extensions), 0, "nothing was installed");
    assert_eq!(leftovers(&scratch), 0, "the download does not stay");

    routes.bytes(archive, good);
    routes.bytes("/key", key);
    let installed = install(&release, Unsigned::Refuse).unwrap();
    assert!(installed.signature_checked);
    assert_eq!(installed.signing_key.map(|key| key.len()), Some(64));
}

/// What Open VSX itself published, so that the format is theirs and not ours.
#[test]
fn a_signature_of_open_vsx_is_read() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let vsix = catppuccin_release_routes(&routes, &base);
    routes.bytes(
        "/files/Catppuccin.catppuccin-vsc-3.19.0.sigzip",
        fixture("Catppuccin.catppuccin-vsc-3.19.0.sigzip"),
    );
    routes.bytes("/key", fixture("open-vsx.pem"));
    let dir = TempDir::new("openvsx");
    let (installer, _, scratch) = installer(&dir);
    let mut release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();
    release.public_key_url = Some(format!("{base}/key"));
    let installed = install(
        &registry,
        &installer,
        &scratch,
        &release,
        IfInstalled::Replace,
    )
    .unwrap();
    assert_eq!(installed.sha256, sha256(&vsix));
    assert!(installed.signature_checked);
}

#[test]
fn a_package_that_is_not_the_one_asked_for_is_refused() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    catppuccin_release_routes(&routes, &base);
    // The registry serves Prettier's VSIX, with a matching checksum, under Catppuccin's name.
    let other = fixture("esbenp.prettier-vscode-12.4.0.vsix");
    routes.bytes("/cdn/c.vsix", other.clone());
    routes.bytes(
        "/files/Catppuccin.catppuccin-vsc-3.19.0.sha256",
        sha256(&other).into_bytes(),
    );
    let release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();
    let dir = TempDir::new("wrong");
    let (installer, extensions, scratch) = installer(&dir);

    let error = install(
        &registry,
        &installer,
        &scratch,
        &release,
        IfInstalled::Replace,
    )
    .unwrap_err();
    assert!(
        matches!(error, InstallError::WrongPackage { .. }),
        "{error}"
    );
    assert_eq!(leftovers(&extensions), 0);
    assert_eq!(leftovers(&scratch), 0);
}

#[test]
fn a_missing_or_malformed_checksum_refuses_the_install() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    catppuccin_release_routes(&routes, &base);
    let dir = TempDir::new("nochecksum");
    let (installer, extensions, scratch) = installer(&dir);
    let release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();

    let mut without = release.clone();
    without.sha256_url = None;
    assert!(matches!(
        install(
            &registry,
            &installer,
            &scratch,
            &without,
            IfInstalled::Replace
        ),
        Err(InstallError::NoChecksum)
    ));

    for garbage in ["", "not a digest", "abc123", &"z".repeat(64)] {
        routes.bytes(
            "/files/Catppuccin.catppuccin-vsc-3.19.0.sha256",
            garbage.as_bytes().to_vec(),
        );
        let error = install(
            &registry,
            &installer,
            &scratch,
            &release,
            IfInstalled::Replace,
        )
        .unwrap_err();
        assert!(
            matches!(error, InstallError::BadChecksum(_)),
            "{garbage:?}: {error}"
        );
    }
    assert_eq!(leftovers(&extensions), 0);
}

#[test]
fn a_download_over_the_limit_is_stopped_and_removed() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    catppuccin_release_routes(&routes, &base);
    let registry = registry.with_limits(Limits {
        max_download_bytes: 1000,
        ..Limits::default()
    });
    let dir = TempDir::new("toolarge");
    let (installer, extensions, scratch) = installer(&dir);
    let release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();

    let error = install(
        &registry,
        &installer,
        &scratch,
        &release,
        IfInstalled::Replace,
    )
    .unwrap_err();
    assert!(
        matches!(
            error,
            InstallError::Registry(RegistryError::Http {
                error: HttpError::TooLarge { .. },
                ..
            })
        ),
        "{error}"
    );
    assert_eq!(leftovers(&extensions), 0);
    assert_eq!(leftovers(&scratch), 0);
}

#[test]
fn a_json_answer_over_the_limit_is_refused() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    let registry = registry.with_limits(Limits {
        max_json_bytes: 200,
        ..Limits::default()
    });
    versions_page(
        &routes,
        "ns",
        "ext",
        "linux-x64",
        0,
        1,
        vec![extension(
            &base,
            "ns",
            "ext",
            "1.0.0",
            "linux-x64",
            json!({"description": "x".repeat(500)}),
        )],
    );
    assert!(matches!(
        registry.release(&query("ns.ext")),
        Err(RegistryError::Http {
            error: HttpError::TooLarge { .. },
            ..
        })
    ));
}

#[test]
fn downloads_a_crash_left_behind_are_removed_but_recent_ones_are_not() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    catppuccin_release_routes(&routes, &base);
    let dir = TempDir::new("stale");
    let (installer, _extensions, scratch) = installer(&dir);
    std::fs::create_dir_all(&scratch).unwrap();
    let old = scratch.join("old.vsix.part");
    let recent = scratch.join("recent.vsix.part");
    let other = scratch.join("notes.txt");
    for file in [&old, &recent, &other] {
        std::fs::write(file, b"x").unwrap();
    }
    let two_days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(two_days_ago)
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(two_days_ago)
        .unwrap();

    let release = registry
        .release(&query("Catppuccin.catppuccin-vsc"))
        .unwrap();
    install(
        &registry,
        &installer,
        &scratch,
        &release,
        IfInstalled::Replace,
    )
    .unwrap();
    assert!(!old.exists(), "a day-old unfinished download is removed");
    assert!(recent.exists(), "a recent one may be another install's");
    assert!(other.exists(), "only .vsix.part files are touched");
}

#[test]
fn the_details_of_an_extension_and_its_readme_come_from_the_registry() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    routes.json(
        "/api/acme/pack",
        json!({
            "namespace": "acme", "name": "pack", "version": "2.1.0", "displayName": "Pack",
            "description": "A pack", "license": "MIT", "categories": ["Themes", "Formatters"],
            "tags": ["color-theme"], "homepage": "https://example.com", "repository": "https://github.com/acme/pack",
            "namespaceDisplayName": "Acme Inc", "timestamp": "2026-01-02T03:04:05Z",
            "downloadCount": 1234, "reviewCount": 7, "averageRating": 4.5, "verified": true,
            "engines": { "vscode": "^1.80.0" },
            "files": {
                "readme": format!("{base}/files/README.md"),
                "changelog": format!("{base}/files/CHANGELOG.md"),
                "icon": "http://10.0.0.1/icon.png",
            },
            "dependencies": [{ "namespace": "acme", "extension": "base" }],
        }),
    );
    routes.bytes(
        "/files/README.md",
        "# Pack\nHello \u{e9}".as_bytes().to_vec(),
    );
    let details: ExtensionDetails = registry
        .details(&ExtensionRef::parse("acme.pack").unwrap())
        .unwrap();
    assert_eq!(details.display_name.as_deref(), Some("Pack"));
    assert_eq!(details.categories, ["Themes", "Formatters"]);
    assert_eq!(details.publisher.as_deref(), Some("Acme Inc"));
    assert_eq!((details.download_count, details.review_count), (1234, 7));
    assert_eq!(details.engine.as_deref(), Some("^1.80.0"));
    assert_eq!(details.dependencies, ["acme.base"]);
    assert!(
        details.icon_url.is_none(),
        "a link that fails the checks is left out"
    );
    let readme = registry
        .text(details.readme_url.as_deref().unwrap(), 1024)
        .unwrap();
    assert_eq!(readme, "# Pack\nHello \u{e9}");
    // Too long is an error, like any download.
    assert!(registry
        .text(details.readme_url.as_deref().unwrap(), 4)
        .is_err());
    // A registry that answers about another extension is not believed.
    routes.json(
        "/api/acme/other",
        json!({ "namespace": "evil", "name": "other", "version": "1" }),
    );
    assert!(registry
        .details(&ExtensionRef::parse("acme.other").unwrap())
        .is_err());
}

#[test]
fn only_addresses_on_the_registrys_own_host_are_its_own() {
    let routes = Routes::default();
    let (registry, base) = registry(&routes);
    assert!(registry.is_own_url(&format!("{base}/files/icon.png")));
    assert!(registry.is_own_url(&format!("{base}/a?x=1#frag")));
    assert!(!registry.is_own_url("http://evil.test/icon.png"));
    assert!(!registry.is_own_url(&format!(
        "http://user@{}/icon.png",
        base.trim_start_matches("http://")
    )));
    assert!(!registry.is_own_url("not a url"));
    assert!(!registry.is_own_url(&format!("{base}.evil.test/icon.png")));
}
