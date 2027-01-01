//! Deno alternative runtime (docs/PLAN.md §6, M3): runs `runtimes/deno/host.js`,
//! the same Hello World scenario as [`crate::NodeRuntime`] but under Deno.

use crate::{
    permissions::Grants, ExtensionRuntime, LaunchError, Permissions, PlatformSupport,
    RuntimeCapabilities, RuntimeKind, RuntimeSession, Storage, Support,
};
use native_osscode_platform::{Os, Platform, ProcessSpec};
use native_osscode_protocol::JsonLinesTransport;
use std::io::BufReader;
use std::path::{Path, PathBuf};

const CAPABILITIES: RuntimeCapabilities = RuntimeCapabilities {
    // Verified against `runtimes/deno/host.js`: the extension is loaded as
    // CommonJS through `node:module`'s `createRequire`, with `Module._load`
    // patched exactly like the Node host.
    commonjs: Support::Supported,
    // ES module entry points (`.mjs`, or `.js` in a "type": "module"
    // package) are loaded via dynamic `import()`, same as Node; see
    // fixtures/esm-hello-world and fixtures/esm-type-module.
    // Unlike Node, an ESM extension cannot get the `vscode` shim through a
    // patched resolver (Deno's `node:module` `register()` loader hooks do
    // not synthesize a virtual module the way Node's do — verified, not
    // assumed); it must reach it itself via `createRequire`. See
    // fixtures/esm-hello-world/extension.mjs.
    esm: Support::Supported,
    // `node_modules` resolution through `createRequire` works for a real
    // dependency; see fixtures/npm-dependency.
    npm: Support::Supported,
    // Loads a compiled N-API addon through Deno's FFI-backed Node compat
    // layer with `--allow-ffi` (see `launch` below); verified against
    // fixtures/native-addon. Contrary to this crate's earlier, unverified
    // assumption, Deno does support this.
    node_api: Support::Supported,
    // Requires `--allow-run` + `--allow-env` (see `launch` below); verified
    // against fixtures/child-process.
    child_process: Support::Supported,
    // Requires `--allow-env`; verified against fixtures/worker-threads.
    worker_threads: Support::Supported,
    // `require.extensions` works the same as in Node; verified against
    // fixtures/module-hooks.
    module_hooks: Support::Supported,
    // `import ... from 'vscode'` in an ES module: Deno's `node:module`
    // loader hooks cannot provide it (see `esm` above). Verified: fails with
    // "Import \"vscode\" not a dependency".
    vscode_esm_import: Support::Unsupported,
    // Deno denies filesystem/network/env/process/FFI access by default and
    // grants it back per flag (docs/PLAN.md §25), but today's host is launched
    // with unscoped `--allow-read --allow-write --allow-run --allow-env
    // --allow-ffi --allow-sys` (see `launch` below). `--allow-write` and
    // `--allow-sys` are needed by the shared environment API (storage
    // directories, `machineId` from the hostname); Deno 2.9 refuses them
    // otherwise. Only the network stays denied (this machine apart, for an
    // extension that declares a debugger), and any subprocess
    // (`--allow-run`) or native code (`--allow-ffi`) escapes even that:
    // permissions are partial and there
    // is no sandbox. Per-extension permission scoping is M21; upgrade these
    // only once the flags granted are the ones enforced.
    permissions: Support::Partial,
    sandbox: Support::Unsupported,
    vscode_apis: crate::SHIM_APIS,
    // docs/PLAN.md §7: a platform is only declared Tested once automated tests
    // cover it. Linux is verified locally; Windows and macOS are not yet
    // covered by any CI run of this runtime — upgrade once CI is green
    // there (the workflow now installs Deno on all three).
    platforms: &[
        (Os::Linux, PlatformSupport::Tested),
        (Os::Windows, PlatformSupport::Untested),
        (Os::MacOs, PlatformSupport::Untested),
    ],
};

