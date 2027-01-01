//! Against the real open-vsx.org. Needs the network and `curl`:
//! `cargo test -p native-osscode-registry --test live -- --ignored`.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

use native_osscode_manifest::ProductVersion;
use native_osscode_registry::{
    install, ExtensionRef, HttpError, HttpGet, OpenVsx, Platform, ReleaseQuery, SearchQuery,
    DEFAULT_ENDPOINT,
};
use native_osscode_vsix::{IfInstalled, Installer};

/// `curl`, restricted to https (also across redirects), at most 5 of them.
struct Curl;

impl HttpGet for Curl {
    fn get(&self, url: &str, max_bytes: u64, sink: &mut dyn Write) -> Result<(), HttpError> {
        let mut child = Command::new("curl")
            .args([
                "-sS",
                "--fail",
                "-L",
                "--max-redirs",
                "5",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "120",
                url,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(HttpError::Io)?;
        let mut stdout = child.stdout.take().unwrap();
        let mut buffer = [0u8; 65536];
        let mut total = 0u64;
        loop {
            let count = stdout.read(&mut buffer).map_err(HttpError::Io)?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > max_bytes {
                child.kill().ok();
                return Err(HttpError::TooLarge { limit: max_bytes });
            }
            sink.write_all(&buffer[..count]).map_err(HttpError::Io)?;
        }
        let status = child.wait().map_err(HttpError::Io)?;
        match status.code() {
            Some(0) => Ok(()),
            Some(22) => Err(HttpError::Status(404)),
            other => Err(HttpError::Other(format!("curl exited with {other:?}"))),
        }
    }
}

fn open_vsx() -> OpenVsx {
    OpenVsx::new(DEFAULT_ENDPOINT, Arc::new(Curl)).unwrap()
}

#[test]
#[ignore = "needs the network"]
fn search_finds_catppuccin() {
    let page = open_vsx().search(&SearchQuery::new("catppuccin")).unwrap();
    assert!(page.total > 5, "{} hits", page.total);
    assert!(page
        .results
        .iter()
        .any(|hit| hit.extension.key() == "catppuccin.catppuccin-vsc"));
}

#[test]
#[ignore = "needs the network"]
fn a_platform_specific_extension_gets_its_own_build() {
    let mut query = ReleaseQuery::latest(ExtensionRef::parse("rust-lang.rust-analyzer").unwrap());
    query.platform = Platform::new("linux-x64").unwrap();
    // rust-analyzer publishes pre-releases daily and no stable version in
    // the recent past: without opting in, nothing is installable.
    eprintln!(
        "without pre-releases: {:?}",
        open_vsx()
            .release(&query)
            .map(|r| (r.version, r.target_platform))
    );
    query.allow_pre_release = true;
    let release = open_vsx().release(&query).unwrap();
    assert_eq!(release.target_platform, "linux-x64");
    assert!(
        release.download_url.contains("linux-x64"),
        "{}",
        release.download_url
    );
    assert!(release.sha256_url.is_some());
}

#[test]
#[ignore = "needs the network"]
fn catppuccin_is_downloaded_verified_and_installed() {
    let registry = open_vsx();
    let mut query = ReleaseQuery::latest(ExtensionRef::parse("Catppuccin.catppuccin-vsc").unwrap());
    query.product = ProductVersion::parse("1.140.0");
    let release = registry.release(&query).unwrap();

    let dir = std::env::temp_dir().join(format!("registry-live-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let installer = Installer::new(dir.join("extensions"));
    let installed = install(
        &registry,
        &installer,
        &dir.join("downloads"),
        &release,
        IfInstalled::Replace,
    )
    .unwrap();
    eprintln!(
        "installed {} {} ({} bytes' sha256 {})",
        release.extension,
        release.version,
        installed.extension.location.display(),
        installed.sha256
    );
    assert_eq!(installed.sha256.len(), 64);
    assert!(installed.signature_checked);
    assert!(installed.extension.location.join("package.json").is_file());
    assert_eq!(std::fs::read_dir(dir.join("downloads")).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).ok();
}
