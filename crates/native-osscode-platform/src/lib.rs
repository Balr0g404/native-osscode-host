//! Platform abstraction (docs/PLAN.md §2, §19, §35): everything the rest of
//! native-osscode-host needs from the operating system — executable
//! discovery, process spawning and termination, and per-user directories —
//! behind one [`Platform`] trait, so that no other crate has to assume Bash,
//! `/tmp`, `/home/...`, `/` as separator, or a particular CPU architecture.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Operating system family. Only the three target platforms are modelled
/// (docs/PLAN.md §2); anything else Unix-like is treated as Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Os {
    Linux,
    Windows,
    MacOs,
}

impl Os {
    pub const ALL: [Os; 3] = [Os::Linux, Os::Windows, Os::MacOs];

    pub fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }
}

/// How a child process's stdio stream is wired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdioMode {
    /// Piped to the parent (used for the protocol streams).
    Piped,
    /// Shared with the parent (used for runtime logs on stderr).
    Inherit,
    Null,
}

impl StdioMode {
    fn to_stdio(self) -> Stdio {
        match self {
            StdioMode::Piped => Stdio::piped(),
            StdioMode::Inherit => Stdio::inherit(),
            StdioMode::Null => Stdio::null(),
        }
    }
}

/// Description of a process to spawn. Arguments are passed as an argv
/// vector, never through a shell, so no quoting rules apply (docs/PLAN.md §35–36).
#[derive(Debug, Clone)]
pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    /// Variables set on top of the inherited environment (or on top of an
    /// empty one when `inherit_env` is false).
    pub env: Vec<(OsString, OsString)>,
    pub inherit_env: bool,
    pub stdin: StdioMode,
    pub stdout: StdioMode,
    pub stderr: StdioMode,
}

impl ProcessSpec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            inherit_env: true,
            stdin: StdioMode::Piped,
            stdout: StdioMode::Piped,
            stderr: StdioMode::Inherit,
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_os_string(), value.as_ref().to_os_string()));
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    fn to_command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .stdin(self.stdin.to_stdio())
            .stdout(self.stdout.to_stdio())
            .stderr(self.stderr.to_stdio());
        if !self.inherit_env {
            command.env_clear();
        }
        command.envs(self.env.iter().map(|(key, value)| (key, value)));
        if let Some(cwd) = &self.cwd {
            command.current_dir(cwd);
        }
        command
    }
}

/// Operating-system services used by the host. [`NativePlatform`] is the
/// real implementation; tests can substitute their own.
pub trait Platform: Send + Sync {
    fn os(&self) -> Os;

    /// Looks `name` up on `PATH` (honouring `PATHEXT` on Windows). A `name`
    /// containing a path separator is checked as-is instead.
    fn find_executable(&self, name: &str) -> Option<PathBuf>;

    fn spawn(&self, spec: &ProcessSpec) -> io::Result<Child>;

    /// Per-user directory for persistent application data (installed
    /// extensions, compatibility database, ...).
    fn user_data_dir(&self, app: &str) -> Option<PathBuf>;

    /// Per-user directory for disposable caches.
    fn user_cache_dir(&self, app: &str) -> Option<PathBuf>;

    fn temp_dir(&self) -> PathBuf;
}

/// The platform this binary was compiled for, backed by the real process
/// environment.
#[derive(Debug, Default, Clone, Copy)]
pub struct NativePlatform;

impl Platform for NativePlatform {
    fn os(&self) -> Os {
        Os::current()
    }

    fn find_executable(&self, name: &str) -> Option<PathBuf> {
        find_executable_in(
            self.os(),
            name,
            std::env::var_os("PATH").as_deref(),
            std::env::var_os("PATHEXT").as_deref(),
        )
    }

    fn spawn(&self, spec: &ProcessSpec) -> io::Result<Child> {
        spec.to_command().spawn()
    }

    fn user_data_dir(&self, app: &str) -> Option<PathBuf> {
        user_data_dir_for(self.os(), app, &|key| std::env::var_os(key))
    }

    fn user_cache_dir(&self, app: &str) -> Option<PathBuf> {
        user_cache_dir_for(self.os(), app, &|key| std::env::var_os(key))
    }

    fn temp_dir(&self) -> PathBuf {
        std::env::temp_dir()
    }
}

/// Environment lookup used by the directory helpers, so they can be tested
/// for every OS from any OS.
pub type EnvLookup<'a> = &'a dyn Fn(&str) -> Option<OsString>;

fn non_empty(value: Option<OsString>) -> Option<PathBuf> {
    value.filter(|value| !value.is_empty()).map(PathBuf::from)
}

/// Linux: `$XDG_DATA_HOME` or `~/.local/share`; macOS:
/// `~/Library/Application Support`; Windows: `%APPDATA%`.
pub fn user_data_dir_for(os: Os, app: &str, env: EnvLookup) -> Option<PathBuf> {
    let base = match os {
        Os::Linux => non_empty(env("XDG_DATA_HOME"))
            .or_else(|| non_empty(env("HOME")).map(|home| home.join(".local").join("share"))),
        Os::MacOs => {
            non_empty(env("HOME")).map(|home| home.join("Library").join("Application Support"))
        }
        Os::Windows => non_empty(env("APPDATA")),
    }?;
    Some(base.join(app))
}

/// Linux: `$XDG_CACHE_HOME` or `~/.cache`; macOS: `~/Library/Caches`;
/// Windows: `%LOCALAPPDATA%`.
pub fn user_cache_dir_for(os: Os, app: &str, env: EnvLookup) -> Option<PathBuf> {
    let base = match os {
        Os::Linux => non_empty(env("XDG_CACHE_HOME"))
            .or_else(|| non_empty(env("HOME")).map(|home| home.join(".cache"))),
        Os::MacOs => non_empty(env("HOME")).map(|home| home.join("Library").join("Caches")),
        Os::Windows => non_empty(env("LOCALAPPDATA")),
    }?;
    Some(base.join(app))
}

