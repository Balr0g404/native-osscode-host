//! VSIX packages (docs/PLAN.md §29 M7): read, validate, safely extract and
//! install a VS Code extension package, then classify it (docs/PLAN.md §5).
//!
//! A VSIX is a zip archive whose `extension/` folder is the extension.
//! Installation follows VS Code's `install(vsix)`: the manifest is read
//! from `extension/package.json`, the extension is extracted into a hidden
//! temporary folder next to its destination and renamed to
//! `<publisher.name>-<version>` (lower-cased id).
//!
//! A VSIX is untrusted input, and this crate is stricter than VS Code where
//! VS Code would let a crafted package reach outside its folder:
//! - `publisher` and `name` must be identifiers (VS Code joins them into a
//!   path unchecked);
//! - entry names are refused if they could escape (as VS Code's zip library
//!   does), if two land on the same file (case-insensitively), or if
//!   Windows could not hold them — on every OS, so a package installs the
//!   same everywhere;
//! - symbolic links are never created, permissions go through the umask,
//!   sizes are bounded by what is actually written;
//! - the file stays open from validation to extraction, and the extracted
//!   manifest must be the validated one.

pub use native_osscode_manifest::{
    EngineMismatch, ExtensionType, Manifest, ManifestError, ProductVersion, MAX_MANIFEST_BYTES,
};

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Age after which a leftover temporary folder is assumed abandoned.
const STALE_TEMP_AGE: Duration = Duration::from_secs(24 * 3600);

const TEMP_PREFIX: &str = ".installing-";

/// An install being replaced, moved aside until its successor is in place.
/// Never swept: one left behind (a crash between the two renames) is the
/// only copy of that install.
const BACKUP_PREFIX: &str = ".replacing-";

/// Whether `installed` is the extension and version `packaged` describes.
fn is_same_extension(installed: &Manifest, packaged: &Manifest) -> bool {
    installed.id() == packaged.id() && installed.version == packaged.version
}

/// `fs::rename` for the rename that puts a new install in place, which
/// tests can make fail.
fn rename_into_place(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if tests::FAIL_RENAME_INTO_PLACE.with(std::cell::Cell::get) {
        return Err(io::Error::other("simulated rename failure"));
    }
    fs::rename(from, to)
}

/// Bounds on what a VSIX may contain, against zip bombs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    /// Checked against the bytes actually written, not the sizes the
    /// archive declares.
    pub max_uncompressed_bytes: u64,
}

impl Default for Limits {
    /// Generous enough for extensions that bundle `node_modules` or
    /// language servers.
    fn default() -> Self {
        Self {
            max_entries: 100_000,
            max_uncompressed_bytes: 1 << 30,
        }
    }
}

#[derive(Debug)]
pub enum VsixError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// Not a readable zip archive.
    Corrupt(String),
    /// An entry that could write outside the extension folder, overwrite
    /// another entry, or not be created on every OS.
    UnsafeEntry {
        name: String,
        reason: &'static str,
    },
    /// `publisher`/`name` unusable as an install folder name.
    InvalidIdentifier {
        publisher: Option<String>,
        name: String,
    },
    TooManyEntries {
        count: usize,
        limit: usize,
    },
    TooLarge {
        limit: u64,
    },
    /// No `extension/package.json`.
    MissingManifest,
    Manifest(ManifestError),
    /// What got extracted is not the extension that was validated (the
    /// file changed in between).
    Changed,
    /// `engines.vscode` rules out the product it is installed for.
    Incompatible {
        id: String,
        mismatch: EngineMismatch,
    },
}

impl fmt::Display for VsixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VsixError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            VsixError::Corrupt(reason) => write!(f, "corrupt VSIX: {reason}"),
            VsixError::UnsafeEntry { name, reason } => {
                write!(f, "unsafe VSIX entry {name:?}: {reason}")
            }
            VsixError::InvalidIdentifier { publisher, name } => write!(
                f,
                "{:?}.{name:?} is not a valid extension identifier",
                publisher.as_deref().unwrap_or_default()
            ),
            VsixError::TooManyEntries { count, limit } => {
                write!(f, "VSIX has {count} entries, more than the {limit} allowed")
            }
            VsixError::TooLarge { limit } => {
                write!(f, "VSIX expands to more than {limit} bytes")
            }
            VsixError::MissingManifest => f.write_str("VSIX has no extension/package.json"),
            VsixError::Manifest(error) => write!(f, "invalid extension manifest: {error}"),
            VsixError::Changed => f.write_str("the VSIX changed while it was being installed"),
            VsixError::Incompatible { id, mismatch } => {
                write!(f, "cannot install {id}: {mismatch}")
            }
        }
    }
}

impl std::error::Error for VsixError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            VsixError::Io { source, .. } => Some(source),
            VsixError::Manifest(error) => Some(error),
            VsixError::Incompatible { mismatch, .. } => Some(mismatch),
            _ => None,
        }
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> VsixError + '_ {
    move |source| VsixError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn corrupt(error: zip::result::ZipError) -> VsixError {
    VsixError::Corrupt(error.to_string())
}

