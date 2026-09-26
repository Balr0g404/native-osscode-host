//! `TestEditor`: a minimal fake [`EditorHost`] that records what extensions
//! do, and [`TestHost`], a blocking harness over the asynchronous
//! [`ExtensionHost`] that feeds it — used to drive extension runtimes
//! end-to-end without a real IDE (PLAN.md §29).

use futures::executor::block_on;
use futures::StreamExt;
use native_osscode_api::{CommandHost, EditorHost, MessageSeverity, WindowHost};
use native_osscode_core::{ExtensionHost, HostError, Notifications};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::{DenoRuntime, ExtensionRuntime, NodeRuntime, RuntimeKind};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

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

/// Blocking harness: each request is run to completion with `block_on`, then
/// the notifications it produced are applied to the [`TestEditor`] — the
/// role an IDE's own executor and UI thread play for real. Use
/// [`TestHost::host`] to drive the async API directly (concurrent requests,
/// cancellation).
pub struct TestHost {
    host: ExtensionHost,
    notifications: Notifications,
    editor: TestEditor,
}

impl TestHost {
    pub fn new(host: ExtensionHost, notifications: Notifications) -> Self {
        Self {
            host,
            notifications,
            editor: TestEditor::default(),
        }
    }

    pub fn host(&self) -> &ExtensionHost {
        &self.host
    }

    pub fn kind(&self) -> RuntimeKind {
        self.host.kind()
    }

    pub fn pid(&self) -> Option<u32> {
        self.host.pid()
    }

    pub fn editor(&self) -> &TestEditor {
        &self.editor
    }

    pub fn set_request_timeout(&self, timeout: Duration) {
        self.host.set_request_timeout(timeout);
    }

    /// Applies the notifications received so far to the editor.
    pub fn dispatch_ready(&mut self) {
        while self.notifications.dispatch_ready(&self.editor) {}
    }

    pub fn activate(&mut self) -> Result<(), HostError> {
        let result = block_on(self.host.activate());
        self.dispatch_ready();
        result
    }

    pub fn execute_command(&mut self, command: &str) -> Result<(), HostError> {
        let result = block_on(self.host.execute_command(command));
        self.dispatch_ready();
        result
    }

    /// Stops the runtime and hands back the editor with everything it
    /// recorded, including what the extension did while shutting down
    /// (`deactivate()`): the notification stream is drained to its end.
    pub fn shutdown(self) -> Result<(Option<ExitStatus>, TestEditor), HostError> {
        let status = block_on(self.host.shutdown())?;
        for notification in block_on(self.notifications.collect::<Vec<_>>()) {
            notification.apply(&self.editor);
        }
        Ok((status, self.editor))
    }
}

/// Launches `fixtures/<name>` under `runtime` with a fresh [`TestEditor`].
/// The extension is not activated yet.
pub fn launch_fixture_with_runtime(
    runtime: &dyn ExtensionRuntime,
    name: &str,
) -> Result<TestHost, HostError> {
    let (host, notifications) =
        ExtensionHost::launch(runtime, &NativePlatform, &fixture_dir(name))?;
    Ok(TestHost::new(host, notifications))
}

/// Launches `fixtures/<name>` under the Node runtime with a fresh
/// [`TestEditor`]. The extension is not activated yet.
pub fn launch_fixture(name: &str) -> Result<TestHost, HostError> {
    launch_fixture_with_runtime(&node_runtime(), name)
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/native-osscode-testkit is two levels below the workspace root")
        .to_path_buf()
}
