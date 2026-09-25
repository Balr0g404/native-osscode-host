//! Deno alternative runtime (PLAN.md §6, M3): runs `runtimes/deno/host.js`,
//! the same Hello World scenario as [`crate::NodeRuntime`] but under Deno.

use crate::{
    ExtensionRuntime, LaunchError, PlatformSupport, RuntimeCapabilities, RuntimeKind,
    RuntimeSession, Support,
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
    // Deno treats a plain `.js` file as ESM by default, unlike Node.
    esm: Support::Supported,
    // Deno resolves `npm:` specifiers and has a Node-compatible
    // `node_modules` mode, but that has not been exercised by any fixture
    // yet.
    npm: Support::Partial,
    // No native addon (`.node` file / N-API) loading without extra FFI
    // plumbing Deno does not provide out of the box.
    node_api: Support::Unsupported,
    child_process: Support::Supported,
    worker_threads: Support::Supported,
    // Deno denies filesystem/network/env/process/FFI access by default and
    // grants it back per flag (PLAN.md §25); today's host is launched with
    // an unscoped `--allow-read`; per-extension permission scoping is M21.
    permissions: Support::Supported,
    sandbox: Support::Supported,
    vscode_apis: &["commands.registerCommand", "window.showInformationMessage"],
    // All three run the Hello World end-to-end test in CI.
    platforms: &[
        (Os::Linux, PlatformSupport::Tested),
        (Os::Windows, PlatformSupport::Tested),
        (Os::MacOs, PlatformSupport::Tested),
    ],
};

#[derive(Debug, Clone)]
pub struct DenoRuntime {
    host_script: PathBuf,
    /// Explicit `deno` binary; looked up on `PATH` when `None`.
    executable: Option<PathBuf>,
}

impl DenoRuntime {
    /// `host_script` is the path to `runtimes/deno/host.js`.
    pub fn new(host_script: impl Into<PathBuf>) -> Self {
        Self {
            host_script: host_script.into(),
            executable: None,
        }
    }

    /// Uses a specific `deno` binary instead of the one on `PATH` (e.g. a
    /// runtime bundled with the application, PLAN.md §30).
    pub fn with_executable(mut self, executable: impl Into<PathBuf>) -> Self {
        self.executable = Some(executable.into());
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
        let spec = ProcessSpec::new(executable)
            .arg("run")
            .arg("--allow-read")
            .arg(&self.host_script)
            .arg(extension_dir);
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

#[cfg(test)]
mod tests {
    use super::super::{ExtensionRuntime, LaunchError, PlatformSupport, RuntimeKind};
    use crate::DenoRuntime;
    use native_osscode_platform::{NativePlatform, Os, Platform, ProcessSpec};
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
    fn declares_tested_platforms_and_apis() {
        let runtime = DenoRuntime::new("host.js");
        let capabilities = runtime.capabilities();
        for os in Os::ALL {
            assert_eq!(capabilities.platform_support(os), PlatformSupport::Tested);
        }
        assert!(capabilities.supports_api("commands.registerCommand"));
        assert!(!capabilities.supports_api("window.createWebviewPanel"));
    }

    #[test]
    fn kind_is_deno() {
        let runtime = DenoRuntime::new("host.js");
        assert_eq!(runtime.kind(), RuntimeKind::Deno);
    }
}