/// Names Windows reserves for devices, with or without an extension.
fn is_reserved_on_windows(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Why an entry name must be refused: first the checks of VS Code's zip
/// library (yauzl's `validateFileName`), then what Windows cannot hold.
fn unsafe_name(name: &str) -> Option<&'static str> {
    let bytes = name.as_bytes();
    if name.contains('\\') {
        return Some("contains a backslash");
    }
    if name.starts_with('/')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return Some("is an absolute path");
    }
    if name.chars().any(char::is_control) {
        return Some("contains a control character");
    }
    if name.contains(':') {
        return Some("contains `:`");
    }
    for segment in name.split('/').filter(|segment| !segment.is_empty()) {
        if segment == ".." {
            return Some("goes up a directory with `..`");
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Some("has a segment ending in `.` or a space");
        }
        if is_reserved_on_windows(segment) {
            return Some("uses a name Windows reserves for devices");
        }
    }
    None
}

/// Where VS Code extracts entry `name`, relative to the extension folder:
/// it strips the regex `^extension` (no slash — so `extension.vsixmanifest`
/// becomes `.vsixmanifest`) and joins the rest. `None`: not extracted.
fn extracted_path(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("extension")?.trim_start_matches('/');
    (!rest.is_empty()).then_some(rest)
}

/// Checks every entry name of `archive` and that no two extracted entries
/// land on the same file, case-insensitively (`extensionpackage.json` and
/// `extension//package.json` both land on `package.json`).
fn check_names<R: Read + io::Seek>(archive: &zip::ZipArchive<R>) -> Result<(), VsixError> {
    let mut destinations = HashSet::new();
    for index in 0..archive.len() {
        let name = archive
            .name_for_index(index)
            .ok_or_else(|| VsixError::Corrupt(format!("entry {index} has no name")))?
            .map_err(corrupt)?;
        let name: &str = &name;
        let refuse = |reason| VsixError::UnsafeEntry {
            name: name.to_string(),
            reason,
        };
        if let Some(reason) = unsafe_name(name) {
            return Err(refuse(reason));
        }
        let Some(relative) = extracted_path(name) else {
            continue;
        };
        if let Some(reason) = unsafe_name(relative) {
            return Err(refuse(reason));
        }
        let destination = relative
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>()
            .join("/")
            .to_lowercase();
        if !destinations.insert(destination) {
            return Err(refuse("lands on the same file as another entry"));
        }
    }
    Ok(())
}

fn check_entry_count(count: usize, limits: &Limits) -> Result<(), VsixError> {
    if count > limits.max_entries {
        return Err(VsixError::TooManyEntries {
            count,
            limit: limits.max_entries,
        });
    }
    Ok(())
}

/// VS Code's identifier pattern for one part of `publisher.name`: a letter
/// or digit, then letters, digits or `-` — never a path.
fn is_identifier_part(part: &str) -> bool {
    let mut chars = part.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A validated VSIX file: safe entry names, within limits, with a valid
/// manifest and a usable identifier. The file stays open, so replacing it
/// on disk afterwards does not change what gets installed.
#[derive(Debug)]
pub struct Vsix {
    path: PathBuf,
    file: Mutex<fs::File>,
    manifest: Manifest,
}

impl Vsix {
    pub fn open(path: &Path) -> Result<Self, VsixError> {
        Self::open_with_limits(path, Limits::default())
    }

    pub fn open_with_limits(path: &Path, limits: Limits) -> Result<Self, VsixError> {
        let file = fs::File::open(path).map_err(io_error(path))?;
        let mut archive = zip::ZipArchive::new(BufReader::new(&file)).map_err(corrupt)?;
        check_entry_count(archive.len(), &limits)?;
        check_names(&archive)?;
        let mut entry = match archive.by_name("extension/package.json") {
            Ok(entry) => entry,
            Err(zip::result::ZipError::FileNotFound) => return Err(VsixError::MissingManifest),
            Err(error) => return Err(corrupt(error)),
        };
        let limit = MAX_MANIFEST_BYTES.min(limits.max_uncompressed_bytes);
        let mut bytes = Vec::new();
        (&mut entry)
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error(path))?;
        if bytes.len() as u64 > limit {
            return Err(VsixError::TooLarge { limit });
        }
        drop(entry);
        drop(archive);
        // Like VS Code's `Buffer.toString('utf8')`.
        let manifest =
            Manifest::from_json(&String::from_utf8_lossy(&bytes)).map_err(VsixError::Manifest)?;
        let usable = manifest.publisher.as_deref().is_none_or(is_identifier_part)
            && is_identifier_part(&manifest.name);
        if !usable {
            return Err(VsixError::InvalidIdentifier {
                publisher: manifest.publisher.clone(),
                name: manifest.name.clone(),
            });
        }
        Ok(Self {
            path: path.to_path_buf(),
            file: Mutex::new(file),
            manifest,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The manifest as packaged (not localized: the message bundles are
    /// only read once installed).
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// `<publisher.name>-<version>` with the id lower-cased: the folder VS
    /// Code installs a VSIX into (`ExtensionKey`, no target platform).
    pub fn folder_name(&self) -> String {
        format!("{}-{}", self.manifest.id().key(), self.manifest.version)
    }

    /// Extracts what VS Code extracts into `dest`, from the file opened by
    /// [`Vsix::open`]. Names are checked again (the file may have been
    /// rewritten in place); symbolic links become plain files holding their
    /// target, as in VS Code; Unix permission bits go through the umask.
    fn extract(&self, dest: &Path, limits: &Limits) -> Result<(), VsixError> {
        let file = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut archive = zip::ZipArchive::new(BufReader::new(&*file)).map_err(corrupt)?;
        check_entry_count(archive.len(), limits)?;
        check_names(&archive)?;
        let mut written = 0u64;
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).map_err(corrupt)?;
            let name = entry.name().map_err(corrupt)?.to_string();
            let Some(relative) = extracted_path(&name) else {
                continue;
            };
            let target = dest.join(relative);
            if relative.ends_with('/') {
                fs::create_dir_all(&target).map_err(io_error(&target))?;
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(io_error(parent))?;
            }
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                // VS Code: `externalFileAttributes >> 16 || 0o100644`,
                // passed to `createWriteStream`, hence to the umask.
                let mode = entry.unix_mode().filter(|mode| *mode != 0).unwrap_or(0o644) & 0o777;
                options.mode(mode);
            }
            let mut out = options.open(&target).map_err(io_error(&target))?;
            let remaining = limits.max_uncompressed_bytes - written;
            let copied =
                io::copy(&mut (&mut entry).take(remaining + 1), &mut out).map_err(|error| {
                    match error.kind() {
                        // The zip reader caught a lie: a size or checksum the
                        // data does not match.
                        io::ErrorKind::InvalidData => VsixError::Corrupt(error.to_string()),
                        _ => io_error(&target)(error),
                    }
                })?;
            if copied > remaining {
                return Err(VsixError::TooLarge {
                    limit: limits.max_uncompressed_bytes,
                });
            }
            written += copied;
        }
        Ok(())
    }
}

/// What to do when the extension's folder already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfInstalled {
    /// Use the existing install, unless its manifest no longer loads or is
    /// not this extension and version.
    Keep,
    /// Install again. The old folder is only removed once the new one is
    /// fully extracted, checked and in place (VS Code deletes it first).
    Replace,
}

