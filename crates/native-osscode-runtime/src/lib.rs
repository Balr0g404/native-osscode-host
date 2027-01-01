//! `ExtensionRuntime` abstraction (docs/PLAN.md §6–7, §24): a JS runtime able to
//! execute VS Code extensions (Node today; Deno and Edge.js later), the
//! capabilities it declares, and the [`RuntimeSession`] that owns a running
//! instance and its lifecycle.

mod deno;
mod node;
mod permissions;

pub use deno::DenoRuntime;
pub use node::NodeRuntime;
pub use permissions::{Access, Permissions};

use native_osscode_platform::{self as platform, Os, Platform};
use native_osscode_protocol::{HostMessage, RuntimeMessage, Transport};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeKind {
    Node,
    Deno,
    Edge,
}

impl fmt::Display for RuntimeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RuntimeKind::Node => "Node",
            RuntimeKind::Deno => "Deno",
            RuntimeKind::Edge => "Edge.js",
        })
    }
}

/// Support level for a capability (docs/PLAN.md §27).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    Partial,
    Unsupported,
}

/// Platform status for a runtime (docs/PLAN.md §7: a platform is only declared
/// supported once automated tests cover it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformSupport {
    /// Covered by the CI matrix.
    Tested,
    /// Expected to work, not covered by CI.
    Untested,
    Unsupported,
}

/// The version of the `vscode` API the shim stands for: what
/// `vscode.version` answers, and what an extension's `engines.vscode` is
/// checked against.
pub const VSCODE_API_VERSION: &str = "1.140.0";

