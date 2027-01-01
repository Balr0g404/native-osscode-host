//! What an extension may reach (docs/PLAN.md M21), as the JS runtime it runs
//! in enforces it: Node's permission model, Deno's permissions.
//!
//! An extension that may run programs is not limited at all: what it starts
//! has the rights of the person. And these are the runtimes' own checks, in
//! the process of the extension, not a sandbox of the system.

use std::io;
use std::path::{Component, Path, PathBuf};

use native_osscode_platform::Platform;

use crate::{LaunchError, RuntimeKind, Storage};

/// Files an extension may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    All,
    /// These files and folders, with what they contain. A symbolic link in
    /// them is followed wherever it leads.
    Paths(Vec<PathBuf>),
}

impl Default for Access {
    fn default() -> Self {
        Access::Paths(Vec::new())
    }
}

/// What an extension may do. The default is next to nothing: reading its own
/// folder, and keeping its state in a folder of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    pub read: Access,
    /// What can be written can be read too.
    pub write: Access,
    pub network: bool,
    /// Starting programs and loading native code (and, in Node, worker
    /// threads). Nothing else is limited in fact when this is allowed.
    pub run: bool,
}

impl Permissions {
    /// Whether the extension may change `path`, for the edits it asks the
    /// editor to make: those do not go through its runtime.
    pub fn may_write(&self, path: &Path) -> bool {
        let folders = match &self.write {
            Access::All => return true,
            Access::Paths(folders) => folders,
        };
        let Some(path) = real_path(path) else {
            return false;
        };
        folders
            .iter()
            .filter_map(|folder| real_path(folder))
            .any(|folder| path.starts_with(folder))
    }
}

/// `path` without links nor `..`, whether or not its last parts exist.
fn real_path(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    let mut missing = Vec::new();
    let mut existing = path.as_path();
    loop {
        match existing.canonicalize() {
            Ok(mut real) => {
                real.extend(missing.iter().rev());
                return Some(real);
            }
            // A link to nowhere exists: what it would create is elsewhere.
            Err(_) if existing.symlink_metadata().is_ok() => return None,
            Err(_) => {}
        }
        match existing.components().next_back()? {
            Component::Normal(name) => missing.push(name.to_os_string()),
            _ => return None,
        }
        existing = existing.parent()?;
    }
}

/// What tells the name and version of the system: extensions read it to
/// choose what to download, or to report it, and fail without.
const SYSTEM_FILES: [&str; 2] = ["/etc/os-release", "/usr/lib/os-release"];

/// The paths to hand to a runtime; `None` for all of them.
pub(crate) struct Grants {
    pub read: Option<Vec<PathBuf>>,
    pub write: Option<Vec<PathBuf>>,
    /// Where this extension keeps its state.
    pub storage: Option<PathBuf>,
    /// The script and the extension, where they really are: to load a file
    /// Node reads the links on its way, which are not in what is given.
    pub host_script: PathBuf,
    pub extension_dir: PathBuf,
}

impl Grants {
    /// Adds what an extension cannot do without to what it is allowed: its
    /// folder and the host's scripts to read, a folder of its own to write.
    /// That folder is not the one of an extension without limits, next to
    /// which others keep programs they run.
    pub(crate) fn new(
        permissions: &Permissions,
        kind: RuntimeKind,
        platform: &dyn Platform,
        host_script: &Path,
        extension_dir: &Path,
        storage: &Storage,
    ) -> Result<Self, LaunchError> {
        let host_script = plain(host_script.canonicalize()?);
        let extension_dir = plain(extension_dir.canonicalize()?);
        let storage = match storage.directory(platform) {
            Some(root) => {
                let directory = root.join("limited").join(identifier(&extension_dir, kind)?);
                create_private(&directory)?;
                Some(std::path::absolute(directory)?)
            }
            None => None,
        };
        let write = match &permissions.write {
            Access::All => None,
            Access::Paths(paths) => Some(spellings(paths.iter().chain(&storage), kind)?),
        };
        let read = match (&permissions.read, &write) {
            (Access::All, _) | (_, None) => None,
            (Access::Paths(paths), Some(write)) => {
                let scripts = host_script.parent().unwrap_or(Path::new("."));
                let own = [
                    extension_dir.clone(),
                    scripts.to_path_buf(),
                    scripts.join("../shared"),
                ];
                let system: Vec<PathBuf> = SYSTEM_FILES
                    .iter()
                    .map(PathBuf::from)
                    .filter(|file| file.exists())
                    .collect();
                let mut read = spellings(paths.iter().chain(&own).chain(&system), kind)?;
                read.extend(write.iter().cloned());
                Some(read)
            }
        };
        Ok(Self {
            read,
            write,
            storage,
            host_script,
            extension_dir,
        })
    }
}