/// An extension installed on disk.
#[derive(Debug, Clone)]
pub struct InstalledExtension {
    pub location: PathBuf,
    /// Read back from the installed folder, localized.
    pub manifest: Manifest,
}

impl InstalledExtension {
    /// docs/PLAN.md §5: declarative extensions need no JS runtime at all.
    pub fn extension_type(&self) -> ExtensionType {
        self.manifest.extension_type()
    }
}

/// Installs VSIX packages into one extensions folder.
#[derive(Debug, Clone)]
pub struct Installer {
    extensions_dir: PathBuf,
    product: Option<ProductVersion>,
    limits: Limits,
}

impl Installer {
    pub fn new(extensions_dir: impl Into<PathBuf>) -> Self {
        Self {
            extensions_dir: extensions_dir.into(),
            product: None,
            limits: Limits::default(),
        }
    }

    /// Refuse extensions whose `engines.vscode` rules out `product`, as VS
    /// Code does when installing. Without it, no engine check is made.
    pub fn with_product(mut self, product: ProductVersion) -> Self {
        self.product = Some(product);
        self
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    pub fn install(
        &self,
        vsix: &Vsix,
        if_installed: IfInstalled,
    ) -> Result<InstalledExtension, VsixError> {
        let manifest = vsix.manifest();
        if let Some(product) = &self.product {
            manifest
                .engine
                .check_install(product)
                .map_err(|mismatch| VsixError::Incompatible {
                    id: manifest.id().to_string(),
                    mismatch,
                })?;
        }
        let dir = &self.extensions_dir;
        let location = self.location(vsix)?;
        fs::create_dir_all(dir).map_err(io_error(dir))?;
        self.sweep_stale_temp_dirs();

        if if_installed == IfInstalled::Keep && location.exists() {
            // The folder name alone proves nothing: it may hold anything
            // (written by hand, or by another tool).
            if let Ok(installed) = Manifest::load(&location) {
                if is_same_extension(&installed, manifest) {
                    return Ok(InstalledExtension {
                        location,
                        manifest: installed,
                    });
                }
            }
        }

        let temp = self.create_temp_dir()?;
        let extracted = vsix
            .extract(&temp, &self.limits)
            .and_then(|()| Manifest::load(&temp).map_err(VsixError::Manifest))
            .and_then(|installed| {
                if is_same_extension(&installed, manifest) {
                    Ok(installed)
                } else {
                    Err(VsixError::Changed)
                }
            });
        let installed = match extracted {
            Ok(installed) => installed,
            Err(error) => {
                let _ = fs::remove_dir_all(&temp);
                return Err(error);
            }
        };
        // The old install is moved aside, not deleted, so that it can be
        // put back if the new one cannot be moved into place.
        let backup = if location.exists() {
            let backup = self.unused_path(BACKUP_PREFIX);
            if let Err(error) = fs::rename(&location, &backup) {
                let _ = fs::remove_dir_all(&temp);
                return Err(io_error(&location)(error));
            }
            Some(backup)
        } else {
            None
        };
        if let Err(error) = rename_into_place(&temp, &location) {
            let _ = fs::remove_dir_all(&temp);
            // Otherwise installed meanwhile by someone else (VS Code's
            // ENOTEMPTY case): theirs is kept.
            if !location.exists() {
                if let Some(backup) = backup {
                    if let Err(restore) = fs::rename(&backup, &location) {
                        // The old install survives there.
                        return Err(io_error(&backup)(restore));
                    }
                }
                return Err(io_error(&location)(error));
            }
        }
        if let Some(backup) = backup {
            let _ = fs::remove_dir_all(backup);
        }
        Ok(InstalledExtension {
            location,
            manifest: installed,
        })
    }

    /// The install folder, which must be a direct child of the extensions
    /// folder whatever the manifest says.
    fn location(&self, vsix: &Vsix) -> Result<PathBuf, VsixError> {
        let folder_name = vsix.folder_name();
        let mut components = Path::new(&folder_name).components();
        let single_normal =
            matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
        let location = self.extensions_dir.join(&folder_name);
        if !single_normal || location.parent() != Some(self.extensions_dir.as_path()) {
            return Err(VsixError::InvalidIdentifier {
                publisher: vsix.manifest.publisher.clone(),
                name: vsix.manifest.name.clone(),
            });
        }
        Ok(location)
    }

    /// Removes temporary folders left by installs that crashed long ago.
    /// Only real directories are removed (never through a symbolic link),
    /// and recent ones may belong to an install still running.
    fn sweep_stale_temp_dirs(&self) {
        let Ok(entries) = fs::read_dir(&self.extensions_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let is_temp = entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX);
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age > STALE_TEMP_AGE);
            if is_temp && is_dir && stale {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// A hidden path next to the final location, so that renames stay on
    /// one file system, unique to this process.
    fn hidden_path(&self, prefix: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        self.extensions_dir.join(format!(
            "{prefix}{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// A [`Installer::hidden_path`] where nothing exists (yet).
    fn unused_path(&self, prefix: &str) -> PathBuf {
        loop {
            let path = self.hidden_path(prefix);
            // Left over by a crashed process that had the same pid.
            if fs::symlink_metadata(&path).is_err() {
                return path;
            }
        }
    }

    /// A fresh hidden folder next to the final location.
    fn create_temp_dir(&self) -> Result<PathBuf, VsixError> {
        loop {
            let temp = self.hidden_path(TEMP_PREFIX);
            match fs::create_dir(&temp) {
                Ok(()) => return Ok(temp),
                // Left over by a crashed process that had the same pid.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_error(&temp)(error)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zip::write::SimpleFileOptions;

    thread_local! {
        /// Makes [`rename_into_place`] fail on this thread.
        pub(super) static FAIL_RENAME_INTO_PLACE: std::cell::Cell<bool> =
            const { std::cell::Cell::new(false) };
    }

    /// Temporary directory, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-vsix-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// Everything under the directory, as sorted relative paths.
        fn tree(&self) -> Vec<String> {
            fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
                for entry in std::fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    let relative = path.strip_prefix(root).unwrap();
                    out.push(relative.to_string_lossy().replace('\\', "/"));
                    if path.is_dir() && !path.is_symlink() {
                        walk(root, &path, out);
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.0, &self.0, &mut out);
            out.sort();
            out
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    enum Entry<'a> {
        File(&'a str, &'a [u8]),
        // Permission bits: only the Unix tests build these.
        #[cfg_attr(not(unix), allow(dead_code))]
        Executable(&'a str, &'a [u8]),
        #[cfg_attr(not(unix), allow(dead_code))]
        WithMode(&'a str, &'a [u8], u32),
        Deflated(&'a str, &'a [u8]),
        Symlink(&'a str, &'a str),
    }

    const MANIFEST: &str = r#"{
        "name": "hello", "publisher": "Acme", "version": "1.2.3",
        "engines": { "vscode": "^1.80.0" }, "main": "./out/extension.js"
    }"#;

    /// Writes a VSIX with `entries` into `dir` and returns its path.
    fn build(dir: &TempDir, entries: &[Entry]) -> PathBuf {
        let path = dir.0.join("test.vsix");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for entry in entries {
            match entry {
                Entry::File(name, content) => {
                    writer.start_file(*name, stored).unwrap();
                    writer.write_all(content).unwrap();
                }
                Entry::Executable(name, content) => {
                    writer
                        .start_file(*name, stored.unix_permissions(0o755))
                        .unwrap();
                    writer.write_all(content).unwrap();
                }
                Entry::WithMode(name, content, mode) => {
                    writer
                        .start_file(*name, stored.unix_permissions(*mode))
                        .unwrap();
                    writer.write_all(content).unwrap();
                }
                Entry::Deflated(name, content) => {
                    let deflated = SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated);
                    writer.start_file(*name, deflated).unwrap();
                    writer.write_all(content).unwrap();
                }
                Entry::Symlink(name, target) => {
                    writer.add_symlink(*name, *target, stored).unwrap();
                }
            }
        }
        writer.finish().unwrap();
        path
    }

    fn manifest(publisher: &str, name: &str, engine: &str) -> String {
        serde_json::json!({
            "name": name, "publisher": publisher, "version": "1.0.0",
            "engines": { "vscode": engine }, "main": "./x.js"
        })
        .to_string()
    }

    fn typical(dir: &TempDir) -> PathBuf {
        build(
            dir,
            &[
                Entry::File("extension.vsixmanifest", b"<PackageManifest/>"),
                Entry::File("[Content_Types].xml", b"<Types/>"),
                Entry::File("extension/package.json", MANIFEST.as_bytes()),
                Entry::File(
                    "extension/out/extension.js",
                    b"exports.activate = () => {};",
                ),
                Entry::File("extension/themes/dark/theme.json", b"{}"),
            ],
        )
    }

    fn open(path: &Path) -> Vsix {
        Vsix::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    #[test]
    fn opens_a_vsix_and_reads_its_manifest() {
        let dir = TempDir::new();
        let vsix = open(&typical(&dir));
        assert_eq!(vsix.manifest().name, "hello");
        assert_eq!(
            vsix.folder_name(),
            "acme.hello-1.2.3",
            "lower-cased id, like VS Code"
        );
    }

    #[test]
    fn a_vsix_needs_extension_package_json() {
        let dir = TempDir::new();
        let path = build(&dir, &[Entry::File("package.json", MANIFEST.as_bytes())]);
        assert!(matches!(Vsix::open(&path), Err(VsixError::MissingManifest)));
    }

    #[test]
    fn its_manifest_must_be_valid() {
        let dir = TempDir::new();
        let path = build(
            &dir,
            &[Entry::File("extension/package.json", br#"{ "name": "x" }"#)],
        );
        match Vsix::open(&path) {
            Err(VsixError::Manifest(ManifestError::Invalid {
                field: "version", ..
            })) => {}
            other => panic!("expected an invalid manifest, got {other:?}"),
        }
    }

    #[test]
    fn a_file_that_is_not_a_zip_is_corrupt() {
        let dir = TempDir::new();
        let path = dir.0.join("not.vsix");
        std::fs::write(&path, b"definitely not a zip").unwrap();
        assert!(matches!(Vsix::open(&path), Err(VsixError::Corrupt(_))));
    }

    #[test]
    fn unsafe_entry_names_reject_the_whole_package() {
        // The first four are what VS Code's zip library (yauzl) refuses;
        // the last only escapes once VS Code strips its `^extension` prefix.
        for name in [
            "extension/../../evil.js",
            "/etc/evil.js",
            "C:/evil.js",
            "extension\\evil.js",
            "extension../evil.js",
        ] {
            let dir = TempDir::new();
            let path = build(
                &dir,
                &[
                    Entry::File("extension/package.json", MANIFEST.as_bytes()),
                    Entry::File(name, b"evil"),
                ],
            );
            match Vsix::open(&path) {
                Err(VsixError::UnsafeEntry { name: rejected, .. }) => assert_eq!(rejected, name),
                other => panic!("{name:?}: expected an unsafe entry, got {other:?}"),
            }
        }
    }

    #[test]
    fn too_many_entries_are_refused() {
        let dir = TempDir::new();
        let path = typical(&dir);
        let limits = Limits {
            max_entries: 3,
            ..Limits::default()
        };
        assert!(matches!(
            Vsix::open_with_limits(&path, limits),
            Err(VsixError::TooManyEntries { count: 5, limit: 3 })
        ));
    }

    #[test]
    fn installs_the_extension_folder_like_vscode() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let installed = Installer::new(&extensions.0)
            .install(&open(&typical(&packages)), IfInstalled::Replace)
            .unwrap();
        assert_eq!(installed.location, extensions.0.join("acme.hello-1.2.3"));
        assert_eq!(installed.manifest.name, "hello");
        assert_eq!(installed.extension_type(), ExtensionType::Executable);
        // `extension.vsixmanifest` matches VS Code's `^extension` prefix too,
        // so it lands as `.vsixmanifest`; `[Content_Types].xml` does not.
        assert_eq!(
            extensions.tree(),
            vec![
                "acme.hello-1.2.3",
                "acme.hello-1.2.3/.vsixmanifest",
                "acme.hello-1.2.3/out",
                "acme.hello-1.2.3/out/extension.js",
                "acme.hello-1.2.3/package.json",
                "acme.hello-1.2.3/themes",
                "acme.hello-1.2.3/themes/dark",
                "acme.hello-1.2.3/themes/dark/theme.json",
            ]
        );
    }

    /// Rewrites the declared uncompressed size of `entry` (local header and
    /// central directory) to `size`.
    fn lie_about_size(path: &Path, entry: &str, size: u32) {
        let mut bytes = std::fs::read(path).unwrap();
        let name = entry.as_bytes();
        let mut patched = 0;
        for (signature, size_offset, name_offset) in
            [(&b"PK\x03\x04"[..], 22, 30), (&b"PK\x01\x02"[..], 24, 46)]
        {
            let mut i = 0;
            while let Some(found) = bytes[i..].windows(4).position(|w| w == signature) {
                let at = i + found;
                if bytes[at + name_offset..].starts_with(name) {
                    bytes[at + size_offset..at + size_offset + 4]
                        .copy_from_slice(&size.to_le_bytes());
                    patched += 1;
                }
                i = at + 4;
            }
        }
        assert_eq!(patched, 2, "local header and central directory");
        std::fs::write(path, bytes).unwrap();
    }

    /// Total size of the regular files under `dir`.
    fn bytes_under(dir: &Path) -> u64 {
        let mut total = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            total += if path.is_dir() {
                bytes_under(&path)
            } else {
                path.metadata().unwrap().len()
            };
        }
        total
    }

    #[test]
    fn declared_sizes_are_not_trusted() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let big = vec![0u8; 100_000];
        let path = build(
            &packages,
            &[
                Entry::File("extension/package.json", MANIFEST.as_bytes()),
                Entry::Deflated("extension/big.bin", &big),
            ],
        );
        lie_about_size(&path, "extension/big.bin", 10);
        let limits = Limits {
            max_uncompressed_bytes: 5_000,
            ..Limits::default()
        };
        let result = Vsix::open(&path).and_then(|vsix| {
            Installer::new(&extensions.0)
                .with_limits(limits)
                .install(&vsix, IfInstalled::Replace)
        });
        // Whatever the zip reader makes of the lie, no more than the limit
        // may ever reach the disk.
        match result {
            Err(VsixError::TooLarge { limit: 5_000 } | VsixError::Corrupt(_)) => {
                assert!(extensions.tree().is_empty(), "{:?}", extensions.tree())
            }
            Ok(installed) => assert!(bytes_under(&installed.location) <= 5_000),
            Err(other) => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_huge_manifest_is_refused_without_reading_it_all() {
        let packages = TempDir::new();
        let huge = vec![0xFFu8; 20 << 20];
        let path = build(
            &packages,
            &[Entry::Deflated("extension/package.json", &huge)],
        );
        assert!(matches!(
            Vsix::open(&path),
            Err(VsixError::TooLarge { limit }) if limit == MAX_MANIFEST_BYTES
        ));
    }

    #[test]
    fn publisher_and_name_cannot_escape_the_extensions_folder() {
        // Proven attacks: the folder name comes from the manifest.
        for (publisher, name) in [
            ("./../victim/important", "x"),
            (".", "/../../escaped"),
            ("/tmp/absolute", "x"),
            ("a\\..\\..", "x"),
            ("C:", "x"),
            ("p", "x/y"),
            ("p", ""),
        ] {
            let packages = TempDir::new();
            let manifest = manifest(publisher, name, "^1.0.0");
            let path = build(
                &packages,
                &[Entry::File("extension/package.json", manifest.as_bytes())],
            );
            match Vsix::open(&path) {
                Err(VsixError::InvalidIdentifier { .. }) => {}
                other => {
                    panic!("{publisher:?}.{name:?}: expected an invalid identifier, got {other:?}")
                }
            }
        }
    }

    #[test]
    fn a_victim_folder_is_never_touched() {
        let root = TempDir::new();
        let extensions = root.0.join("extensions");
        let victim = root.0.join("victim").join("important.x-1.0.0");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("data"), b"keep me").unwrap();
        let packages = TempDir::new();
        let manifest = manifest("./../victim/important", "x", "^1.0.0");
        let path = build(
            &packages,
            &[Entry::File("extension/package.json", manifest.as_bytes())],
        );
        let _ = Vsix::open(&path)
            .and_then(|vsix| Installer::new(&extensions).install(&vsix, IfInstalled::Replace));
        assert_eq!(std::fs::read(victim.join("data")).unwrap(), b"keep me");
    }

    #[test]
    fn entries_landing_on_the_same_file_are_refused() {
        // `extensionpackage.json` and `extension//package.json` also land on
        // `package.json` once VS Code's `^extension` is stripped: a second
        // manifest would replace the validated one (proven attack).
        let evil = manifest("ms-python", "other", "^99.0.0");
        for second in [
            "extensionpackage.json",
            "extension//package.json",
            "extension/./package.json",
            "extension/Package.json",
        ] {
            let packages = TempDir::new();
            let path = build(
                &packages,
                &[
                    Entry::File("extension/package.json", MANIFEST.as_bytes()),
                    Entry::File(second, evil.as_bytes()),
                ],
            );
            match Vsix::open(&path) {
                Err(VsixError::UnsafeEntry { name, .. }) => assert_eq!(name, second),
                other => panic!("{second:?}: expected an unsafe entry, got {other:?}"),
            }
        }
    }

    #[test]
    fn names_windows_cannot_hold_are_refused_everywhere() {
        for name in [
            "extension/aux.js",
            "extension/lib/CON",
            "extension/com1.txt",
            "extension/trailing./x.js",
            "extension/trailing ",
            "extension/file.js:stream",
            "extension/control\u{1}char",
            "extension/nul\u{0}byte",
        ] {
            let packages = TempDir::new();
            let path = build(
                &packages,
                &[
                    Entry::File("extension/package.json", MANIFEST.as_bytes()),
                    Entry::File(name, b"x"),
                ],
            );
            match Vsix::open(&path) {
                Err(VsixError::UnsafeEntry { .. }) => {}
                other => panic!("{name:?}: expected an unsafe entry, got {other:?}"),
            }
        }
    }

    fn evil_package(dir: &TempDir) -> PathBuf {
        let manifest = manifest("evil", "swap", "^1.0.0");
        build(
            dir,
            &[Entry::File("extension/package.json", manifest.as_bytes())],
        )
    }

    #[test]
    fn a_vsix_swapped_after_opening_installs_what_was_validated() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let path = typical(&packages);
        let vsix = open(&path);
        // Replace the file (a new inode) with a different extension.
        let other = TempDir::new();
        std::fs::rename(evil_package(&other), &path).unwrap();
        let installed = Installer::new(&extensions.0)
            .install(&vsix, IfInstalled::Replace)
            .unwrap();
        assert_eq!(installed.manifest.id().to_string(), "Acme.hello");
    }

    #[test]
    fn a_vsix_rewritten_in_place_after_opening_is_refused() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let path = typical(&packages);
        let vsix = open(&path);
        let other = TempDir::new();
        std::fs::write(&path, std::fs::read(evil_package(&other)).unwrap()).unwrap();
        assert!(Installer::new(&extensions.0)
            .install(&vsix, IfInstalled::Replace)
            .is_err());
        assert!(extensions.tree().is_empty(), "{:?}", extensions.tree());
    }

    #[test]
    fn symbolic_links_become_plain_files() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let path = build(
            &packages,
            &[
                Entry::File("extension/package.json", MANIFEST.as_bytes()),
                Entry::Symlink("extension/link", "/etc/passwd"),
            ],
        );
        let installed = Installer::new(&extensions.0)
            .install(&open(&path), IfInstalled::Replace)
            .unwrap();
        let link = installed.location.join("link");
        assert!(!link.is_symlink(), "a VSIX must never create a symlink");
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "/etc/passwd");
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = link.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode & umask(), 0, "mode {mode:o} ignores the umask");
        }
    }

    /// This process's umask, from /proc.
    #[cfg(target_os = "linux")]
    fn umask() -> u32 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status
            .lines()
            .find(|line| line.starts_with("Umask:"))
            .unwrap();
        u32::from_str_radix(line.trim_start_matches("Umask:").trim(), 8).unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_umask_applies_like_for_vscode() {
        use std::os::unix::fs::PermissionsExt;
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let path = build(
            &packages,
            &[
                Entry::File("extension/package.json", MANIFEST.as_bytes()),
                Entry::WithMode("extension/everyone.js", b"x", 0o777),
            ],
        );
        let installed = Installer::new(&extensions.0)
            .install(&open(&path), IfInstalled::Replace)
            .unwrap();
        let file = installed.location.join("everyone.js");
        let mode = file.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o777 & !umask());
    }

