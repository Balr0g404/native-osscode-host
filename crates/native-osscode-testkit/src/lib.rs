//! `TestEditor`: a minimal fake [`EditorHost`] that records what extensions
//! do, used to drive extension runtimes end-to-end without a real IDE
//! (PLAN.md §29, M0–M2).

use native_osscode_api::{CommandHost, EditorHost, MessageSeverity, WindowHost};
use native_osscode_core::{ExtensionHost, HostError};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::{DenoRuntime, ExtensionRuntime, NodeRuntime};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Records every call an extension makes into the editor.
#[derive(Debug, Default)]
pub struct TestEditor {
    commands: RefCell<Vec<String>>,
    messages: RefCell<Vec<(MessageSeverity, String)>>,
}

impl TestEditor {
    /// Commands registered so far, in registration order.
    pub fn commands(&self) -> Vec<String> {
        self.commands.borrow().clone()
    }

    /// Notifications shown so far, in order.
    pub fn messages(&self) -> Vec<(MessageSeverity, String)> {
        self.messages.borrow().clone()
    }
}

impl CommandHost for TestEditor {
    fn register_command(&self, command: &str) {
        self.commands.borrow_mut().push(command.to_string());
    }
}

impl WindowHost for TestEditor {
    fn show_message(&self, severity: MessageSeverity, message: &str) {
        self.messages
            .borrow_mut()
            .push((severity, message.to_string()));
    }
}

impl EditorHost for TestEditor {
    fn commands(&self) -> &dyn CommandHost {
        self
    }

    fn window(&self) -> &dyn WindowHost {
        self
    }
}

/// The Node reference runtime, using `runtimes/node/host.js` from this
/// workspace.
pub fn node_runtime() -> NodeRuntime {
    NodeRuntime::new(
        workspace_root()
            .join("runtimes")
            .join("node")
            .join("host.js"),
    )
}

/// The Deno alternative runtime (PLAN.md §29, M3), using
/// `runtimes/deno/host.js` from this workspace.
pub fn deno_runtime() -> DenoRuntime {
    DenoRuntime::new(
        workspace_root()
            .join("runtimes")
            .join("deno")
            .join("host.js"),
    )
}

/// Path of `fixtures/<name>` in this workspace.
pub fn fixture_dir(name: &str) -> PathBuf {
    workspace_root().join("fixtures").join(name)
}

/// Launches `fixtures/<name>` under `runtime` with a fresh [`TestEditor`].
/// The extension is not activated yet.
pub fn launch_fixture_with_runtime(
    runtime: &dyn ExtensionRuntime,
    name: &str,
) -> Result<ExtensionHost<TestEditor>, HostError> {
    ExtensionHost::launch(
        runtime,
        &NativePlatform,
        &fixture_dir(name),
        TestEditor::default(),
    )
}

/// Launches `fixtures/<name>` under the Node runtime with a fresh
/// [`TestEditor`]. The extension is not activated yet.
pub fn launch_fixture(name: &str) -> Result<ExtensionHost<TestEditor>, HostError> {
    launch_fixture_with_runtime(&node_runtime(), name)
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/native-osscode-testkit is two levels below the workspace root")
        .to_path_buf()
}