/// The `vscode` API members the mini-hosts' shim implements
/// (`runtimes/*/host.js` with `runtimes/shared/*.cjs`): commands and
/// messages, `workspace` documents and events (M10), `languages` diagnostics
/// and providers (M11), configuration, output channels and the active editor
/// (M12). Both runtimes load the same shim, so they share the list; the
/// compatibility analyzer checks each name against `vscode.d.ts`. A name is
/// listed only when it does what VS Code's does, as far as an extension can
/// tell. The subsystems the editor shows nothing of (SCM, debug,
/// notebooks, chat) exist so that an extension starts, and are not listed.
pub const SHIM_APIS: &[&str] = &[
    "commands.registerCommand",
    "window.showInformationMessage",
    "window.showWarningMessage",
    "window.showErrorMessage",
    // M10
    "Disposable",
    "EventEmitter",
    "Uri",
    "Position",
    "Range",
    "TextEdit",
    "WorkspaceEdit",
    "EndOfLine",
    "workspace.textDocuments",
    "workspace.workspaceFolders",
    "workspace.name",
    "workspace.onDidOpenTextDocument",
    "workspace.onDidChangeTextDocument",
    "workspace.onDidSaveTextDocument",
    "workspace.onDidCloseTextDocument",
    "workspace.onDidChangeWorkspaceFolders",
    "workspace.getWorkspaceFolder",
    "workspace.asRelativePath",
    "workspace.openTextDocument",
    "workspace.applyEdit",
    // M11
    "Diagnostic",
    "DiagnosticSeverity",
    "DiagnosticTag",
    "CompletionItem",
    "CompletionItemKind",
    "CompletionList",
    "CompletionTriggerKind",
    "Hover",
    "Location",
    "MarkdownString",
    "SnippetString",
    "languages.createDiagnosticCollection",
    "languages.getDiagnostics",
    "languages.getLanguages",
    "languages.registerCompletionItemProvider",
    "languages.registerHoverProvider",
    "languages.registerDefinitionProvider",
    "languages.registerDocumentFormattingEditProvider",
    // M12 (what Prettier's real VSIX uses)
    "commands.executeCommand",
    "commands.getCommands",
    "languages.setLanguageConfiguration",
    "window.createOutputChannel",
    "window.createStatusBarItem",
    "window.activeTextEditor",
    "window.createTextEditorDecorationType",
    "window.createWebviewPanel",
    "tests.createTestController",
    "scm.createSourceControl",
    "debug.registerDebugConfigurationProvider",
    "debug.registerDebugAdapterDescriptorFactory",
    "debug.registerDebugAdapterTrackerFactory",
    "debug.startDebugging",
    "debug.stopDebugging",
    "debug.activeDebugSession",
    "debug.activeDebugConsole",
    "debug.breakpoints",
    "debug.asDebugSourceUri",
    "debug.onDidStartDebugSession",
    "debug.onDidTerminateDebugSession",
    "debug.onDidChangeActiveDebugSession",
    "debug.onDidReceiveDebugSessionCustomEvent",
    "debug.onDidChangeBreakpoints",
    "window.registerWebviewViewProvider",
    "window.visibleTextEditors",
    "window.onDidChangeActiveTextEditor",
    "window.onDidChangeTextEditorSelection",
    "window.activeColorTheme",
    "window.onDidChangeActiveColorTheme",
    "StatusBarAlignment",
    "ColorThemeKind",
    "ThemeColor",
    "ThemeIcon",
    "FileType",
    "workspace.getConfiguration",
    "workspace.onDidChangeConfiguration",
    "workspace.isTrusted",
    "workspace.onDidGrantWorkspaceTrust",
    "workspace.fs",
    "workspace.createFileSystemWatcher",
    "CodeAction",
    "CodeActionKind",
    "LanguageStatusSeverity",
    "languages.match",
    "languages.createLanguageStatusItem",
    "languages.registerCodeActionsProvider",
    "languages.registerDocumentRangeFormattingEditProvider",
    // M12, language clients: values the shim reports about itself and
    // helpers that do what VS Code's do. (The classes and enums that are
    // plain data are counted too, from `vscode-types.json`; see
    // `RuntimeCapabilities::supports_api`.)
    "version",
    "env.appName",
    "env.appRoot",
    "env.appHost",
    "env.uriScheme",
    "env.language",
    "env.machineId",
    "env.sessionId",
    "env.isNewAppInstall",
    "env.isTelemetryEnabled",
    "env.onDidChangeTelemetryEnabled",
    "env.shell",
    "env.uiKind",
    "env.remoteName",
    "env.asExternalUri",
    "extensions.all",
    "extensions.getExtension",
    "extensions.onDidChange",
    "window.withProgress",
    "window.setStatusBarMessage",
    "CancellationTokenSource",
    "CancellationError",
    "Selection",
    // Prompts, file events and visible editors: each is routed to the
    // editor (`Ask`, `FilesChanged`, `VisibleEditors`, `Tabs`, ...).
    "window.showQuickPick",
    "window.createQuickPick",
    "window.showOpenDialog",
    "window.showSaveDialog",
    "window.showTextDocument",
    "window.onDidChangeVisibleTextEditors",
    "window.tabGroups",
    "QuickPickItemKind",
    "env.openExternal",
    "workspace.onWillSaveTextDocument",
    "workspace.onDidCreateFiles",
    "workspace.onDidDeleteFiles",
    "workspace.onDidRenameFiles",
    "workspace.onWillCreateFiles",
    "workspace.onWillDeleteFiles",
    "workspace.onWillRenameFiles",
    // M13: language features beyond completion, hover, definition and
    // formatting; each reaches the editor as a `Provide` request.
    "languages.registerCallHierarchyProvider",
    "languages.registerCodeLensProvider",
    "languages.registerColorProvider",
    "languages.registerDeclarationProvider",
    "languages.registerDocumentHighlightProvider",
    "languages.registerDocumentLinkProvider",
    "languages.registerDocumentRangeSemanticTokensProvider",
    "languages.registerDocumentSemanticTokensProvider",
    "languages.registerDocumentSymbolProvider",
    "languages.registerFoldingRangeProvider",
    "languages.registerImplementationProvider",
    "languages.registerInlayHintsProvider",
    "languages.registerInlineCompletionItemProvider",
    "languages.registerInlineValuesProvider",
    "languages.registerLinkedEditingRangeProvider",
    "languages.registerOnTypeFormattingEditProvider",
    "languages.registerReferenceProvider",
    "languages.registerRenameProvider",
    "languages.registerSelectionRangeProvider",
    "languages.registerSignatureHelpProvider",
    "languages.registerTypeDefinitionProvider",
    "languages.registerTypeHierarchyProvider",
    "languages.registerWorkspaceSymbolProvider",
    // Providers say when their answers change; content providers make
    // virtual documents; diagnostics collections report their changes.
    "languages.onDidChangeDiagnostics",
    "workspace.registerTextDocumentContentProvider",
    // The rest of the surface that does what VS Code's does (runtimes/shared/
    // complete.cjs, files.cjs, tasks.cjs, l10n.cjs, authentication.cjs): files and
    // watchers that fire, tasks run as processes, terminals as headless shells,
    // data classes and enums.
    // APIs
    "authentication.getAccounts",
    "authentication.getSession",
    "authentication.onDidChangeSessions",
    "authentication.registerAuthenticationProvider",
    "commands.registerTextEditorCommand",
    "env.createTelemetryLogger",
    "env.isAppPortable",
    "env.logLevel",
    "env.onDidChangeLogLevel",
    "l10n.bundle",
    "l10n.t",
    "l10n.uri",
    "tasks.executeTask",
    "tasks.fetchTasks",
    "tasks.onDidEndTask",
    "tasks.onDidEndTaskProcess",
    "tasks.onDidStartTask",
    "tasks.onDidStartTaskProcess",
    "tasks.registerTaskProvider",
    "tasks.taskExecutions",
    "window.createTerminal",
    "window.onDidCloseTerminal",
    "window.onDidOpenTerminal",
    "window.showWorkspaceFolderPick",
    "window.terminals",
    "workspace.decode",
    "workspace.encode",
    "workspace.findFiles",
    "workspace.registerTaskProvider",
    "workspace.rootPath",
    // Questions the editor answers (see Ask in native-osscode-api): input boxes,
    // the clipboard, saving, workspace folders, a document's language.
    "window.showInputBox",
    "window.createInputBox",
    "env.clipboard",
    "workspace.save",
    "workspace.saveAll",
    "workspace.saveAs",
    "workspace.updateWorkspaceFolders",
    "languages.setTextDocumentLanguage",
    "InputBoxValidationSeverity",
    // No notebook exists in this host: nothing is open, nothing fires.
    "window.activeNotebookEditor",
    "window.onDidChangeActiveNotebookEditor",
    "window.onDidChangeNotebookEditorSelection",
    "window.onDidChangeNotebookEditorVisibleRanges",
    "window.onDidChangeVisibleNotebookEditors",
    "window.visibleNotebookEditors",
    "workspace.notebookDocuments",
    "workspace.onDidChangeNotebookDocument",
    "workspace.onDidCloseNotebookDocument",
    "workspace.onDidOpenNotebookDocument",
    "workspace.onDidSaveNotebookDocument",
    "workspace.onWillSaveNotebookDocument",
    // Classes
    "CallHierarchyIncomingCall",
    "CallHierarchyItem",
    "CallHierarchyOutgoingCall",
    "CodeLens",
    "Color",
    "ColorInformation",
    "ColorPresentation",
    "CustomExecution",
    "DiagnosticRelatedInformation",
    "DocumentHighlight",
    "DocumentLink",
    "DocumentSymbol",
    "FileSystemError",
    "FoldingRange",
    "InlayHint",
    "InlayHintLabelPart",
    "InlineCompletionItem",
    "InlineCompletionList",
    "InlineValueEvaluatableExpression",
    "InlineValueText",
    "InlineValueVariableLookup",
    "LinkedEditingRanges",
    "ParameterInformation",
    "ProcessExecution",
    "RelativePattern",
    "SelectionRange",
    "SemanticTokens",
    "SemanticTokensBuilder",
    "SemanticTokensEdit",
    "SemanticTokensEdits",
    "SemanticTokensLegend",
    "ShellExecution",
    "SignatureHelp",
    "SignatureInformation",
    "TabInputText",
    "Task",
    "TaskGroup",
    "TelemetryTrustedValue",
    "TreeItem",
    "TypeHierarchyItem",
    // Enums
    "CodeActionTriggerKind",
    "CompletionItemTag",
    "ConfigurationTarget",
    "DecorationRangeBehavior",
    "DocumentHighlightKind",
    "DocumentPasteTriggerKind",
    "ExtensionKind",
    "ExtensionMode",
    "FileChangeType",
    "FilePermission",
    "FoldingRangeKind",
    "IndentAction",
    "InlayHintKind",
    "InlineCompletionTriggerKind",
    "LogLevel",
    "OverviewRulerLane",
    "ProgressLocation",
    "ShellQuoting",
    "SignatureHelpTriggerKind",
    "SymbolKind",
    "SymbolTag",
    "SyntaxTokenType",
    "TaskPanelKind",
    "TaskRevealKind",
    "TaskScope",
    "TextDocumentChangeReason",
    "TextDocumentSaveReason",
    "TextEditorCursorStyle",
    "TextEditorLineNumbersStyle",
    "TextEditorRevealType",
    "TextEditorSelectionChangeKind",
    "TreeItemCheckboxState",
    "TreeItemCollapsibleState",
    "UIKind",
    "ViewColumn",
    "window.createTreeView",
    "window.registerTreeDataProvider",
    "TreeItem",
];