    /// Whether a file with mode 000 can still be read here (running as root).
    #[cfg(unix)]
    fn mode_000_is_readable(dir: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        let probe = dir.join("mode-000-probe");
        std::fs::write(&probe, b"x").unwrap();
        std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::File::open(&probe).is_ok();
        std::fs::remove_file(&probe).unwrap();
        readable
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_install_leaves_nothing_behind() {
        // An unreadable package.json once extracted: the manifest is checked
        // in the temporary folder, before the rename.
        let packages = TempDir::new();
        if mode_000_is_readable(&packages.0) {
            // Root reads anything, so there is no failure to provoke.
            eprintln!("skipped: running with permissions that ignore file modes");
            return;
        }
        let extensions = TempDir::new();
        let path = build(
            &packages,
            &[Entry::WithMode(
                "extension/package.json",
                MANIFEST.as_bytes(),
                0o000,
            )],
        );
        assert!(Installer::new(&extensions.0)
            .install(&open(&path), IfInstalled::Replace)
            .is_err());
        assert!(extensions.tree().is_empty(), "{:?}", extensions.tree());
    }

    #[test]
    fn replace_keeps_the_old_version_if_the_new_one_fails() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let installer = Installer::new(&extensions.0);
        let first = installer
            .install(&open(&typical(&packages)), IfInstalled::Replace)
            .unwrap();
        let limits = Limits {
            max_uncompressed_bytes: 10,
            ..Limits::default()
        };
        assert!(installer
            .clone()
            .with_limits(limits)
            .install(&open(&typical(&packages)), IfInstalled::Replace)
            .is_err());
        assert!(
            first.location.join("package.json").is_file(),
            "old install lost"
        );
    }