/// Whether the extension declares a debugger.
fn has_debugger(extension_dir: &Path) -> bool {
    std::fs::read(extension_dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .is_some_and(|manifest| {
            manifest["contributes"]["debuggers"]
                .as_array()
                .is_some_and(|debuggers| !debuggers.is_empty())
        })
}

#[derive(Debug, Clone)]
pub struct DenoRuntime {
    host_script: PathBuf,
    /// Explicit `deno` binary; looked up on `PATH` when `None`.
    executable: Option<PathBuf>,
    storage: Storage,
    permissions: Option<Permissions>,
}

impl DenoRuntime {
    /// `host_script` is the path to `runtimes/deno/host.js`.
    pub fn new(host_script: impl Into<PathBuf>) -> Self {
        Self {
            host_script: host_script.into(),
            executable: None,
            storage: Storage::default(),
            permissions: None,
        }
    }

    /// Uses a specific `deno` binary instead of the one on `PATH` (e.g. a
    /// runtime bundled with the application, docs/PLAN.md §30).
    pub fn with_executable(mut self, executable: impl Into<PathBuf>) -> Self {
        self.executable = Some(executable.into());
        self
    }

    /// Where extensions keep their state and files; the person's data
    /// directory by default.
    pub fn with_storage(mut self, storage: Storage) -> Self {
        self.storage = storage;
        self
    }

    /// What the extension may do; anything when this is not called. A limit
    /// the runtime cannot enforce is an error of [`ExtensionRuntime::launch`].
    pub fn with_permissions(mut self, permissions: Permissions) -> Self {
        self.permissions = Some(permissions);
        self
    }

    fn resolve_executable(&self, platform: &dyn Platform) -> Result<PathBuf, LaunchError> {
        match &self.executable {
            Some(path) => Ok(path.clone()),
            None => platform
                .find_executable("deno")
                .ok_or_else(|| LaunchError::RuntimeNotFound {
                    kind: RuntimeKind::Deno,
                    executable: "deno".to_string(),
                }),
        }
    }
}

impl ExtensionRuntime for DenoRuntime {
    fn kind(&self) -> RuntimeKind {
        RuntimeKind::Deno
    }

    fn capabilities(&self) -> &RuntimeCapabilities {
        &CAPABILITIES
    }

    fn launch(
        &self,
        platform: &dyn Platform,
        extension_dir: &Path,
    ) -> Result<RuntimeSession, LaunchError> {
        let os = platform.os();
        if CAPABILITIES.platform_support(os) == PlatformSupport::Unsupported {
            return Err(LaunchError::UnsupportedPlatform {
                kind: RuntimeKind::Deno,
                os,
            });
        }

        let executable = self.resolve_executable(platform)?;
        let mut spec = ProcessSpec::new(executable).arg("run");
        let mut script = self.host_script.clone();
        // Absolute: what loads the extension takes a relative path for a module.
        let mut extension = std::path::absolute(extension_dir)?;
        let storage = match &self.permissions {
            None => {
                spec = spec
                    .arg("--allow-read")
                    .arg("--allow-run")
                    .arg("--allow-env")
                    .arg("--allow-ffi")
                    .arg("--allow-sys")
                    .arg("--allow-write");
                // A debug session is an address of this machine.
                if has_debugger(extension_dir) {
                    spec = spec.arg("--allow-net=127.0.0.1");
                }
                self.storage.directory(platform)
            }
            Some(permissions) => {
                let grants = Grants::new(
                    permissions,
                    RuntimeKind::Deno,
                    platform,
                    &self.host_script,
                    extension_dir,
                    &self.storage,
                )?;
                spec = limited(spec, permissions, &grants);
                script = grants.host_script;
                extension = grants.extension_dir;
                grants.storage
            }
        };
        spec = spec.arg(script).arg(extension);
        if let Some(directory) = storage {
            spec = spec.arg(directory);
        }
        let mut child = platform.spawn(&spec)?;

        let stdin = child.stdin.take().expect("ProcessSpec pipes stdin");
        let stdout = child.stdout.take().expect("ProcessSpec pipes stdout");
        let transport = JsonLinesTransport::new(BufReader::new(stdout), stdin);

        Ok(RuntimeSession::new(
            RuntimeKind::Deno,
            Box::new(transport),
            child,
        ))
    }
}

/// Starts Deno with these permissions only. The environment and what
/// describes the system (its name, its memory) stay readable: the `vscode`
/// API gives some of it.
fn limited(mut spec: ProcessSpec, permissions: &Permissions, grants: &Grants) -> ProcessSpec {
    spec = spec
        .arg("--no-prompt")
        .arg("--allow-env")
        .arg("--allow-sys");
    for (flag, paths) in [
        ("--allow-read", &grants.read),
        ("--allow-write", &grants.write),
    ] {
        let mut argument = std::ffi::OsString::from(flag);
        for (index, path) in paths.iter().flatten().enumerate() {
            argument.push(if index == 0 { "=" } else { "," });
            argument.push(path);
        }
        // No path at all: without the flag, nothing is allowed.
        if paths.as_ref().is_none_or(|paths| !paths.is_empty()) {
            spec = spec.arg(argument);
        }
    }
    if permissions.network {
        spec = spec.arg("--allow-net");
    } else {
        // Modules are imported from some sites without `--allow-net`.
        spec = spec.arg("--no-remote").arg("--no-npm");
    }
    if permissions.run {
        spec = spec.arg("--allow-run").arg("--allow-ffi");
    }
    spec
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_osscode_platform::NativePlatform;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Child;

    /// Platform where no executable can be found.
    struct EmptyPathPlatform;

    impl Platform for EmptyPathPlatform {
        fn os(&self) -> Os {
            Os::current()
        }
        fn find_executable(&self, _name: &str) -> Option<PathBuf> {
            None
        }
        fn spawn(&self, spec: &ProcessSpec) -> io::Result<Child> {
            NativePlatform.spawn(spec)
        }
        fn user_data_dir(&self, _app: &str) -> Option<PathBuf> {
            None
        }
        fn user_cache_dir(&self, _app: &str) -> Option<PathBuf> {
            None
        }
        fn temp_dir(&self) -> PathBuf {
            NativePlatform.temp_dir()
        }
    }

    #[test]
    fn missing_deno_is_reported_as_runtime_not_found() {
        let runtime = DenoRuntime::new("host.js");
        let error = runtime
            .launch(&EmptyPathPlatform, Path::new("ext"))
            .unwrap_err();
        assert!(
            matches!(
                error,
                LaunchError::RuntimeNotFound {
                    kind: RuntimeKind::Deno,
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn declares_platform_support_backed_by_ci_only() {
        let runtime = DenoRuntime::new("host.js");
        let capabilities = runtime.capabilities();
        // Only Linux has actually run this runtime's tests so far; Windows
        // and macOS get Deno in CI (ci.yml) but no run has confirmed it yet.
        assert_eq!(
            capabilities.platform_support(Os::Linux),
            PlatformSupport::Tested
        );
        assert_eq!(
            capabilities.platform_support(Os::Windows),
            PlatformSupport::Untested
        );
        assert_eq!(
            capabilities.platform_support(Os::MacOs),
            PlatformSupport::Untested
        );
        assert!(capabilities.supports_api("commands.registerCommand"));
        assert!(!capabilities.supports_api("notebooks.createNotebookController"));
    }

    #[test]
    fn declares_only_the_isolation_actually_enforced() {
        // Launched with unscoped read/run/env/FFI access until M21: that is
        // neither fine-grained permissions nor a sandbox.
        let capabilities = DenoRuntime::new("host.js").capabilities().clone();
        assert_eq!(capabilities.permissions, Support::Partial);
        assert_eq!(capabilities.sandbox, Support::Unsupported);
    }

    #[test]
    fn kind_is_deno() {
        let runtime = DenoRuntime::new("host.js");
        assert_eq!(runtime.kind(), RuntimeKind::Deno);
    }
}