/// Classes and enums of `vscode.d.ts` that are plain data (constructor
/// arguments stored by name, enum members): the shim builds them from this
/// file, `runtimes/shared/vscode-types.json`.
fn shim_types() -> &'static std::collections::HashSet<String> {
    static TYPES: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        let json: serde_json::Value =
            serde_json::from_str(include_str!("../../../runtimes/shared/vscode-types.json"))
                .expect("vscode-types.json is valid JSON");
        ["classes", "enums"]
            .iter()
            .flat_map(|group| json[group].as_object().into_iter().flatten())
            .map(|(name, _)| name.clone())
            .collect()
    })
}

/// What a runtime can do, declared statically so the compatibility analyzer
/// and runtime selection (docs/PLAN.md §12, M22) can reason about it without
/// starting the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCapabilities {
    pub commonjs: Support,
    pub esm: Support,
    pub npm: Support,
    pub node_api: Support,
    pub child_process: Support,
    pub worker_threads: Support,
    /// Whether the runtime lets extension code itself intercept module
    /// resolution/loading (e.g. Node's `require.extensions`), as opposed to
    /// only the host being able to (docs/PLAN.md §29 M4).
    pub module_hooks: Support,
    /// Whether an ES module extension can `import` the `vscode` module
    /// itself (not through `createRequire`), as bundles such as Prettier's
    /// do.
    pub vscode_esm_import: Support,
    /// Fine-grained permissions (filesystem, network, env, process, FFI).
    pub permissions: Support,
    pub sandbox: Support,
    /// `vscode` API members the runtime's shim implements, e.g.
    /// `"commands.registerCommand"`.
    pub vscode_apis: &'static [&'static str],
    pub platforms: &'static [(Os, PlatformSupport)],
}

