//! Node reference runtime (docs/PLAN.md §6): runs `runtimes/node/host.js`, which
//! shims the `vscode` module and speaks JSON Lines on stdin/stdout.

use crate::{
    ExtensionRuntime, LaunchError, PlatformSupport, RuntimeCapabilities, RuntimeKind,
    RuntimeSession, Storage, Support,
};
use native_osscode_platform::{Os, Platform, ProcessSpec};
use native_osscode_protocol::JsonLinesTransport;
use std::io::BufReader;
use std::path::{Path, PathBuf};

const CAPABILITIES: RuntimeCapabilities = RuntimeCapabilities {
    commonjs: Support::Supported,
    // ES module entry points (`.mjs`, or `.js` in a "type": "module"
    // package, top-level await included) are loaded via dynamic `import()`;
    // see fixtures/esm-hello-world and fixtures/esm-type-module.
    esm: Support::Supported,
    npm: Support::Supported,
    // Loads a compiled N-API addon (`require('*.node')`); see
    // fixtures/native-addon.
    node_api: Support::Supported,
    child_process: Support::Supported,
    worker_threads: Support::Supported,
    module_hooks: Support::Supported,
    // `import ... from 'vscode'` in an ES module: the host serves `vscode`
    // as a virtual module through `module.registerHooks` (Node 22.15+; see
    // runtimes/node/host.js), verified against Prettier's real VSIX.
    vscode_esm_import: Support::Supported,
    permissions: Support::Unsupported,
    sandbox: Support::Unsupported,
    vscode_apis: crate::SHIM_APIS,
    // All three run the Hello World end-to-end test in CI.
    platforms: &[
        (Os::Linux, PlatformSupport::Tested),
        (Os::Windows, PlatformSupport::Tested),
        (Os::MacOs, PlatformSupport::Tested),
    ],
};

#[derive(Debug, Clone)]
pub struct NodeRuntime {
    host_script: PathBuf,
    /// Explicit `node` binary; looked up on `PATH` when `None`.
    executable: Option<PathBuf>,
    storage: Storage,
}

impl NodeRuntime {
    /// `host_script` is the path to `runtimes/node/host.js`.
    pub fn new(host_script: impl Into<PathBuf>) -> Self {
        Self {
            host_script: host_script.into(),
            executable: None,
            storage: Storage::default(),
        }
    }

    /// Uses a specific `node` binary instead of the one on `PATH` (e.g. a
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

    fn resolve_executable(&self, platform: &dyn Platform) -> Result<PathBuf, LaunchError> {
        match &self.executable {
            Some(path) => Ok(path.clone()),
            None => platform
                .find_executable("node")
                .ok_or_else(|| LaunchError::RuntimeNotFound {
                    kind: RuntimeKind::Node,
                    executable: "node".to_string(),
                }),
        }
    }
}

impl ExtensionRuntime for NodeRuntime {
    fn kind(&self) -> RuntimeKind {
        RuntimeKind::Node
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
                kind: RuntimeKind::Node,
                os,
            });
        }

        let executable = self.resolve_executable(platform)?;
        let mut spec = ProcessSpec::new(executable)
            .arg(&self.host_script)
            .arg(extension_dir);
        if let Some(directory) = self.storage.directory(platform) {
            spec = spec.arg(directory);
        }
        let mut child = platform.spawn(&spec)?;

        let stdin = child.stdin.take().expect("ProcessSpec pipes stdin");
        let stdout = child.stdout.take().expect("ProcessSpec pipes stdout");
        let transport = JsonLinesTransport::new(BufReader::new(stdout), stdin);

        Ok(RuntimeSession::new(
            RuntimeKind::Node,
            Box::new(transport),
            child,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_osscode_platform::NativePlatform;
    use std::io;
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
    fn missing_node_is_reported_as_runtime_not_found() {
        let runtime = NodeRuntime::new("host.js");
        let error = runtime
            .launch(&EmptyPathPlatform, Path::new("ext"))
            .unwrap_err();
        assert!(
            matches!(
                error,
                LaunchError::RuntimeNotFound {
                    kind: RuntimeKind::Node,
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn declares_tested_platforms_and_apis() {
        let runtime = NodeRuntime::new("host.js");
        let capabilities = runtime.capabilities();
        for os in Os::ALL {
            assert_eq!(capabilities.platform_support(os), PlatformSupport::Tested);
        }
        assert!(capabilities.supports_api("commands.registerCommand"));
        assert!(!capabilities.supports_api("notebooks.createNotebookController"));
    }
}