/// Each path as it is given and as the system resolves it: an extension
/// uses one, the runtime loads its modules by the other. And on Windows with
/// `c:` as well as `C:`: `Uri.fsPath` writes it so, and Node tells them apart.
fn spellings<'a>(
    paths: impl Iterator<Item = &'a PathBuf>,
    kind: RuntimeKind,
) -> Result<Vec<PathBuf>, LaunchError> {
    let mut all: Vec<PathBuf> = Vec::new();
    for path in paths {
        let given = std::path::absolute(path)?;
        let real = given.canonicalize().map(plain);
        let both = [Some(given), real.ok()].into_iter().flatten();
        for path in both
            .flat_map(|path| [small_drive(&path), Some(path)])
            .flatten()
        {
            // Node takes `*` for anything, Deno `,` for the next path.
            let special = match kind {
                RuntimeKind::Deno => ',',
                _ => '*',
            };
            if path.to_string_lossy().contains(special) {
                return Err(LaunchError::CannotEnforce {
                    kind,
                    what: format!("{} has a {special:?} in its name", path.display()),
                });
            }
            // As text: to Rust, `c:` and `C:` are the same path.
            if !all
                .iter()
                .any(|known| known.as_os_str() == path.as_os_str())
            {
                all.push(path);
            }
        }
    }
    Ok(all)
}

/// `C:\folder` for the `\\?\C:\folder` Windows resolves it to.
fn plain(path: PathBuf) -> PathBuf {
    match path
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
    {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// `c:\folder` for `C:\folder`.
fn small_drive(path: &Path) -> Option<PathBuf> {
    let text = path.to_str()?;
    let drive = text.get(..2).filter(|drive| drive.ends_with(':'))?;
    Some(PathBuf::from(drive.to_ascii_lowercase() + &text[2..]))
}

/// `publisher.name`, which names a folder: the manifest is not trusted.
fn identifier(extension_dir: &Path, kind: RuntimeKind) -> Result<String, LaunchError> {
    let manifest: serde_json::Value = std::fs::read(extension_dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default();
    let part = |key: &str| {
        manifest[key]
            .as_str()
            .filter(|text| {
                (1..=100).contains(&text.len())
                    && text
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
            })
            .map(str::to_ascii_lowercase)
    };
    match (part("publisher"), part("name")) {
        (Some(publisher), Some(name)) => Ok(format!("{publisher}.{name}")),
        _ => Err(LaunchError::CannotEnforce {
            kind,
            what: "the extension has no usable publisher and name".to_string(),
        }),
    }
}

fn create_private(directory: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_drive_is_given_in_both_cases() {
        let paths = [PathBuf::from(r"C:\nowhere\at all")];
        assert_eq!(
            spellings(paths.iter(), RuntimeKind::Node)
                .unwrap()
                .iter()
                .map(|path| path.to_str().unwrap())
                .collect::<Vec<_>>(),
            [r"c:\nowhere\at all", r"C:\nowhere\at all"]
        );
    }

    #[test]
    fn edits_are_held_to_the_folders_that_can_be_written() {
        let root = std::env::temp_dir().join(format!("osscode-may-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for folder in ["work", "work-elsewhere"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let permissions = Permissions {
            write: Access::Paths(vec![root.join("work")]),
            ..Permissions::default()
        };
        assert!(permissions.may_write(&root.join("work/new/file")));
        assert!(!permissions.may_write(&root.join("work-elsewhere/file")));
        assert!(!permissions.may_write(&root.join("work/../work-elsewhere/file")));
        assert!(!permissions.may_write(&root.join("work/new/../../work-elsewhere/file")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("work-elsewhere"), root.join("work/link"))
                .unwrap();
            std::os::unix::fs::symlink(root.join("nowhere"), root.join("work/dangling")).unwrap();
            assert!(!permissions.may_write(&root.join("work/link/file")));
            assert!(!permissions.may_write(&root.join("work/dangling")));
        }
        assert!(!Permissions::default().may_write(&root.join("work/file")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