impl RuntimeCapabilities {
    pub fn platform_support(&self, os: Os) -> PlatformSupport {
        self.platforms
            .iter()
            .find(|(candidate, _)| *candidate == os)
            .map(|(_, support)| *support)
            .unwrap_or(PlatformSupport::Unsupported)
    }

    pub fn supports_api(&self, api: &str) -> bool {
        self.vscode_apis.contains(&api) || shim_types().contains(api)
    }
}

#[derive(Debug)]
pub enum LaunchError {
    /// The runtime's executable could not be found on this machine.
    RuntimeNotFound {
        kind: RuntimeKind,
        executable: String,
    },
    /// The runtime is known not to work on this OS.
    UnsupportedPlatform {
        kind: RuntimeKind,
        os: Os,
    },
    /// The runtime cannot hold the extension to its [`Permissions`], so it
    /// was not started.
    CannotEnforce {
        kind: RuntimeKind,
        what: String,
    },
    Io(io::Error),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaunchError::RuntimeNotFound { kind, executable } => {
                write!(f, "{kind} runtime not found (looked for `{executable}`)")
            }
            LaunchError::UnsupportedPlatform { kind, os } => {
                write!(f, "{kind} runtime is not supported on {os:?}")
            }
            LaunchError::CannotEnforce { kind, what } => {
                write!(
                    f,
                    "{kind} cannot enforce the extension's permissions: {what}"
                )
            }
            LaunchError::Io(error) => write!(f, "failed to launch runtime: {error}"),
        }
    }
}