    #[test]
    fn replace_keeps_the_old_version_if_the_new_one_cannot_be_moved_into_place() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let vsix = open(&typical(&packages));
        let installer = Installer::new(&extensions.0);
        let first = installer.install(&vsix, IfInstalled::Replace).unwrap();
        let marker = first.location.join("marker");
        std::fs::write(&marker, b"from the first install").unwrap();
        let before = extensions.tree();

        FAIL_RENAME_INTO_PLACE.with(|fail| fail.set(true));
        let result = installer.install(&vsix, IfInstalled::Replace);
        FAIL_RENAME_INTO_PLACE.with(|fail| fail.set(false));

        match result {
            Err(VsixError::Io { path, .. }) => assert_eq!(path, first.location),
            other => panic!("expected an I/O error, got {other:?}"),
        }
        assert!(marker.exists(), "old install lost");
        assert_eq!(extensions.tree(), before, "nothing left behind");
    }

    #[test]
    fn a_successful_replace_leaves_no_backup_behind() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let vsix = open(&typical(&packages));
        let installer = Installer::new(&extensions.0);
        installer.install(&vsix, IfInstalled::Replace).unwrap();
        let before = extensions.tree();
        installer.install(&vsix, IfInstalled::Replace).unwrap();
        assert_eq!(extensions.tree(), before);
    }

    #[cfg(unix)]
    #[test]
    fn stale_temporary_folders_are_swept() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let stale = extensions.0.join(".installing-1-1");
        let fresh = extensions.0.join(".installing-2-2");
        std::fs::create_dir_all(stale.join("x")).unwrap();
        std::fs::create_dir_all(&fresh).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 3600);
        std::fs::File::open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        Installer::new(&extensions.0)
            .install(&open(&typical(&packages)), IfInstalled::Replace)
            .unwrap();
        assert!(!stale.exists(), "a day-old leftover is removed");
        assert!(
            fresh.exists(),
            "a recent one may belong to a running install"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let path = build(
            &packages,
            &[
                Entry::File("extension/package.json", MANIFEST.as_bytes()),
                Entry::Executable("extension/bin/tool", b"#!/bin/sh\n"),
            ],
        );
        let installed = Installer::new(&extensions.0)
            .install(&open(&path), IfInstalled::Replace)
            .unwrap();
        let mode = |name: &str| {
            std::fs::metadata(installed.location.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("bin/tool"), 0o755);
        assert_eq!(mode("package.json") & 0o111, 0, "not executable");
    }

    #[test]
    fn an_existing_install_is_kept_or_replaced() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let vsix = open(&typical(&packages));
        let installer = Installer::new(&extensions.0);
        let first = installer.install(&vsix, IfInstalled::Replace).unwrap();
        let marker = first.location.join("marker");
        std::fs::write(&marker, b"from the first install").unwrap();

        let kept = installer.install(&vsix, IfInstalled::Keep).unwrap();
        assert_eq!(kept.location, first.location);
        assert!(marker.exists(), "Keep must not re-extract");

        installer.install(&vsix, IfInstalled::Replace).unwrap();
        assert!(!marker.exists(), "Replace re-extracts from scratch");
    }

    #[test]
    fn a_broken_existing_install_is_reinstalled_even_when_kept() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let vsix = open(&typical(&packages));
        let broken = extensions.0.join("acme.hello-1.2.3");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("package.json"), b"not json").unwrap();
        let installed = Installer::new(&extensions.0)
            .install(&vsix, IfInstalled::Keep)
            .unwrap();
        assert_eq!(installed.manifest.name, "hello");
    }

    #[test]
    fn keep_does_not_trust_a_folder_holding_another_extension() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let vsix = open(&typical(&packages));
        // The right folder name, but another extension (then another
        // version of this one) inside.
        let folder = extensions.0.join(vsix.folder_name());
        std::fs::create_dir_all(&folder).unwrap();
        for impostor in [
            manifest("acme", "other", "^1.80.0"),
            MANIFEST.replace("1.2.3", "9.9.9"),
        ] {
            std::fs::write(folder.join("package.json"), impostor).unwrap();
            let installed = Installer::new(&extensions.0)
                .install(&vsix, IfInstalled::Keep)
                .unwrap();
            assert_eq!(installed.manifest.name, "hello");
            assert_eq!(installed.manifest.version, "1.2.3");
            assert!(
                installed.location.join("out/extension.js").is_file(),
                "reinstalled from the VSIX"
            );
        }
    }

    #[test]
    fn an_incompatible_engine_is_refused_before_anything_is_written() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let installer =
            Installer::new(&extensions.0).with_product(ProductVersion::parse("1.79.0").unwrap());
        match installer.install(&open(&typical(&packages)), IfInstalled::Replace) {
            Err(VsixError::Incompatible {
                mismatch: EngineMismatch::Incompatible,
                ..
            }) => {}
            other => panic!("expected incompatible, got {other:?}"),
        }
        assert!(extensions.tree().is_empty());

        // At install time VS Code checks declarative extensions too.
        let theme = TempDir::new();
        let path = build(
            &theme,
            &[Entry::File(
                "extension/package.json",
                br#"{ "name": "t", "publisher": "p", "version": "1.0.0",
                      "engines": { "vscode": "^1.95.0" } }"#,
            )],
        );
        assert!(matches!(
            installer.install(&open(&path), IfInstalled::Replace),
            Err(VsixError::Incompatible { .. })
        ));
    }

    #[test]
    fn the_installed_manifest_is_localized() {
        let packages = TempDir::new();
        let extensions = TempDir::new();
        let path = build(
            &packages,
            &[
                Entry::File(
                    "extension/package.json",
                    br#"{ "name": "hello", "publisher": "Acme", "version": "1.2.3",
                          "engines": { "vscode": "^1.80.0" }, "displayName": "%name%" }"#,
                ),
                Entry::File("extension/package.nls.json", br#"{ "name": "Hello" }"#),
            ],
        );
        let installed = Installer::new(&extensions.0)
            .install(&open(&path), IfInstalled::Replace)
            .unwrap();
        assert_eq!(installed.manifest.display_name.as_deref(), Some("Hello"));
    }

    fn catppuccin() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix")
    }

    #[test]
    fn installs_a_real_published_vsix() {
        let extensions = TempDir::new();
        let vsix = open(&catppuccin());
        assert_eq!(vsix.folder_name(), "catppuccin.catppuccin-vsc-3.19.0");
        let installed = Installer::new(&extensions.0)
            .with_product(ProductVersion::parse("1.101.0").unwrap())
            .install(&vsix, IfInstalled::Replace)
            .unwrap();
        assert_eq!(installed.extension_type(), ExtensionType::Hybrid);
        for file in [
            "package.json",
            "dist/main.cjs",
            "themes/mocha.json",
            ".vsixmanifest",
        ] {
            assert!(installed.location.join(file).is_file(), "{file}");
        }
        assert!(!installed.location.join("[Content_Types].xml").exists());
        assert_eq!(extensions.tree().len(), 15, "{:#?}", extensions.tree());
    }
}
