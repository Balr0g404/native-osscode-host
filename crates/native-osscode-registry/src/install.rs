use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use native_osscode_vsix::{IfInstalled, InstalledExtension, Installer, Vsix, VsixError};
use sha2::{Digest, Sha256};

use crate::model::Release;
use crate::openvsx::{OpenVsx, RegistryError};
use crate::signature::{self, SignatureError, Verifier};

#[derive(Debug)]
pub enum InstallError {
    Registry(RegistryError),
    /// The release publishes no checksum, so the download could not be
    /// verified.
    NoChecksum,
    /// The checksum file is not a SHA-256 digest.
    BadChecksum(String),
    ChecksumMismatch {
        expected: String,
        actual: String,
    },
    /// The signature the registry publishes is not that of the download, or
    /// cannot be read.
    Signature(SignatureError),
    /// Only signed releases are wanted, and this one is not.
    NotSigned,
    /// The package is not the extension and version that was asked for.
    WrongPackage {
        asked: String,
        found: String,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Vsix(VsixError),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::Registry(error) => error.fmt(f),
            InstallError::NoChecksum => {
                f.write_str("the registry publishes no checksum for this release")
            }
            InstallError::BadChecksum(what) => write!(f, "not a SHA-256 checksum: {what}"),
            InstallError::ChecksumMismatch { expected, actual } => write!(
                f,
                "the download does not match its checksum (expected {expected}, got {actual})"
            ),
            InstallError::Signature(error) => error.fmt(f),
            InstallError::NotSigned => {
                f.write_str("the registry publishes no signature for this release")
            }
            InstallError::WrongPackage { asked, found } => {
                write!(f, "asked for {asked}, but the package is {found}")
            }
            InstallError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            InstallError::Vsix(error) => write!(f, "{error:?}"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<RegistryError> for InstallError {
    fn from(error: RegistryError) -> Self {
        InstallError::Registry(error)
    }
}

/// What was installed, and how far it was verified.
#[derive(Debug)]
pub struct Installed {
    pub extension: InstalledExtension,
    pub release: Release,
    /// The SHA-256 of the VSIX, lower-case hex: the one the registry
    /// published, and the one of the file that was installed.
    pub sha256: String,
    /// Whether the file has the signature the registry published. `false`:
    /// it published none.
    pub signature_checked: bool,
    /// The Ed25519 key of that signature, lower-case hex: an editor can keep
    /// it, and compare it with that of the next version.
    pub signing_key: Option<String>,
}

/// What to do with a release the registry publishes no signature for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Unsigned {
    /// Install it: [`Installed::signature_checked`] says so.
    #[default]
    Accept,
    /// Refuse it ([`InstallError::NotSigned`]).
    Refuse,
}

/// Deletes the downloaded file whatever happens next.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_file(&self.0).ok();
    }
}