impl std::error::Error for LaunchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LaunchError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for LaunchError {
    fn from(error: io::Error) -> Self {
        LaunchError::Io(error)
    }
}

/// Where a runtime keeps what extensions store: `globalState`,
/// `workspaceState` and their storage folders. Secrets are never written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Storage {
    /// `native-osscode-host/extension-storage` in the person's data
    /// directory ([`Platform::user_data_dir`]), shared by every editor that
    /// says nothing else; [`Storage::Session`] when there is none.
    #[default]
    UserData,
    /// This folder, created if needed. It must be one only the person can
    /// write to: extensions run programs they downloaded there.
    Directory(PathBuf),
    /// A private temporary folder, removed when the runtime exits.
    Session,
}

impl Storage {
    fn directory(&self, platform: &dyn Platform) -> Option<PathBuf> {
        match self {
            Storage::UserData => platform
                .user_data_dir("native-osscode-host")
                .map(|directory| directory.join("extension-storage")),
            Storage::Directory(directory) => Some(directory.clone()),
            Storage::Session => None,
        }
    }
}

/// A JS runtime able to host VS Code extensions.
pub trait ExtensionRuntime {
    fn kind(&self) -> RuntimeKind;

    fn capabilities(&self) -> &RuntimeCapabilities;

    /// Starts a runtime instance for the extension in `extension_dir`. The
    /// extension is loaded but not activated until the host sends
    /// [`HostMessage::Activate`] (docs/PLAN.md §23: lazy activation).
    fn launch(
        &self,
        platform: &dyn Platform,
        extension_dir: &Path,
    ) -> Result<RuntimeSession, LaunchError>;
}

/// How long [`RuntimeSession::shutdown`] waits for a clean exit before
/// killing the runtime.
pub const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// A running runtime instance: its protocol [`Transport`] plus, for a local
/// runtime, the OS process it lives in. Dropping a session kills a process
/// that is still running, so a crashed or abandoned host never leaks
/// runtimes.
pub struct RuntimeSession {
    kind: RuntimeKind,
    transport: Arc<dyn Transport>,
    process: Option<Child>,
}

impl RuntimeSession {
    /// Session backed by a local child process.
    pub fn new(kind: RuntimeKind, transport: Box<dyn Transport>, process: Child) -> Self {
        Self {
            kind,
            transport: Arc::from(transport),
            process: Some(process),
        }
    }

    /// Session with no local process (in-process, remote, or test
    /// runtimes — docs/PLAN.md §37 requires not assuming the runtime is local).
    pub fn from_transport(kind: RuntimeKind, transport: Box<dyn Transport>) -> Self {
        Self {
            kind,
            transport: Arc::from(transport),
            process: None,
        }
    }

    pub fn kind(&self) -> RuntimeKind {
        self.kind
    }

    /// OS process id of a local runtime.
    pub fn pid(&self) -> Option<u32> {
        self.process.as_ref().map(Child::id)
    }

