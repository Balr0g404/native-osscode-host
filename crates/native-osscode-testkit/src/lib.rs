//! `TestEditor`: a minimal fake [`EditorHost`] that records what extensions
//! do, and [`TestHost`], a blocking harness over the asynchronous
//! [`ExtensionHost`] that feeds it — used to drive extension runtimes
//! end-to-end without a real IDE (PLAN.md §29).

use futures::executor::block_on;
use futures::StreamExt;
use native_osscode_api::languages::{Grammar, LanguageContribution, LanguageRegistry, SnippetFile};
use native_osscode_api::theme::color_theme::ColorTheme;
use native_osscode_api::theme::editor_theme::EditorTheme;
use native_osscode_api::theme::file_icon_theme::FileIconTheme;
use native_osscode_api::theme::product_icon_theme::ProductIconTheme;
use native_osscode_api::{
    CommandHost, ContributingExtension, ContributionHost, EditorHost, MessageSeverity, WindowHost,
};
use native_osscode_core::{ExtensionHost, HostError, Notifications};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::{DenoRuntime, ExtensionRuntime, NodeRuntime, RuntimeKind};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

/// A declarative contribution the editor received, by extension id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Contribution {
    Language {
        extension: String,
        id: String,
    },
    Grammar {
        extension: String,
        scope_name: String,
        language: Option<String>,
    },
    Snippets {
        extension: String,
        path: String,
        count: usize,
    },
    ColorTheme {
        extension: String,
        label: String,
    },
    FileIconTheme {
        extension: String,
        label: String,
    },
    ProductIconTheme {
        extension: String,
        label: String,
    },
}

/// Records every call an extension makes into the editor.
#[derive(Debug, Default)]
pub struct TestEditor {
    commands: RefCell<Vec<String>>,
    messages: RefCell<Vec<(MessageSeverity, String)>>,
    contributions: RefCell<Vec<Contribution>>,
    languages: RefCell<LanguageRegistry>,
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

    /// Declarative contributions received so far, in order.
    pub fn contributions(&self) -> Vec<Contribution> {
        self.contributions.borrow().clone()
    }

    /// The language of a file, among the languages contributed so far.
    pub fn detect_language(&self, path: &str, first_line: Option<&str>) -> Option<String> {
        self.languages
            .borrow()
            .detect(path, first_line)
            .map(str::to_string)
    }

    fn record(&self, contribution: Contribution) {
        self.contributions.borrow_mut().push(contribution);
    }
}

impl ContributionHost for TestEditor {
    fn add_language(&self, extension: ContributingExtension<'_>, language: &LanguageContribution) {
        self.languages
            .borrow_mut()
            .register(extension.location, language);
        self.record(Contribution::Language {
            extension: extension.id.to_string(),
            id: language.id.clone(),
        });
    }

    fn add_grammar(&self, extension: ContributingExtension<'_>, grammar: &Grammar) {
        self.record(Contribution::Grammar {
            extension: extension.id.to_string(),
            scope_name: grammar.scope_name.clone(),
            language: grammar.language.clone(),
        });
    }

    fn add_snippets(&self, extension: ContributingExtension<'_>, snippets: &SnippetFile) {
        self.record(Contribution::Snippets {
            extension: extension.id.to_string(),
            path: snippets.path.to_string_lossy().replace('\\', "/"),
            count: snippets.snippets.len(),
        });
    }

    fn add_color_theme(
        &self,
        extension: ContributingExtension<'_>,
        theme: &ColorTheme,
        _editor_theme: &EditorTheme,
    ) {
        self.record(Contribution::ColorTheme {
            extension: extension.id.to_string(),
            label: theme.label.clone(),
        });
    }

    fn add_file_icon_theme(&self, extension: ContributingExtension<'_>, theme: &FileIconTheme) {
        self.record(Contribution::FileIconTheme {
            extension: extension.id.to_string(),
            label: theme.label.clone(),
        });
    }

    fn add_product_icon_theme(
        &self,
        extension: ContributingExtension<'_>,
        theme: &ProductIconTheme,
    ) {
        self.record(Contribution::ProductIconTheme {
            extension: extension.id.to_string(),
            label: theme.label.clone(),
        });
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

    fn contributions(&self) -> &dyn ContributionHost {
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
