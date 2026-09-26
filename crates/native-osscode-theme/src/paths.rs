//! Paths from theme files, which are untrusted input: resolved like VS
//! Code's `joinPath` (a leading `/` stays inside; `\` is also taken as a
//! separator, which VS Code only does on Windows), and refused if they leave
//! the extension folder, symbolic links included.
//!
//! The symbolic link check runs before the file is read, so a folder that
//! changes in between is not covered: the extension folder is expected to be
//! one this host installed and nothing else writes to.

use crate::{ThemeError, MAX_THEME_FILE};
use std::path::{Component, Path, PathBuf};

/// Whether `segment` names one entry of a folder on every OS: not a drive
/// (`C:`), a Windows stream (`a:b`) or a prefix.
fn is_plain_name(segment: &str) -> bool {
    !segment.contains(':')
        && matches!(
            Path::new(segment)
                .components()
                .collect::<Vec<_>>()
                .as_slice(),
            [Component::Normal(_)]
        )
}

/// `path` relative to `from` (a folder inside `root`, itself relative).
pub(crate) fn resolve(root: &Path, from: &Path, path: &str) -> Result<PathBuf, ThemeError> {
    let outside = || ThemeError::OutsideExtension(path.to_string());
    let mut parts: Vec<String> = from
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    for segment in path.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or_else(outside)?;
            }
            name if is_plain_name(name) => parts.push(name.to_string()),
            _ => return Err(outside()),
        }
    }
    let relative: PathBuf = parts.iter().collect();
    let root = root.canonicalize().map_err(|source| ThemeError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    // A missing file is reported when it is read.
    if let Ok(file) = root.join(&relative).canonicalize() {
        if !file.starts_with(&root) {
            return Err(outside());
        }
    }
    Ok(relative)
}

/// A file of the extension, at most [`MAX_THEME_FILE`] bytes.
pub(crate) fn read(root: &Path, relative: &Path) -> Result<Vec<u8>, ThemeError> {
    use std::io::Read;
    let path = root.join(relative);
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(MAX_THEME_FILE + 1).read_to_end(&mut bytes))
        .map_err(|source| ThemeError::Io {
            path: path.clone(),
            source,
        })?;
    if bytes.len() as u64 > MAX_THEME_FILE {
        return Err(ThemeError::Invalid {
            path: relative.to_path_buf(),
            message: format!("larger than {MAX_THEME_FILE} bytes"),
        });
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "native-osscode-theme-paths-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ext/themes")).unwrap();
        dir
    }

    fn resolved(root: &Path, path: &str) -> Result<String, ThemeError> {
        resolve(root, Path::new("themes"), path).map(|p| p.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn stays_inside_like_join_path() {
        let dir = folder("inside");
        let root = dir.join("ext");
        assert_eq!(resolved(&root, "./a.json").unwrap(), "themes/a.json");
        assert_eq!(resolved(&root, "../a.json").unwrap(), "a.json");
        assert_eq!(resolved(&root, "/a.json").unwrap(), "themes/a.json");
        assert_eq!(resolved(&root, "sub\\a.json").unwrap(), "themes/sub/a.json");
        assert_eq!(
            resolved(&root, "\\\\server\\share\\a").unwrap(),
            "themes/server/share/a"
        );
        assert!(matches!(
            resolved(&root, "../../a.json"),
            Err(ThemeError::OutsideExtension(_))
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn drive_letters_and_streams_are_refused() {
        let dir = folder("drives");
        let root = dir.join("ext");
        for path in [
            "C:/x.json",
            "C:\\x.json",
            "c:x.json",
            "a/C:/x.json",
            "a.json:stream",
        ] {
            assert!(
                matches!(resolved(&root, path), Err(ThemeError::OutsideExtension(_))),
                "{path}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_root_that_does_not_exist_is_an_error() {
        let dir = folder("no-root");
        assert!(matches!(
            resolved(&dir.join("gone"), "a.json"),
            Err(ThemeError::Io { .. })
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_out_of_the_extension_are_refused() {
        use std::os::unix::fs::symlink;
        let dir = folder("links");
        let root = dir.join("ext");
        std::fs::write(dir.join("secret.json"), "{}").unwrap();
        std::fs::create_dir(dir.join("elsewhere")).unwrap();
        std::fs::write(dir.join("elsewhere/a.json"), "{}").unwrap();
        std::fs::write(root.join("themes/real.json"), "{}").unwrap();
        symlink(dir.join("secret.json"), root.join("themes/file.json")).unwrap();
        symlink(dir.join("elsewhere"), root.join("themes/folder")).unwrap();
        symlink(
            root.join("themes/real.json"),
            root.join("themes/inner.json"),
        )
        .unwrap();

        for path in ["file.json", "folder/a.json"] {
            assert!(
                matches!(resolved(&root, path), Err(ThemeError::OutsideExtension(_))),
                "{path}"
            );
        }
        // A link that stays inside is fine.
        assert_eq!(resolved(&root, "inner.json").unwrap(), "themes/inner.json");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