    pub fn send(&self, message: &HostMessage) -> io::Result<()> {
        self.transport.send(message)
    }

    pub fn recv(&self) -> io::Result<Option<RuntimeMessage>> {
        self.transport.recv()
    }

    /// See [`Transport::recv_timeout`].
    pub fn recv_timeout(&self, timeout: Duration) -> io::Result<Option<RuntimeMessage>> {
        self.transport.recv_timeout(timeout)
    }

    /// The session's transport, shareable with a thread that receives while
    /// others send.
    pub fn transport(&self) -> Arc<dyn Transport> {
        self.transport.clone()
    }

    /// Asks the runtime to exit, waits up to `grace`, then kills it.
    /// Returns the exit status of a local runtime, `None` otherwise.
    pub fn shutdown(mut self, grace: Duration) -> io::Result<Option<ExitStatus>> {
        // A runtime that already died has closed its stdin: that is not an
        // error for shutdown, the wait below reports how it exited.
        match self.transport.send(&HostMessage::Shutdown) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
            Err(error) if self.process.is_none() => return Err(error),
            Err(_) => {}
        }
        match self.process.as_mut() {
            Some(child) => platform::terminate(child, grace).map(Some),
            None => Ok(None),
        }
    }
}

impl Drop for RuntimeSession {
    /// Runs after [`RuntimeSession::shutdown`] too. Closing the transport is
    /// what releases a runtime that is not a local process (nothing else
    /// would close a socket to a remote one) and ends any thread still
    /// receiving from it.
    fn drop(&mut self) {
        if let Some(child) = self.process.as_mut() {
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        self.transport.close();
    }
}

impl fmt::Debug for RuntimeSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeSession")
            .field("kind", &self.kind)
            .field("pid", &self.pid())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    /// Remote-like transport: never closes on its own; records what the
    /// session does to it.
    #[derive(Default)]
    struct Probe {
        sent: Mutex<Vec<HostMessage>>,
        closed: AtomicBool,
    }

    struct ProbeTransport(Arc<Probe>);

    impl Transport for ProbeTransport {
        fn send(&self, message: &HostMessage) -> io::Result<()> {
            self.0.sent.lock().unwrap().push(message.clone());
            Ok(())
        }
        fn recv(&self) -> io::Result<Option<RuntimeMessage>> {
            Ok(None)
        }
        fn recv_timeout(&self, _timeout: Duration) -> io::Result<Option<RuntimeMessage>> {
            Ok(None)
        }
        fn close(&self) {
            self.0.closed.store(true, Ordering::SeqCst);
        }
    }

    fn session() -> (RuntimeSession, Arc<Probe>) {
        let probe = Arc::new(Probe::default());
        let session = RuntimeSession::from_transport(
            RuntimeKind::Node,
            Box::new(ProbeTransport(probe.clone())),
        );
        (session, probe)
    }

    #[test]
    fn shutdown_asks_the_runtime_to_exit_then_closes_the_transport() {
        let (session, probe) = session();
        assert_eq!(session.shutdown(DEFAULT_SHUTDOWN_GRACE).unwrap(), None);
        assert_eq!(*probe.sent.lock().unwrap(), vec![HostMessage::Shutdown]);
        assert!(probe.closed.load(Ordering::SeqCst));
    }

    #[test]
    fn dropping_a_session_closes_its_transport() {
        let (session, probe) = session();
        drop(session);
        assert!(probe.closed.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod api_version_tests {
    #[test]
    fn the_shim_reports_the_version_the_host_checks_extensions_against() {
        let environment = include_str!("../../../runtimes/shared/environment.cjs");
        assert!(
            environment.contains(&format!(
                "const API_VERSION = '{}';",
                crate::VSCODE_API_VERSION
            )),
            "runtimes/shared/environment.cjs and VSCODE_API_VERSION disagree"
        );
    }
}