/// Hashes what goes through it, and reads its signature.
struct Hashing<W> {
    inner: W,
    hasher: Sha256,
    verifier: Option<Verifier>,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(buffer)?;
        self.hasher.update(&buffer[..count]);
        if let Some(verifier) = &mut self.verifier {
            verifier.update(&buffer[..count]);
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

static DOWNLOADS: AtomicU64 = AtomicU64::new(0);

/// Downloads `release` into `scratch_dir`, checks it, and installs it with
/// `installer`.
///
/// Nothing is installed unless the VSIX matches the checksum the registry
/// publishes, has the signature it publishes (one that publishes none is
/// installed: see [`install_signed`]), and is the extension and version of
/// `release`. The download
/// never survives this call. Dependencies are not installed: see
/// `release.dependencies`.
pub fn install(
    registry: &OpenVsx,
    installer: &Installer,
    scratch_dir: &Path,
    release: &Release,
    if_installed: IfInstalled,
) -> Result<Installed, InstallError> {
    install_signed(
        registry,
        installer,
        scratch_dir,
        release,
        if_installed,
        Unsigned::Accept,
    )
}

/// [`install`], with what to do with a release that has no signature.
pub fn install_signed(
    registry: &OpenVsx,
    installer: &Installer,
    scratch_dir: &Path,
    release: &Release,
    if_installed: IfInstalled,
    unsigned: Unsigned,
) -> Result<Installed, InstallError> {
    let expected = expected_checksum(registry, release)?;
    let verifier = signature::published(registry, release)?;
    if verifier.is_none() && unsigned == Unsigned::Refuse {
        return Err(InstallError::NotSigned);
    }
    let signing_key = verifier.as_ref().map(|verifier| hex(verifier.key()));

    create_private_dir(scratch_dir).map_err(|source| InstallError::Io {
        path: scratch_dir.to_path_buf(),
        source,
    })?;
    remove_stale_downloads(scratch_dir);
    let path = scratch_dir.join(format!(
        "{}-{}-{}-{}.vsix.part",
        release.extension.key(),
        release.version,
        std::process::id(),
        DOWNLOADS.fetch_add(1, Ordering::Relaxed)
    ));
    let file = create_private(&path).map_err(|source| InstallError::Io {
        path: path.clone(),
        source,
    })?;
    let _cleanup = Scratch(path.clone());

    let hashing = Hashing {
        inner: file,
        hasher: Sha256::new(),
        verifier,
    };
    let hashing = registry.fetch_checked(
        &release.download_url,
        registry.limits().max_download_bytes,
        hashing,
    )?;
    let mut file = hashing.inner;
    file.flush().map_err(|source| InstallError::Io {
        path: path.clone(),
        source,
    })?;
    drop(file);
    let actual = hex(&hashing.hasher.finalize());
    if actual != expected {
        return Err(InstallError::ChecksumMismatch { expected, actual });
    }
    if let Some(verifier) = hashing.verifier {
        verifier.finish().map_err(InstallError::Signature)?;
    }

    let vsix = Vsix::open(&path).map_err(InstallError::Vsix)?;
    let found = vsix.manifest();
    let found_key = found.id().key();
    if found_key != release.extension.key() || found.version != release.version {
        return Err(InstallError::WrongPackage {
            asked: format!("{} {}", release.extension, release.version),
            found: format!("{} {}", found.id(), found.version),
        });
    }
    let extension = installer
        .install(&vsix, if_installed)
        .map_err(InstallError::Vsix)?;
    Ok(Installed {
        extension,
        release: release.clone(),
        sha256: actual,
        signature_checked: signing_key.is_some(),
        signing_key,
    })
}

/// The digest the registry publishes for the release.
fn expected_checksum(registry: &OpenVsx, release: &Release) -> Result<String, InstallError> {
    let url = release
        .sha256_url
        .as_deref()
        .ok_or(InstallError::NoChecksum)?;
    let body = registry.fetch_checked(url, 1024, Vec::new())?;
    let text = String::from_utf8_lossy(&body);
    // `<digest>` or `<digest>  <file name>`.
    let digest = text.split_whitespace().next().unwrap_or("");
    if digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(digest.to_ascii_lowercase())
    } else {
        // Not echoed: the text comes from wherever the URL led.
        Err(InstallError::BadChecksum(format!(
            "{} characters, not 64 hexadecimal digits",
            digest.chars().count()
        )))
    }
}

/// How old an unfinished download must be to be taken for the leftover of a
/// crash.
const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Removes `*.vsix.part` files a crashed process left behind. Best effort.
fn remove_stale_downloads(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let stale = name.to_string_lossy().ends_with(".vsix.part")
            && entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > STALE_AFTER);
        if stale {
            fs::remove_file(entry.path()).ok();
        }
    }
}

/// The directory (and missing parents), readable by its owner only when it is
/// created here: a download must not be replaceable by another user between
/// the checksum and the install.
fn create_private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
    }
}

/// A new file only the owner can read, that is never an existing one.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
