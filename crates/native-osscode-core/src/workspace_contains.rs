//! `workspaceContains:<pattern>` activation events: whether a workspace
//! folder holds a file the pattern names. As VS Code does: a plain path
//! (no glob character) is looked up in the folder itself, a glob is searched
//! for in the tree, `node_modules` and `.git` left out. Bounded, so that a
//! huge folder is a late answer and never a stuck editor.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use native_osscode_languages::glob::Glob;

/// Entries looked at per folder, and the time spent on a pattern.
const MAX_VISITED: usize = 50_000;
pub(crate) const MAX_TIME: Duration = Duration::from_secs(2);

/// Directories the search does not enter.
const SKIPPED: &[&str] = &["node_modules", ".git"];

fn is_plain(pattern: &str) -> bool {
    !pattern.contains(['*', '?', '[', ']', '{', '}'])
}

/// Whether one of `folders` contains a file matching `pattern`.
#[cfg(test)]
pub(crate) fn folders_contain(folders: &[PathBuf], pattern: &str) -> bool {
    folders_contain_before(folders, pattern, Instant::now() + MAX_TIME)
}

/// The same, giving up (false) when `deadline` passes: a caller with several
/// patterns to try shares one deadline among them.
pub(crate) fn folders_contain_before(
    folders: &[PathBuf],
    pattern: &str,
    deadline: Instant,
) -> bool {
    if is_plain(pattern) {
        let relative = pattern.trim_start_matches("./");
        // Only a path inside the folder: not an absolute one, not one that climbs out.
        let inside = std::path::Path::new(relative)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        return !relative.is_empty()
            && inside
            && folders.iter().any(|folder| folder.join(relative).exists());
    }
    let Some(glob) = Glob::new(pattern.trim_start_matches("./")) else {
        return false;
    };
    folders.iter().any(|folder| search(folder, &glob, deadline))
}

fn search(root: &Path, glob: &Glob, deadline: Instant) -> bool {
    let mut visited = 0;
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_VISITED || Instant::now() > deadline {
                return false;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let skipped = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| SKIPPED.contains(&name));
                if !skipped {
                    pending.push(path);
                }
            } else if let Ok(relative) = path.strip_prefix(root) {
                if let Some(relative) = relative.to_str() {
                    if glob.matches(relative) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_path_cannot_leave_the_folder() {
        let folder = scratch("escape");
        assert!(folders_contain(
            std::slice::from_ref(&folder),
            "package.json"
        ));
        assert!(!folders_contain(
            std::slice::from_ref(&folder),
            "/etc/passwd"
        ));
        assert!(!folders_contain(
            std::slice::from_ref(&folder),
            "../Cargo.toml"
        ));
        assert!(!folders_contain(
            std::slice::from_ref(&folder),
            "src/../../x"
        ));
        std::fs::remove_dir_all(folder).ok();
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "native-osscode-workspace-contains-{name}-{}",
            std::process::id()
        ));
        std::fs::remove_dir_all(&directory).ok();
        std::fs::create_dir_all(directory.join("src/deep")).unwrap();
        std::fs::create_dir_all(directory.join("node_modules/dep")).unwrap();
        std::fs::write(directory.join("package.json"), "{}").unwrap();
        std::fs::write(directory.join("src/deep/lib.rs"), "").unwrap();
        std::fs::write(directory.join("node_modules/dep/hidden.vue"), "").unwrap();
        directory
    }

    #[test]
    fn a_plain_path_is_looked_up_in_the_folder_itself() {
        let folder = scratch("plain");
        let folders = [folder.clone()];
        assert!(folders_contain(&folders, "package.json"));
        assert!(folders_contain(&folders, "./package.json"));
        assert!(folders_contain(&folders, "src/deep/lib.rs"));
        assert!(!folders_contain(&folders, "lib.rs"), "not searched for");
        assert!(!folders_contain(&folders, "Cargo.toml"));
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn a_glob_is_searched_for_in_the_tree_without_node_modules() {
        let folder = scratch("glob");
        let folders = [folder.clone()];
        assert!(folders_contain(&folders, "**/*.rs"));
        assert!(folders_contain(&folders, "**/lib.{rs,go}"));
        assert!(
            !folders_contain(&folders, "**/*.vue"),
            "node_modules is skipped"
        );
        assert!(!folders_contain(&folders, "**/*.py"));
        assert!(!folders_contain(&[], "**/*.rs"));
        std::fs::remove_dir_all(folder).ok();
    }
}
