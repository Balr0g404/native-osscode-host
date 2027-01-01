//! Node reference runtime (docs/PLAN.md §6): runs `runtimes/node/host.js`, which
//! shims the `vscode` module and speaks JSON Lines on stdin/stdout.

use crate::{
    permissions::Grants, ExtensionRuntime, LaunchError, Permissions, PlatformSupport,
    RuntimeCapabilities, RuntimeKind, RuntimeSession, Storage, Support,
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
    // Node's permission model, for an extension given `with_permissions`:
    // files and programs, and the network from Node 25 on.
    permissions: Support::Partial,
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
    permissions: Option<Permissions>,
}

impl NodeRuntime {
    /// `host_script` is the path to `runtimes/node/host.js`.
    pub fn new(host_script: impl Into<PathBuf>) -> Self {
        Self {
            host_script: host_script.into(),
            executable: None,
            storage: Storage::default(),
            permissions: None,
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
        let mut spec = ProcessSpec::new(&executable);
        let mut script = self.host_script.clone();
        // Absolute: what loads the extension takes a relative path for a module.
        let mut extension = std::path::absolute(extension_dir)?;
        let storage = match &self.permissions {
            None => self.storage.directory(platform),
            Some(permissions) => {
                let grants = Grants::new(
                    permissions,
                    RuntimeKind::Node,
                    platform,
                    &self.host_script,
                    extension_dir,
                    &self.storage,
                )?;
                spec = limited(spec, permissions, &grants, &flags(platform, &executable)?)?;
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
            RuntimeKind::Node,
            Box::new(transport),
            child,
        ))
    }
}

const FLAGS: [&str; 3] = ["--permission", "--allow-net", "--allow-ffi"];

/// Those of [`FLAGS`] this Node has.
fn flags(platform: &dyn Platform, executable: &Path) -> Result<Vec<&'static str>, LaunchError> {
    let script = format!(
        "process.stdout.write({FLAGS:?}.filter((f) => process.allowedNodeEnvironmentFlags.has(f)).join(' '))"
    );
    let spec = ProcessSpec::new(executable)
        .arg("-e")
        .arg(script)
        .env("NODE_OPTIONS", "");
    let output = platform.spawn(&spec)?.wait_with_output()?;
    let known = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(FLAGS
        .into_iter()
        .filter(|flag| known.split(' ').any(|name| name == *flag))
        .collect())
}

/// Starts Node with its permission model.
fn limited(
    mut spec: ProcessSpec,
    permissions: &Permissions,
    grants: &Grants,
    flags: &[&str],
) -> Result<ProcessSpec, LaunchError> {
    let cannot = |what: &str| LaunchError::CannotEnforce {
        kind: RuntimeKind::Node,
        what: what.to_string(),
    };
    if !flags.contains(&"--permission") {
        return Err(cannot(
            "it has no permission model (Node 22.13 or later has)",
        ));
    }
    // The person's own options could widen what follows.
    spec = spec.env("NODE_OPTIONS", "").arg("--permission");
    for (flag, paths) in [
        ("--allow-fs-read", &grants.read),
        ("--allow-fs-write", &grants.write),
    ] {
        let all = [PathBuf::from("*")];
        for path in paths.as_deref().unwrap_or(&all) {
            let mut argument = std::ffi::OsString::from(format!("{flag}="));
            argument.push(path);
            spec = spec.arg(argument);
        }
    }
    match (permissions.network, flags.contains(&"--allow-net")) {
        (true, true) => spec = spec.arg("--allow-net"),
        (false, false) => {
            return Err(cannot(
                "it cannot deny the network (Node 25 or later can, and Deno)",
            ))
        }
        _ => {}
    }
    if permissions.run {
        spec = spec
            .arg("--allow-child-process")
            .arg("--allow-worker")
            .arg("--allow-addons")
            .arg("--allow-wasi");
        if flags.contains(&"--allow-ffi") {
            spec = spec.arg("--allow-ffi");
        }
    }
    Ok(spec)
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