/// Executable lookup with explicit inputs (see [`Platform::find_executable`]).
pub fn find_executable_in(
    os: Os,
    name: &str,
    path_var: Option<&OsStr>,
    pathext_var: Option<&OsStr>,
) -> Option<PathBuf> {
    let candidates = executable_candidates(os, name, pathext_var);

    let has_separator = name.contains('/') || (os == Os::Windows && name.contains('\\'));
    if has_separator {
        return candidates
            .iter()
            .map(PathBuf::from)
            .find(|candidate| is_executable(candidate));
    }

    let path_var = path_var?;
    std::env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| {
            candidates
                .iter()
                .map(move |candidate| dir.join(candidate))
                .collect::<Vec<_>>()
        })
        .find(|candidate| is_executable(candidate))
}

/// File names to try for `name`: on Windows, `name` plus each `PATHEXT`
/// extension unless `name` already has one of them.
fn executable_candidates(os: Os, name: &str, pathext_var: Option<&OsStr>) -> Vec<String> {
    if os != Os::Windows {
        return vec![name.to_string()];
    }
    let pathext = pathext_var
        .and_then(OsStr::to_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(".COM;.EXE;.BAT;.CMD");
    let extensions: Vec<&str> = pathext
        .split(';')
        .filter(|extension| !extension.is_empty())
        .collect();
    let lower = name.to_ascii_lowercase();
    if extensions
        .iter()
        .any(|extension| lower.ends_with(&extension.to_ascii_lowercase()))
    {
        return vec![name.to_string()];
    }
    extensions
        .iter()
        .map(|extension| format!("{name}{}", extension.to_ascii_lowercase()))
        .collect()
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Waits for `child` to exit for at most `timeout`. Returns `Ok(None)` if it
/// is still running afterwards.
pub fn wait_timeout(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Gives `child` up to `grace` to exit on its own, then kills it
/// (`SIGKILL` on Unix, `TerminateProcess` on Windows) and reaps it.
pub fn terminate(child: &mut Child, grace: Duration) -> io::Result<ExitStatus> {
    if let Some(status) = wait_timeout(child, grace)? {
        return Ok(status);
    }
    match child.kill() {
        Ok(()) => {}
        // Exited between the last poll and the kill.
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {}
        Err(error) => return Err(error),
    }
    child.wait()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), OsString::from(value)))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn linux_data_dir_prefers_xdg() {
        let env = env_from(&[("XDG_DATA_HOME", "/xdg/data"), ("HOME", "/home/u")]);
        assert_eq!(
            user_data_dir_for(Os::Linux, "app", &env),
            Some(PathBuf::from("/xdg/data").join("app"))
        );
    }

    #[test]
    fn linux_data_dir_falls_back_to_home() {
        let env = env_from(&[("XDG_DATA_HOME", ""), ("HOME", "/home/u")]);
        assert_eq!(
            user_data_dir_for(Os::Linux, "app", &env),
            Some(
                PathBuf::from("/home/u")
                    .join(".local")
                    .join("share")
                    .join("app")
            )
        );
    }

    #[test]
    fn macos_and_windows_dirs() {
        let env = env_from(&[
            ("HOME", "/Users/u"),
            ("APPDATA", r"C:\Users\U\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\U\AppData\Local"),
        ]);
        assert_eq!(
            user_data_dir_for(Os::MacOs, "app", &env),
            Some(
                PathBuf::from("/Users/u")
                    .join("Library")
                    .join("Application Support")
                    .join("app")
            )
        );
        assert_eq!(
            user_cache_dir_for(Os::Windows, "app", &env),
            Some(PathBuf::from(r"C:\Users\U\AppData\Local").join("app"))
        );
    }

    #[test]
    fn missing_env_yields_none() {
        let env = env_from(&[]);
        for os in Os::ALL {
            assert_eq!(user_data_dir_for(os, "app", &env), None);
            assert_eq!(user_cache_dir_for(os, "app", &env), None);
        }
    }

    #[test]
    fn windows_candidates_use_pathext() {
        assert_eq!(
            executable_candidates(Os::Windows, "node", Some(OsStr::new(".EXE;.CMD"))),
            vec!["node.exe".to_string(), "node.cmd".to_string()]
        );
        assert_eq!(
            executable_candidates(Os::Windows, "node.EXE", Some(OsStr::new(".EXE;.CMD"))),
            vec!["node.EXE".to_string()]
        );
        assert_eq!(
            executable_candidates(Os::Linux, "node", Some(OsStr::new(".EXE"))),
            vec!["node".to_string()]
        );
    }

    #[test]
    fn find_executable_without_path_is_none() {
        assert_eq!(
            find_executable_in(Os::current(), "definitely-not-a-binary", None, None),
            None
        );
    }

    #[test]
    fn finds_an_executable_in_a_temp_path_dir() {
        let dir = std::env::temp_dir().join(format!(
            "native-osscode-platform-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file_name = if cfg!(windows) {
            "fake-tool.exe"
        } else {
            "fake-tool"
        };
        let tool = dir.join(file_name);
        std::fs::write(&tool, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let path_var = std::env::join_paths([dir.clone()]).unwrap();
        let found = find_executable_in(
            Os::current(),
            "fake-tool",
            Some(&path_var),
            Some(OsStr::new(".EXE")),
        );
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(found, Some(tool));
    }
}
