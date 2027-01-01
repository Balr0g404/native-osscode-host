//! JSON Lines wire protocol between the editor host (Rust) and an extension
//! runtime (Node/Deno/Edge): one JSON object per line on stdin/stdout.
//!
//! Since M5 (docs/PLAN.md §29) it is a real RPC: every host *request* carries a
//! [`RequestId`] that the runtime echoes in its *response* (or in an
//! [`RuntimeMessage::Error`]); everything else is a *notification* with no
//! id and no reply (`Shutdown`, `Cancel`, `RegisterCommand`,
//! `ShowInformationMessage`, and since M10 the workspace and document
//! messages: the host tells the runtime what happens in the editor, and an
//! extension's `applyEdit` goes out as `ApplyEdit`, answered later by
//! `EditResult` carrying the same `edit_id`). M11 adds `vscode.languages`:
//! diagnostics and provider registrations go out as notifications, and the
//! host asks a registered provider for completions, hover, definitions or
//! formatting edits with `Provide*` requests, each answered by its own
//! response message.

use serde::{Deserialize, Serialize};

/// Correlates a host request with the runtime's response. Allocated by the
/// host, unique per session; a plain number on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(pub u64);

/// Messages sent from the editor host to the extension runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    /// Request: require the extension's entry point and call its
    /// `activate()`. Answered by [`RuntimeMessage::Activated`].
    Activate { id: RequestId },
    /// Request: invoke a previously registered command. Answered by
    /// [`RuntimeMessage::CommandExecuted`].
    ExecuteCommand {
        id: RequestId,
        command: String,
        /// The command's arguments, JSON as the extension gave them (a code
        /// action's `command.arguments`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arguments: Vec<serde_json::Value>,
    },
    /// Request: make a debug configuration ready and run its adapter, for a
    /// client of the Debug Adapter Protocol to connect to. Answered by
    /// [`RuntimeMessage::DebugSession`].
    StartDebugSession {
        id: RequestId,
        /// The type of the debugger, which the configuration may not say.
        debug_type: String,
        configuration: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        /// The id of the session this one belongs to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    /// Request: the configurations an extension proposes for a type of
    /// debugger. Answered by [`RuntimeMessage::DebugConfigurations`].
    ProvideDebugConfigurations {
        id: RequestId,
        debug_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        /// Those found as they are asked for, not those `launch.json` begins
        /// with.
        #[serde(default)]
        dynamic: bool,
    },
    /// Notification: the host no longer waits for request `id`; the runtime
    /// must not send its response. Running JS cannot be preempted, so this
    /// is "stop caring", not "interrupt".
    Cancel { id: RequestId },
    /// Notification: ask the runtime to exit cleanly.
    Shutdown,
    /// Notification: the workspace folders are these (sent at start and
    /// whenever they change).
    WorkspaceFolders { folders: Vec<WireFolder> },
    /// Notification: a document was opened in the editor.
    DocumentOpened {
        uri: String,
        language_id: String,
        version: i32,
        text: String,
    },
    /// Notification: a document's text changed.
    DocumentChanged {
        uri: String,
        version: i32,
        changes: Vec<WireChange>,
    },
    /// Notification: a document was saved.
    DocumentSaved { uri: String },
    /// Notification: a document was closed.
    DocumentClosed { uri: String },
    /// Notification: the outcome of the runtime's `ApplyEdit` `edit_id`.
    EditResult { edit_id: u64, applied: bool },
    /// Notification: the editor's settings, flattened (`"prettier.semi":
    /// false`). Replaces the previous ones; the runtime layers them over the
    /// defaults of the extension's `contributes.configuration`.
    Configuration { values: serde_json::Value },
    /// Notification: what a word is in languages the extension declares (the
    /// `wordPattern` of their configuration files).
    WordPatterns { patterns: Vec<WireWordPattern> },
    /// Notification: whether the person trusts the workspace (VS Code's
    /// Workspace Trust). Until the first one arrives the runtime reports a
    /// trusted workspace. After that, only `false` → `true` is honoured
    /// (and fires `onDidGrantWorkspaceTrust`): as in VS Code, withdrawing
    /// trust takes a restart of the runtime.
    WorkspaceTrust { trusted: bool },
    /// Notification: the document of the editor's active text editor, or
    /// none.
    ActiveEditor {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    /// Notification: where the cursors are in the text editor of document
    /// `uri`, the main one first.
    Selections {
        uri: String,
        selections: Vec<WireSelection>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<WireSelectionChangeKind>,
    },
    /// Request: completions from provider `provider_id`. Answered by
    /// [`RuntimeMessage::Completions`].
    ProvideCompletion {
        id: RequestId,
        provider_id: u64,
        uri: String,
        position: WirePosition,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trigger_character: Option<String>,
    },
    /// Request: the provider's `resolveCompletionItem` for the item that
    /// carried `token`. Answered by [`RuntimeMessage::CompletionResolved`].
    ResolveCompletion {
        id: RequestId,
        provider_id: u64,
        token: u64,
    },
    /// Request: hover from provider `provider_id`. Answered by
    /// [`RuntimeMessage::HoverResult`].
    ProvideHover {
        id: RequestId,
        provider_id: u64,
        uri: String,
        position: WirePosition,
    },
    /// Request: definitions from provider `provider_id`. Answered by
    /// [`RuntimeMessage::Definitions`].
    ProvideDefinition {
        id: RequestId,
        provider_id: u64,
        uri: String,
        position: WirePosition,
    },
    /// Request: edits formatting a range of a document, from provider
    /// `provider_id`. Answered by [`RuntimeMessage::FormattingEdits`].
    ProvideRangeFormatting {
        id: RequestId,
        provider_id: u64,
        uri: String,
        range: WireRange,
        tab_size: u32,
        insert_spaces: bool,
    },
    /// Request: code actions for a range, from provider `provider_id`.
    /// `only` limits them to these kinds (`source.fixAll`...). Answered by
    /// [`RuntimeMessage::CodeActions`].
    ProvideCodeActions {
        id: RequestId,
        provider_id: u64,
        uri: String,
        range: WireRange,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        only: Vec<String>,
    },
    /// Notification: the editor's answer to the runtime's
    /// [`RuntimeMessage::Ask`] `ask_id`.
    AskAnswer { ask_id: u64, answer: WireAnswer },
    /// Request: the children of an item of a tree view, or its roots.
    /// Answered by [`RuntimeMessage::TreeItems`].
    TreeChildren {
        id: RequestId,
        view: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
    },
    /// Request: an item of a tree view with what `resolveTreeItem` adds to
    /// it. Answered by [`RuntimeMessage::TreeItems`], with none when it is
    /// gone.
    ResolveTreeItem {
        id: RequestId,
        view: String,
        item: String,
    },
    /// Request: the person picked an item of a tree view: run its own
    /// command, or `command` of its menu with the item, and the `selected`
    /// ones, as arguments. Answered by [`RuntimeMessage::CommandExecuted`].
    ExecuteTreeItem {
        id: RequestId,
        view: String,
        item: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        selected: Vec<String>,
    },
    /// Request: the person picked a status bar item: run its command.
    /// Answered by [`RuntimeMessage::CommandExecuted`].
    ExecuteStatusItem { id: RequestId, key: String },
    /// Notification: the person wants the task of this progress to end.
    CancelProgress { key: String },
    /// Request: the person wants to see a view the extension draws itself
    /// (`registerWebviewViewProvider`): its webview is made if it is not
    /// there, and revealed. Answered by [`RuntimeMessage::CommandExecuted`].
    ResolveWebviewView { id: RequestId, view: String },
    /// Notification: a webview's document sent a message, as JSON.
    WebviewMessage { key: String, message: String },
    /// Notification: whether the person sees a webview, and works in it.
    WebviewState {
        key: String,
        visible: bool,
        active: bool,
    },
    /// Notification: the person closed a webview.
    CloseWebview { key: String },
    /// Notification: the person wants to see the tests under `test`, or the
    /// first ones: the extension looks for them, if it did not yet.
    ResolveTests {
        controller: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        test: Option<String>,
    },
    /// Notification: the person wants the tests looked for again.
    RefreshTests { controller: String },
    /// Notification: run tests with a profile; without `include`, all. What
    /// happens is told by [`RuntimeMessage::TestRun`] with the key `run`,
    /// until its end.
    RunTests {
        controller: String,
        run: String,
        profile: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exclude: Vec<String>,
    },
    /// Notification: the person wants a run to end.
    CancelTestRun { controller: String, run: String },
    /// Notification: what the person did to a tree view.
    TreeEvent { view: String, event: WireTreeEvent },
    /// Notification: the documents shown by the editor's visible text
    /// editors, in order (the first is the active one's group leader; the
    /// active editor itself is `ActiveEditor`).
    VisibleEditors { uris: Vec<String> },
    /// Notification: the editor's tab groups, replacing the previous ones.
    Tabs { groups: Vec<WireTabGroup> },
    /// Notification: files were created, deleted or renamed in the editor
    /// (`workspace.onDidCreateFiles`, ...).
    FilesChanged {
        operation: WireFileOperationKind,
        files: Vec<WireFileChange>,
    },
    /// Request: files are about to be created, deleted or renamed
    /// (`workspace.onWillCreateFiles`, ...). Listeners may hand back a
    /// workspace edit (`waitUntil`). Answered by
    /// [`RuntimeMessage::WillFilesEdit`].
    WillChangeFiles {
        id: RequestId,
        operation: WireFileOperationKind,
        files: Vec<WireFileChange>,
    },
    /// Request: a document is about to be saved
    /// (`workspace.onWillSaveTextDocument`); listeners may hand back edits
    /// to apply first. `reason` is `TextDocumentSaveReason`'s number
    /// (Manual = 1, AfterDelay = 2, FocusOut = 3). Answered by
    /// [`RuntimeMessage::WillSaveEdits`].
    WillSave {
        id: RequestId,
        uri: String,
        reason: u8,
    },
    /// Request: a language feature from provider `provider_id` (references,
    /// symbols, folding, rename, signature help, code lenses, inlay hints,
    /// colors, semantic tokens, call and type hierarchies, ...). `uri` is the
    /// document it applies to, when it is about one. Answered by
    /// [`RuntimeMessage::Provided`].
    Provide {
        id: RequestId,
        provider_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
        request: WireFeatureRequest,
    },
    /// Request: formatting edits for a whole document from provider
    /// `provider_id`. Answered by [`RuntimeMessage::FormattingEdits`].
    ProvideFormatting {
        id: RequestId,
        provider_id: u64,
        uri: String,
        tab_size: u32,
        insert_spaces: bool,
    },
}

/// Which language feature a provider offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireProviderKind {
    Completion,
    Hover,
    Definition,
    Formatting,
    RangeFormatting,
    CodeActions,
    Declaration,
    Implementation,
    TypeDefinition,
    References,
    DocumentHighlight,
    DocumentSymbol,
    WorkspaceSymbol,
    FoldingRange,
    SelectionRange,
    DocumentLink,
    Rename,
    SignatureHelp,
    OnTypeFormatting,
    CodeLens,
    InlayHints,
    InlineCompletion,
    InlineValues,
    LinkedEditingRange,
    Color,
    SemanticTokens,
    SemanticTokensRange,
    CallHierarchy,
    TypeHierarchy,
    TextContent,
}

/// A `DocumentFilter` on the wire.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

/// A `Diagnostic` on the wire. `severity` and `tags` use VS Code's numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDiagnostic {
    pub range: WireRange,
    pub message: String,
    #[serde(default)]
    pub severity: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<u8>,
}

/// Plain or Markdown text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMarkup {
    pub value: String,
    #[serde(default)]
    pub markdown: bool,
}

/// A webview's properties, without its document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireWebview {
    pub view_type: String,
    #[serde(default)]
    pub title: String,
    /// The view it fills; absent for a panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(default)]
    pub scripts: bool,
    #[serde(default)]
    pub forms: bool,
    /// The commands its `command:` links may run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_uris: Option<Vec<String>>,
    /// They may run any.
    #[serde(default)]
    pub all_command_uris: bool,
    /// Paths of the folders it may load files from.
    #[serde(default)]
    pub roots: Vec<String>,
}

/// What a [`RuntimeMessage::WebviewText`] is a part of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebviewText {
    /// The webview's document.
    Html,
    /// A message to it: JSON.
    Message,
}

/// What a word is in a language: a JavaScript regular expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireWordPattern {
    pub language: String,
    pub pattern: String,
    #[serde(default)]
    pub flags: String,
}

/// A `TestController`, without its tests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTestController {
    pub label: String,
    /// It can look for its tests again.
    #[serde(default)]
    pub refreshes: bool,
    /// It looks for its tests when it is asked to.
    #[serde(default)]
    pub resolves: bool,
    #[serde(default)]
    pub profiles: Vec<WireTestProfile>,
}

/// A `TestRunProfile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTestProfile {
    pub key: String,
    pub label: String,
    /// `run`, `debug` or `coverage`.
    pub kind: String,
    #[serde(default)]
    pub default: bool,
    /// It runs the tests with this tag only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default)]
    pub continuous: bool,
}

/// A `TestItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTest {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<WireRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub busy: bool,
    /// Its children are looked for when [`HostMessage::ResolveTests`] asks.
    #[serde(default)]
    pub resolves: bool,
}

/// A `TestMessage`: why a test failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTestMessage {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<WireRange>,
}

/// What happens in a test run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireTestEvent {
    Begin {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// The first of a test's messages, when they do not fit with its state.
    Messages {
        test: String,
        messages: Vec<WireTestMessage>,
    },
    State {
        test: String,
        /// `queued`, `running`, `passed`, `failed`, `errored` or `skipped`.
        state: String,
        /// In milliseconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration: Option<f64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        messages: Vec<WireTestMessage>,
    },
    Output {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        test: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<WireRange>,
    },
    End,
}

/// A `StatusBarItem` that is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WireStatusItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<WireMarkup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<WireDecorationColor>,
    /// The id of a theme color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default)]
    pub left: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<f64>,
}

/// The progress of a task (`window.withProgress`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireProgress {
    Begin {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// `window`, `notification` or `source_control`.
        location: String,
        /// The view it is over, in place of `location`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
        #[serde(default)]
        cancellable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percentage: Option<f64>,
    },
    Report {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percentage: Option<f64>,
    },
    End,
}

/// A tree view's own properties (`TreeView.title`...).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTreeView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<WireViewBadge>,
    #[serde(default)]
    pub can_select_many: bool,
    #[serde(default)]
    pub show_collapse_all: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireViewBadge {
    pub value: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
}

/// A `TreeItem`. `collapsible` is `TreeItemCollapsibleState`'s number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTreeItem {
    pub handle: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<WireMarkup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<WireTreeIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(default)]
    pub collapsible: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
}

/// A `ThemeIcon` and its color, or an image's URIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WireTreeIcon {
    Theme {
        theme: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    Image {
        light: String,
        dark: String,
    },
}

/// What the person does to a tree view; items are named by their handle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireTreeEvent {
    Expanded { item: String },
    Collapsed { item: String },
    Selected { items: Vec<String> },
    Visible { visible: bool },
    Checked { item: String, checked: bool },
}

/// A color of a decoration: CSS as the extension wrote it (`red`,
/// `rgba(255, 0, 0, 0.3)`), or the id of one of the theme's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireDecorationColor {
    Css(String),
    Theme(String),
}

/// A `ThemableDecorationAttachmentRenderOptions`: what is drawn before or
/// after a decorated range. Strings are CSS values, but for the text and the
/// icon's URI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDecorationAttachment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_decoration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<String>,
}

/// A `ThemableDecorationRenderOptions`. Strings are CSS values, but for the
/// icon's URI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDecorationAppearance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview_ruler_color: Option<WireDecorationColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_radius: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_spacing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_decoration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gutter_icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gutter_icon_size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<WireDecorationAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<WireDecorationAttachment>,
}

/// A `DecorationRenderOptions`: `range_behavior` and `overview_ruler_lane`
/// use VS Code's numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDecorationStyle {
    #[serde(default)]
    pub whole_line: bool,
    #[serde(default)]
    pub range_behavior: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview_ruler_lane: Option<u8>,
    #[serde(flatten)]
    pub appearance: WireDecorationAppearance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<WireDecorationAppearance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<WireDecorationAppearance>,
}

/// What one range draws before and after itself, over what its type says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDecorationAttachments {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<WireDecorationAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<WireDecorationAttachment>,
}

/// A `DecorationOptions`, or a plain range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDecoration {
    pub range: WireRange,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hover: Vec<WireMarkup>,
    #[serde(flatten)]
    pub attachments: WireDecorationAttachments,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<WireDecorationAttachments>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<WireDecorationAttachments>,
}

/// A `CompletionItem` on the wire.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireCompletionItem {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<WireMarkup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insert_text: Option<String>,
    /// `insert_text` (and the text of `text_edit`) is a `SnippetString`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub insert_snippet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_edit: Option<WireTextEdit>,
    /// `additionalTextEdits`: applied with the item (auto-imports).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_edits: Vec<WireTextEdit>,
    /// Set when the provider can complete the item later
    /// (`resolveCompletionItem`): [`HostMessage::ResolveCompletion`] takes it
    /// back. Valid for a while, not forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolve_token: Option<u64>,
}

/// A `Hover` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireHover {
    pub contents: Vec<WireMarkup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<WireRange>,
}

/// A `CodeAction` on the wire. `edit` is a full workspace edit; `command`
/// is run by the editor after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireCodeAction {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<WireWorkspaceEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<WireCommand>,
    #[serde(default)]
    pub is_preferred: bool,
}

/// A `Command` reference on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireCommand {
    pub command: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<serde_json::Value>,
}

/// A `Location` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireLocation {
    pub uri: String,
    pub range: WireRange,
}

/// What a file operation did (or will do) to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireFileOperationKind {
    Create,
    Delete,
    Rename,
}

/// One file of a file operation: `old_uri` is set for a rename only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireFileChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_uri: Option<String>,
    pub uri: String,
}

/// One tab of an editor group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTab {
    pub label: String,
    /// The document a text tab shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub preview: bool,
}

/// A group of tabs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTabGroup {
    #[serde(default)]
    pub active: bool,
    pub tabs: Vec<WireTab>,
}

/// An item of `showQuickPick`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireQuickPickItem {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub picked: bool,
    /// A separator line, not a choice.
    #[serde(default)]
    pub separator: bool,
}

/// A file filter of the open dialog: `Images` → `png`, `jpg`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDialogFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Something the extension asks of the user or the desktop. Answered by
/// [`HostMessage::AskAnswer`] with the same `ask_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireAsk {
    /// `showQuickPick` / `createQuickPick().show()`. Answered by
    /// [`WireAnswer::Choices`].
    QuickPick {
        items: Vec<WireQuickPickItem>,
        #[serde(default)]
        can_pick_many: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
    /// `showOpenDialog`. Answered by [`WireAnswer::Uris`].
    OpenDialog {
        #[serde(default)]
        can_select_files: bool,
        #[serde(default)]
        can_select_folders: bool,
        #[serde(default)]
        can_select_many: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_uri: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open_label: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        filters: Vec<WireDialogFilter>,
    },
    /// `showSaveDialog`. Answered by [`WireAnswer::Uris`] (zero or one).
    SaveDialog {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_uri: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_label: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        filters: Vec<WireDialogFilter>,
    },
    /// `showTextDocument`. Answered by [`WireAnswer::Done`].
    ShowDocument {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selection: Option<WireRange>,
        #[serde(default)]
        preserve_focus: bool,
        #[serde(default)]
        preview: bool,
    },
    /// `TextEditor.selection = ...`. Answered by [`WireAnswer::Done`].
    Select {
        uri: String,
        selections: Vec<WireSelection>,
    },
    /// `env.openExternal`. Answered by [`WireAnswer::Done`].
    OpenExternal { uri: String },
    /// `showInputBox`, `createInputBox().show()`. Answered by
    /// [`WireAnswer::Text`] (`None` when dismissed).
    InputBox {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default)]
        password: bool,
        /// What was wrong with the previous answer, shown with the question
        /// asked again (`validateInput`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        validation_message: Option<String>,
    },
    /// `showInformationMessage(message, ...items)` and the like, when there
    /// are items to choose from or the message is modal. Answered by
    /// [`WireAnswer::Choices`] (the one item chosen, or none).
    Message {
        severity: WireMessageSeverity,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default)]
        modal: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        items: Vec<String>,
    },
    /// `env.clipboard.readText`. Answered by [`WireAnswer::Text`].
    ClipboardRead,
    /// `env.clipboard.writeText`. Answered by [`WireAnswer::Done`].
    ClipboardWrite { text: String },
    /// `workspace.save` (one document), `workspace.saveAll` (`uri` absent).
    /// Answered by [`WireAnswer::Done`].
    SaveDocuments {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
        #[serde(default)]
        include_untitled: bool,
    },
    /// `workspace.saveAs`. Answered by [`WireAnswer::Uris`] (zero or one).
    SaveDocumentAs { uri: String },
    /// `workspace.updateWorkspaceFolders`. Answered by [`WireAnswer::Done`].
    UpdateWorkspaceFolders {
        start: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_count: Option<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add: Vec<WireFolderToAdd>,
    },
    /// `languages.setTextDocumentLanguage`. Answered by [`WireAnswer::Done`].
    SetLanguage { uri: String, language_id: String },
    /// `commands.executeCommand` of a command the extension did not
    /// register. Answered by [`WireAnswer::Text`]: the JSON of the result, or
    /// none when there is no such command; or by [`WireAnswer::Failed`].
    ExecuteCommand {
        command: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arguments: Vec<serde_json::Value>,
    },
    /// `commands.getCommands`. Answered by [`WireAnswer::Commands`].
    Commands,
    /// `debug.startDebugging`. Answered by [`WireAnswer::Done`].
    StartDebugging {
        configuration: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        /// The id of the session this one belongs to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        #[serde(default)]
        no_debug: bool,
    },
}

/// A folder `updateWorkspaceFolders` adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireFolderToAdd {
    pub uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A debug session that waits for its client, on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDebugSession {
    /// `DebugSession.id`.
    pub id: String,
    pub port: u16,
    /// What the extension made of the configuration.
    pub configuration: serde_json::Value,
}

/// How serious a [`WireAsk::Message`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireMessageSeverity {
    Information,
    Warning,
    Error,
}

/// The answer to a [`WireAsk`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireAnswer {
    /// The indices of the chosen quick pick items; none when dismissed.
    Choices { indices: Vec<usize> },
    /// The chosen files; none when dismissed.
    Uris { uris: Vec<String> },
    /// Whether it was done.
    Done { done: bool },
    /// What the person typed, or read from the clipboard; none when dismissed.
    Text {
        #[serde(default)]
        text: Option<String>,
    },
    /// The ids of the commands there are.
    Commands { commands: Vec<String> },
    /// The command failed.
    Failed { message: String },
}

/// What a provider declared besides its selector when it registered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireProviderOptions {
    /// Signature help: characters that re-trigger it while it is shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retrigger_characters: Vec<String>,
    /// On-type formatting: characters after the first that also trigger it
    /// (the first is `trigger_characters[0]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_trigger_characters: Vec<String>,
    /// Semantic tokens: what the numbers in the answers mean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend: Option<WireSemanticLegend>,
    /// Rename: the provider can say what is renamable (`prepareRename`).
    #[serde(default)]
    pub prepare_rename: bool,
}

impl WireProviderOptions {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// `SemanticTokensLegend`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSemanticLegend {
    pub token_types: Vec<String>,
    pub token_modifiers: Vec<String>,
}

/// What the host asks of a provider registered for one feature. Positions
/// are UTF-16, as everywhere on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "feature", rename_all = "snake_case")]
pub enum WireFeatureRequest {
    Declaration {
        position: WirePosition,
    },
    Implementation {
        position: WirePosition,
    },
    TypeDefinition {
        position: WirePosition,
    },
    References {
        position: WirePosition,
        #[serde(default)]
        include_declaration: bool,
    },
    DocumentHighlights {
        position: WirePosition,
    },
    DocumentSymbols,
    WorkspaceSymbols {
        query: String,
    },
    FoldingRanges,
    /// One chain of ranges (innermost first) per position.
    SelectionRanges {
        positions: Vec<WirePosition>,
    },
    DocumentLinks,
    PrepareRename {
        position: WirePosition,
    },
    Rename {
        position: WirePosition,
        new_name: String,
    },
    SignatureHelp {
        position: WirePosition,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trigger_character: Option<String>,
        #[serde(default)]
        is_retrigger: bool,
    },
    OnTypeFormatting {
        position: WirePosition,
        character: String,
        tab_size: u32,
        insert_spaces: bool,
    },
    CodeLenses,
    InlayHints {
        range: WireRange,
    },
    /// `automatic` is `InlineCompletionTriggerKind.Automatic`.
    InlineCompletions {
        position: WirePosition,
        #[serde(default)]
        automatic: bool,
    },
    InlineValues {
        range: WireRange,
        frame_id: i64,
        stopped_location: WireRange,
    },
    LinkedEditingRanges {
        position: WirePosition,
    },
    DocumentColors,
    ColorPresentations {
        color: WireColor,
        range: WireRange,
    },
    SemanticTokens,
    SemanticTokensRange {
        range: WireRange,
    },
    PrepareCallHierarchy {
        position: WirePosition,
    },
    IncomingCalls {
        item: WireHierarchyItem,
    },
    OutgoingCalls {
        item: WireHierarchyItem,
    },
    PrepareTypeHierarchy {
        position: WirePosition,
    },
    Supertypes {
        item: WireHierarchyItem,
    },
    Subtypes {
        item: WireHierarchyItem,
    },
    /// The text of the virtual document `uri` (`TextDocumentContentProvider`).
    TextContent,
}

/// What a provider answered. The variant matches the request's feature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "feature", rename_all = "snake_case")]
pub enum WireFeatureResult {
    Locations {
        locations: Vec<WireLocation>,
    },
    DocumentHighlights {
        highlights: Vec<WireDocumentHighlight>,
    },
    DocumentSymbols {
        symbols: Vec<WireDocumentSymbol>,
    },
    WorkspaceSymbols {
        symbols: Vec<WireWorkspaceSymbol>,
    },
    FoldingRanges {
        ranges: Vec<WireFoldingRange>,
    },
    SelectionRanges {
        chains: Vec<Vec<WireRange>>,
    },
    DocumentLinks {
        links: Vec<WireDocumentLink>,
    },
    PrepareRename {
        #[serde(default)]
        rename: Option<WirePrepareRename>,
    },
    Rename {
        #[serde(default)]
        edit: Option<WireWorkspaceEdit>,
    },
    SignatureHelp {
        #[serde(default)]
        help: Option<WireSignatureHelp>,
    },
    Edits {
        edits: Vec<WireTextEdit>,
    },
    CodeLenses {
        lenses: Vec<WireCodeLens>,
    },
    InlayHints {
        hints: Vec<WireInlayHint>,
    },
    InlineCompletions {
        items: Vec<WireInlineCompletion>,
    },
    InlineValues {
        values: Vec<WireInlineValue>,
    },
    LinkedEditingRanges {
        #[serde(default)]
        ranges: Option<WireLinkedEditingRanges>,
    },
    DocumentColors {
        colors: Vec<WireColorInformation>,
    },
    ColorPresentations {
        presentations: Vec<WireColorPresentation>,
    },
    SemanticTokens {
        #[serde(default)]
        tokens: Option<WireSemanticTokens>,
    },
    HierarchyItems {
        items: Vec<WireHierarchyItem>,
    },
    IncomingCalls {
        calls: Vec<WireIncomingCall>,
    },
    OutgoingCalls {
        calls: Vec<WireOutgoingCall>,
    },
    TextContent {
        #[serde(default)]
        text: Option<String>,
    },
}

/// `DocumentHighlight`: `kind` is Text = 0, Read = 1, Write = 2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDocumentHighlight {
    pub range: WireRange,
    #[serde(default)]
    pub kind: u8,
}

/// `DocumentSymbol` (a `SymbolInformation` arrives as a childless one).
/// `kind` is `SymbolKind`'s number, `tags` are `SymbolTag`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDocumentSymbol {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub kind: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<u8>,
    pub range: WireRange,
    pub selection_range: WireRange,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<WireDocumentSymbol>,
}

/// `SymbolInformation` / `WorkspaceSymbol`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireWorkspaceSymbol {
    pub name: String,
    pub kind: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
    pub location: WireLocation,
}

/// `FoldingRange`: `kind` is Comment = 1, Imports = 2, Region = 3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireFoldingRange {
    pub start: u32,
    pub end: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<u8>,
}

/// `DocumentLink`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDocumentLink {
    pub range: WireRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
}

/// What `prepareRename` found renamable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WirePrepareRename {
    pub range: WireRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// A parameter label: its text, or where it sits in the signature's label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WireParameterLabel {
    Text(String),
    Offsets([u32; 2]),
}

/// `ParameterInformation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireParameter {
    pub label: WireParameterLabel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<WireMarkup>,
}

/// `SignatureInformation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSignature {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<WireMarkup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<WireParameter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_parameter: Option<u32>,
}

/// `SignatureHelp`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSignatureHelp {
    pub signatures: Vec<WireSignature>,
    #[serde(default)]
    pub active_signature: u32,
    #[serde(default)]
    pub active_parameter: u32,
}

/// `CodeLens`. A lens whose command the provider resolves lazily arrives
/// resolved: the runtime asks the provider before answering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireCodeLens {
    pub range: WireRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<WireCommand>,
}

/// `InlayHint`: a label made of parts arrives joined. `kind` is Type = 1,
/// Parameter = 2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireInlayHint {
    pub position: WirePosition,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<WireMarkup>,
    #[serde(default)]
    pub padding_left: bool,
    #[serde(default)]
    pub padding_right: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_edits: Vec<WireTextEdit>,
}

/// `InlineCompletionItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireInlineCompletion {
    pub insert_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<WireRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<WireCommand>,
}

/// `InlineValue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireInlineValue {
    Text {
        range: WireRange,
        text: String,
    },
    VariableLookup {
        range: WireRange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variable_name: Option<String>,
        #[serde(default)]
        case_sensitive: bool,
    },
    EvaluatableExpression {
        range: WireRange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expression: Option<String>,
    },
}

/// `LinkedEditingRanges`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireLinkedEditingRanges {
    pub ranges: Vec<WireRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_pattern: Option<String>,
}

/// `Color`: components from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WireColor {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

/// `ColorInformation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireColorInformation {
    pub range: WireRange,
    pub color: WireColor,
}

/// `ColorPresentation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireColorPresentation {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_edit: Option<WireTextEdit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_text_edits: Vec<WireTextEdit>,
}

/// `SemanticTokens`: the encoded `data` of the LSP (five numbers per token),
/// read with the provider's legend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSemanticTokens {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_id: Option<String>,
    pub data: Vec<u32>,
}

/// A `CallHierarchyItem` or `TypeHierarchyItem`. `handle` names the
/// provider's own object: the host hands the item back to ask for its
/// calls, supertypes or subtypes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireHierarchyItem {
    pub handle: u64,
    pub name: String,
    pub kind: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub uri: String,
    pub range: WireRange,
    pub selection_range: WireRange,
}

/// `CallHierarchyIncomingCall`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireIncomingCall {
    pub from: WireHierarchyItem,
    pub from_ranges: Vec<WireRange>,
}

/// `CallHierarchyOutgoingCall`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireOutgoingCall {
    pub to: WireHierarchyItem,
    pub from_ranges: Vec<WireRange>,
}

/// A workspace folder on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireFolder {
    pub uri: String,
    pub name: String,
    pub index: usize,
}

/// `Position` on the wire: zero-based line, UTF-16 column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WirePosition {
    pub line: u32,
    pub character: u32,
}

/// `Range` on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireRange {
    pub start: WirePosition,
    pub end: WirePosition,
}

/// `Selection` on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSelection {
    pub anchor: WirePosition,
    pub active: WirePosition,
}

/// `TextEditorSelectionChangeKind` on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireSelectionChangeKind {
    Keyboard,
    Mouse,
    Command,
}

/// One applied change of a document, as in `TextDocumentContentChangeEvent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireChange {
    pub range: WireRange,
    pub range_offset: u32,
    pub range_length: u32,
    pub text: String,
}

/// `TextEdit` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTextEdit {
    pub range: WireRange,
    pub new_text: String,
}

/// The edits of one document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDocumentEdits {
    pub uri: String,
    pub edits: Vec<WireTextEdit>,
}

/// A file operation of a `WorkspaceEdit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireFileOperation {
    Create {
        uri: String,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        ignore_if_exists: bool,
        /// The text of the new file; empty without it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contents: Option<String>,
    },
    Delete {
        uri: String,
        #[serde(default)]
        recursive: bool,
        #[serde(default)]
        ignore_if_not_exists: bool,
    },
    Rename {
        old_uri: String,
        new_uri: String,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        ignore_if_exists: bool,
    },
}

/// `WorkspaceEdit` on the wire.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireWorkspaceEdit {
    #[serde(default)]
    pub text_edits: Vec<WireDocumentEdits>,
    #[serde(default)]
    pub file_operations: Vec<WireFileOperation>,
}

/// Messages sent from the extension runtime to the editor host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeMessage {
    /// Response to [`HostMessage::Activate`]: `activate()` returned (or
    /// resolved).
    Activated { id: RequestId },
    /// Response to [`HostMessage::ExecuteCommand`]: the callback returned
    /// (or its promise resolved). `result` is what it returned, when that
    /// is JSON data and not too long.
    CommandExecuted {
        id: RequestId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
    },
    /// Error response to request `id`, or — with no id — an error not tied
    /// to any request (e.g. an unparseable line).
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<RequestId>,
        message: String,
    },
    /// Notification: the extension called `vscode.commands.registerCommand`.
    RegisterCommand { command: String },
    /// Notification: the extension ran `setContext`. Without `value` the key
    /// is not set any more.
    SetContext {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<serde_json::Value>,
    },
    /// Notification: the extension called
    /// `vscode.window.showInformationMessage`.
    ShowInformationMessage { message: String },
    /// Notification: the extension wrote to an output channel
    /// (`window.createOutputChannel`).
    AppendOutput { channel: String, text: String },
    /// Notification: the extension called `vscode.window.showWarningMessage`.
    ShowWarningMessage { message: String },
    /// Notification: the extension called `vscode.window.showErrorMessage`.
    ShowErrorMessage { message: String },
    /// Notification: the extension called `vscode.workspace.applyEdit`. The
    /// host answers with [`HostMessage::EditResult`] for the same
    /// `edit_id` — a notification, not a response, since the extension
    /// keeps running meanwhile.
    ApplyEdit {
        edit_id: u64,
        edit: WireWorkspaceEdit,
    },
    /// Notification: `DiagnosticCollection.set(uri, diagnostics)` (an
    /// empty list clears that document).
    SetDiagnostics {
        collection: String,
        uri: String,
        diagnostics: Vec<WireDiagnostic>,
    },
    /// Notification: `DiagnosticCollection.delete(uri)`, or `clear()` and
    /// `dispose()` when `uri` is absent.
    ClearDiagnostics {
        collection: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    /// Notification: `window.createTextEditorDecorationType(style)`. `key`
    /// names the type in the two messages below.
    CreateDecorationType {
        key: String,
        style: Box<WireDecorationStyle>,
    },
    /// Notification: `TextEditorDecorationType.dispose()`: the type is gone,
    /// and so is every range that had it.
    RemoveDecorationType { key: String },
    /// Notification: `TextEditor.setDecorations(type, ranges)`: the ranges
    /// of document `uri` that have type `key` are exactly these. Closing the
    /// document forgets them, without a message.
    SetDecorations {
        key: String,
        uri: String,
        decorations: Vec<WireDecoration>,
    },
    /// Notification: `languages.setLanguageConfiguration`, in the form of a
    /// `language-configuration.json` file; without `configuration`, it was
    /// disposed. `key` names the registration.
    SetLanguageConfiguration {
        key: String,
        language: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        configuration: Option<serde_json::Value>,
    },
    /// Notification: a webview as it is now; without `webview`, it is
    /// closed.
    SetWebview {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        webview: Option<WireWebview>,
    },
    /// Notification: a part of a webview's document or of a message to it:
    /// either may be longer than a line may be.
    WebviewText {
        key: String,
        what: WebviewText,
        text: String,
        /// The text is whole with this part.
        last: bool,
    },
    /// Notification: the extension wants a webview seen.
    RevealWebview {
        key: String,
        #[serde(default)]
        preserve_focus: bool,
    },
    /// Notification: a test controller as it is now; without `state`, it is
    /// gone, and its tests with it.
    SetTestController {
        controller: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<WireTestController>,
    },
    /// Notification: tests that are new or changed, each after its parent,
    /// and the keys of those that are gone.
    ChangeTests {
        controller: String,
        tests: Vec<WireTest>,
        #[serde(default)]
        removed: Vec<String>,
    },
    /// Notification: what happens in a test run, the editor's or one the
    /// extension started.
    TestRun {
        controller: String,
        run: String,
        event: WireTestEvent,
    },
    /// Notification: the results of these tests, or of all, are of another
    /// time (`invalidateTestResults`).
    OutdateTests {
        controller: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tests: Option<Vec<String>>,
    },
    /// Notification: a status bar item as it is now; without `item`, it is
    /// not shown any more.
    SetStatusItem {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<WireStatusItem>,
    },
    /// Notification: `window.withProgress`.
    Progress { key: String, progress: WireProgress },
    /// Notification: the extension has a tree view (`window.createTreeView`,
    /// `registerTreeDataProvider`), or changed its properties.
    UpdateTreeView { view: String, state: WireTreeView },
    /// Notification: the tree view was disposed.
    RemoveTreeView { view: String },
    /// Notification: `onDidChangeTreeData`: these items changed, and their
    /// children may have; without `items`, the whole tree.
    TreeChanged {
        view: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        items: Option<Vec<WireTreeItem>>,
    },
    /// Notification: `TreeView.reveal`, with the items from the root to the
    /// one to show.
    RevealTreeItem {
        view: String,
        path: Vec<WireTreeItem>,
        select: bool,
        focus: bool,
        expand: u32,
    },
    /// Response to [`HostMessage::TreeChildren`] and
    /// [`HostMessage::ResolveTreeItem`].
    TreeItems {
        id: RequestId,
        items: Vec<WireTreeItem>,
    },
    /// Notification: the extension registered a provider. `trigger_characters`
    /// are for completion providers.
    RegisterProvider {
        provider_id: u64,
        kind: WireProviderKind,
        selector: Vec<WireSelector>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        trigger_characters: Vec<String>,
        /// What else the provider declared when it registered.
        #[serde(default, skip_serializing_if = "WireProviderOptions::is_empty")]
        options: WireProviderOptions,
    },
    /// Notification: what provider `provider_id` answers has changed
    /// (`onDidChangeCodeLenses`, `onDidChangeInlayHints`,
    /// `onDidChangeSemanticTokens`, `onDidChangeFoldingRanges`,
    /// `onDidChange` of a content provider...): ask it again. `uri` names
    /// the one virtual document that changed, for a content provider.
    ProviderChanged {
        provider_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    /// Notification: the extension disposed a provider.
    UnregisterProvider { provider_id: u64 },
    /// Notification: the extension asks the user or the desktop something
    /// (a quick pick, a dialog, to show a document, to open a link). The
    /// host answers with [`HostMessage::AskAnswer`] for the same `ask_id`;
    /// the extension keeps running meanwhile.
    Ask { ask_id: u64, ask: WireAsk },
    /// Response to [`HostMessage::WillChangeFiles`]: the edit listeners
    /// asked for, if any.
    WillFilesEdit {
        id: RequestId,
        #[serde(default)]
        edit: Option<WireWorkspaceEdit>,
    },
    /// Response to [`HostMessage::WillSave`]: edits to apply before saving.
    WillSaveEdits {
        id: RequestId,
        edits: Vec<WireTextEdit>,
    },
    /// Response to [`HostMessage::Provide`].
    Provided {
        id: RequestId,
        result: WireFeatureResult,
    },
    /// Response to [`HostMessage::ProvideCompletion`].
    Completions {
        id: RequestId,
        items: Vec<WireCompletionItem>,
        #[serde(default)]
        is_incomplete: bool,
    },
    /// Response to [`HostMessage::ResolveCompletion`]: the completed item, or
    /// `None` when the token is no longer known.
    CompletionResolved {
        id: RequestId,
        #[serde(default)]
        item: Option<WireCompletionItem>,
    },
    /// Response to [`HostMessage::ProvideHover`]: `None` is "nothing to
    /// show".
    HoverResult {
        id: RequestId,
        #[serde(default)]
        hover: Option<WireHover>,
    },
    /// Response to [`HostMessage::ProvideDefinition`].
    Definitions {
        id: RequestId,
        locations: Vec<WireLocation>,
    },
    /// Response to [`HostMessage::ProvideCodeActions`].
    CodeActions {
        id: RequestId,
        actions: Vec<WireCodeAction>,
    },
    /// Response to [`HostMessage::ProvideFormatting`] and
    /// [`HostMessage::ProvideRangeFormatting`].
    FormattingEdits {
        id: RequestId,
        edits: Vec<WireTextEdit>,
    },
    /// Response to [`HostMessage::StartDebugSession`]: where the session is,
    /// or none when the person or the extension gave up.
    DebugSession {
        id: RequestId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<WireDebugSession>,
    },
    /// Response to [`HostMessage::ProvideDebugConfigurations`].
    DebugConfigurations {
        id: RequestId,
        configurations: Vec<serde_json::Value>,
    },
}

impl RuntimeMessage {
    /// The request this message answers, if it is a response.
    pub fn response_to(&self) -> Option<RequestId> {
        match self {
            RuntimeMessage::Activated { id }
            | RuntimeMessage::CommandExecuted { id, .. }
            | RuntimeMessage::Completions { id, .. }
            | RuntimeMessage::CompletionResolved { id, .. }
            | RuntimeMessage::HoverResult { id, .. }
            | RuntimeMessage::Definitions { id, .. }
            | RuntimeMessage::CodeActions { id, .. }
            | RuntimeMessage::Provided { id, .. }
            | RuntimeMessage::WillFilesEdit { id, .. }
            | RuntimeMessage::WillSaveEdits { id, .. }
            | RuntimeMessage::TreeItems { id, .. }
            | RuntimeMessage::DebugSession { id, .. }
            | RuntimeMessage::DebugConfigurations { id, .. }
            | RuntimeMessage::FormattingEdits { id, .. } => Some(*id),
            RuntimeMessage::Error { id, .. } => *id,
            RuntimeMessage::RegisterCommand { .. }
            | RuntimeMessage::SetContext { .. }
            | RuntimeMessage::ShowInformationMessage { .. }
            | RuntimeMessage::AppendOutput { .. }
            | RuntimeMessage::ShowWarningMessage { .. }
            | RuntimeMessage::ShowErrorMessage { .. }
            | RuntimeMessage::ApplyEdit { .. }
            | RuntimeMessage::SetDiagnostics { .. }
            | RuntimeMessage::ClearDiagnostics { .. }
            | RuntimeMessage::CreateDecorationType { .. }
            | RuntimeMessage::RemoveDecorationType { .. }
            | RuntimeMessage::SetDecorations { .. }
            | RuntimeMessage::SetLanguageConfiguration { .. }
            | RuntimeMessage::SetWebview { .. }
            | RuntimeMessage::WebviewText { .. }
            | RuntimeMessage::RevealWebview { .. }
            | RuntimeMessage::SetTestController { .. }
            | RuntimeMessage::ChangeTests { .. }
            | RuntimeMessage::TestRun { .. }
            | RuntimeMessage::OutdateTests { .. }
            | RuntimeMessage::SetStatusItem { .. }
            | RuntimeMessage::Progress { .. }
            | RuntimeMessage::UpdateTreeView { .. }
            | RuntimeMessage::RemoveTreeView { .. }
            | RuntimeMessage::TreeChanged { .. }
            | RuntimeMessage::RevealTreeItem { .. }
            | RuntimeMessage::RegisterProvider { .. }
            | RuntimeMessage::Ask { .. }
            | RuntimeMessage::ProviderChanged { .. }
            | RuntimeMessage::UnregisterProvider { .. } => None,
        }
    }
}

/// Largest JSON line [`jsonl::read_message`] accepts by default (1 MiB):
/// today's messages are well under a kilobyte. A longer line is skipped
/// without being stored, so a runtime cannot exhaust the host's memory
/// with one endless line.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

/// Minimal newline-delimited JSON helpers shared by both ends of the
/// transport. A real `Transport` trait (Unix socket / Named Pipe) comes
/// later (see docs/PLAN.md §21); this is the M0 stdin/stdout POC.
pub mod jsonl {
    use super::*;
    use std::io::{self, BufRead, Write};

    pub fn write_message<W: Write, T: Serialize>(mut writer: W, message: &T) -> io::Result<()> {
        let json = serde_json::to_string(message)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        writer.write_all(json.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()
    }

    /// Reads the next non-empty line and deserializes it. Returns `Ok(None)`
    /// on a clean EOF (the peer closed the stream). A line longer than
    /// [`MAX_MESSAGE_BYTES`] fails with [`io::ErrorKind::InvalidData`].
    pub fn read_message<R: BufRead, T: for<'de> Deserialize<'de>>(
        reader: &mut R,
    ) -> io::Result<Option<T>> {
        read_message_with_limit(reader, MAX_MESSAGE_BYTES)
    }

    /// Like [`read_message`], with lines limited to `max_bytes` (newline
    /// excluded). A longer line is consumed up to its newline without being
    /// stored and reported as [`io::ErrorKind::InvalidData`]: the next call
    /// reads the line after it.
    pub fn read_message_with_limit<R: BufRead, T: for<'de> Deserialize<'de>>(
        reader: &mut R,
        max_bytes: usize,
    ) -> io::Result<Option<T>> {
        read_message_recovering(reader, max_bytes, |_, _| None)
    }

    /// Like [`read_message_with_limit`], but a line that is valid JSON and
    /// not a valid `T` is first offered to `recover` with the parsed JSON
    /// and the decoding error: it may turn it into a message (an error
    /// response to the request the line names, say). Only when it returns
    /// `None` is the line reported as [`io::ErrorKind::InvalidData`].
    pub fn read_message_recovering<R: BufRead, T: for<'de> Deserialize<'de>>(
        reader: &mut R,
        max_bytes: usize,
        recover: impl Fn(&serde_json::Value, &serde_json::Error) -> Option<T>,
    ) -> io::Result<Option<T>> {
        loop {
            let Some(line) = read_line(reader, max_bytes)? else {
                return Ok(None);
            };
            let trimmed = line.trim_ascii();
            if trimmed.is_empty() {
                continue;
            }
            return match serde_json::from_slice(trimmed) {
                Ok(message) => Ok(Some(message)),
                Err(error) => {
                    let recovered = serde_json::from_slice::<serde_json::Value>(trimmed)
                        .ok()
                        .and_then(|value| recover(&value, &error));
                    match recovered {
                        Some(message) => Ok(Some(message)),
                        None => Err(io::Error::new(io::ErrorKind::InvalidData, error)),
                    }
                }
            };
        }
    }

    /// The next line without its newline, `None` at EOF.
    fn read_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
        let mut line = Vec::new();
        let (mut read_any, mut too_long) = (false, false);
        loop {
            let available = match reader.fill_buf() {
                Ok(available) => available,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if available.is_empty() {
                if !read_any {
                    return Ok(None);
                }
                break;
            }
            read_any = true;
            let newline = available.iter().position(|&byte| byte == b'\n');
            let chunk = &available[..newline.unwrap_or(available.len())];
            if !too_long {
                if line.len() + chunk.len() > max_bytes {
                    too_long = true;
                    line = Vec::new();
                } else {
                    line.extend_from_slice(chunk);
                }
            }
            let consumed = newline.map_or(available.len(), |at| at + 1);
            reader.consume(consumed);
            if newline.is_some() {
                break;
            }
        }
        if too_long {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("message longer than {max_bytes} bytes skipped"),
            ));
        }
        Ok(Some(line))
    }
}

/// A line from the runtime that names a request (`"id"`) but cannot be
/// decoded — an answer carrying a value the host cannot read — becomes an
/// error response to that request, so that it fails at once instead of
/// waiting for its timeout.
fn unreadable_response(
    value: &serde_json::Value,
    error: &serde_json::Error,
) -> Option<RuntimeMessage> {
    let id = value.get("id")?.as_u64()?;
    let kind = value
        .get("type")
        .and_then(serde_json::Value::as_str)
        .map(|kind| &kind[..kind.floor_char_boundary(40)])
        .unwrap_or("message");
    let mut reason = error.to_string();
    reason.truncate(reason.floor_char_boundary(300));
    Some(RuntimeMessage::Error {
        id: Some(RequestId(id)),
        message: format!("unreadable {kind} from the runtime: {reason}"),
    })
}

/// Host side of a bidirectional channel to an extension runtime (docs/PLAN.md
/// §21). The M0 stdin/stdout JSON Lines stream is one implementation;
/// Unix sockets, Named Pipes or a remote connection can be added later
/// without touching the code that drives the runtime.
///
/// Shared (`&self`, `Sync`): one thread receives while any number of
/// callers send. Contract for implementations:
/// - `send` must never block on the runtime (it runs on the editor's
///   executor, docs/PLAN.md §3): queue the message and write it elsewhere, in a
///   bounded queue.
/// - a blocked `recv` must not hold up `send`.
/// - `close` must make a blocked or later `recv` return `Ok(None)` and
///   later `send`s fail, even if the peer is still alive (a remote runtime
///   will not close the channel for us).
pub trait Transport: Send + Sync {
    /// Queues `message`. Fails with [`std::io::ErrorKind::BrokenPipe`] once
    /// the runtime can no longer receive (it exited, or the transport was
    /// closed), and with [`std::io::ErrorKind::WouldBlock`] if its bounded
    /// queue is full (the runtime stopped reading). A write failure is only
    /// reported by a later `send`.
    fn send(&self, message: &HostMessage) -> std::io::Result<()>;

    /// Blocks until the next message arrives. `Ok(None)` means the channel
    /// is closed: the runtime exited, or [`Transport::close`] was called.
    fn recv(&self) -> std::io::Result<Option<RuntimeMessage>>;

    /// Like [`Transport::recv`], but fails with
    /// [`std::io::ErrorKind::TimedOut`] if nothing arrives within
    /// `timeout`.
    fn recv_timeout(&self, timeout: std::time::Duration)
        -> std::io::Result<Option<RuntimeMessage>>;

    /// Closes both directions. Messages already received are still
    /// returned by `recv` before it reports the end of the stream.
    fn close(&self);
}

/// What the reader thread (or [`Transport::close`]) hands to `recv`.
// Nearly every value is a `Message`, and at most `max_queued_incoming` of
// them wait at once: boxing it would cost an allocation per message to save
// a few kilobytes on the rare `Closed`.
#[allow(clippy::large_enum_variant)]
enum Incoming {
    Message(std::io::Result<RuntimeMessage>),
    Closed,
}

/// Bounds on what a [`JsonLinesTransport`] holds in memory, so a runtime
/// that floods the host (or stops reading) cannot exhaust it: at most
/// `max_queued_incoming` messages of at most `max_message_bytes` each are
/// waiting to be received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportLimits {
    /// Longest line read from the runtime; see
    /// [`jsonl::read_message_with_limit`].
    pub max_message_bytes: usize,
    /// Messages read but not yet received. When full, the reader thread
    /// stops reading, which in turn blocks the runtime's writes: the
    /// runtime is slowed down rather than buffered without limit.
    pub max_queued_incoming: usize,
    /// Messages sent but not yet written. When full (the runtime stopped
    /// reading), `send` fails with [`std::io::ErrorKind::WouldBlock`]
    /// instead of blocking.
    pub max_queued_outgoing: usize,
}

impl Default for TransportLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: MAX_MESSAGE_BYTES,
            max_queued_incoming: 64,
            max_queued_outgoing: 1024,
        }
    }
}

/// [`Transport`] over any pair of byte streams, one JSON object per line.
///
/// Reading and writing each happen on a dedicated thread connected by a
/// bounded channel ([`TransportLimits`]): `std` offers neither a timed read
/// nor a non-blocking write on a child process's pipes, and this keeps the
/// workspace free of an async runtime or a polling crate. So `send` never
/// blocks, even on a runtime that stopped reading its stdin. The writer
/// thread ends (dropping, hence closing, the stream) when the transport is
/// closed or dropped; the reader thread at EOF (the runtime exited or was
/// killed) or once the transport is closed.
pub struct JsonLinesTransport {
    outgoing: std::sync::Mutex<Option<std::sync::mpsc::SyncSender<HostMessage>>>,
    // Separate lock from `outgoing`: a receiver blocked here never holds up
    // a sender.
    incoming: std::sync::Mutex<std::sync::mpsc::Receiver<Incoming>>,
    /// Lets `close` wake a `recv` blocked on a peer that never closes.
    closer: std::sync::Mutex<Option<std::sync::mpsc::SyncSender<Incoming>>>,
    /// Set by `close`, shared with the reader thread. The queue may be full
    /// when `close` runs, so its `Closed` marker cannot always be queued:
    /// then `recv` reports the end of the stream once the queue is empty.
    closing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    closed: std::sync::atomic::AtomicBool,
}

impl JsonLinesTransport {
    pub fn new<R, W>(reader: R, writer: W) -> Self
    where
        R: std::io::BufRead + Send + 'static,
        W: std::io::Write + Send + 'static,
    {
        Self::with_limits(reader, writer, TransportLimits::default())
    }

    pub fn with_limits<R, W>(mut reader: R, mut writer: W, limits: TransportLimits) -> Self
    where
        R: std::io::BufRead + Send + 'static,
        W: std::io::Write + Send + 'static,
    {
        use std::sync::atomic::Ordering;
        let (incoming_sender, incoming) =
            std::sync::mpsc::sync_channel(limits.max_queued_incoming.max(1));
        let closer = incoming_sender.clone();
        let closing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader_closing = closing.clone();
        // `closer` keeps the channel connected, so the end of the stream
        // is signalled explicitly rather than by the sender disappearing.
        std::thread::spawn(move || loop {
            let message = match jsonl::read_message_recovering(
                &mut reader,
                limits.max_message_bytes,
                unreadable_response,
            ) {
                Ok(Some(message)) => Ok(message),
                Ok(None) => {
                    let _ = incoming_sender.send(Incoming::Closed);
                    return;
                }
                // One bad line is reported but does not end the stream.
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => Err(error),
                Err(error) => {
                    let _ = incoming_sender.send(Incoming::Message(Err(error)));
                    let _ = incoming_sender.send(Incoming::Closed);
                    return;
                }
            };
            // Nobody will receive it: stop reading a peer that may never
            // stop talking.
            if reader_closing.load(Ordering::Acquire) {
                return;
            }
            // Blocks while the queue is full: backpressure on the runtime.
            if incoming_sender.send(Incoming::Message(message)).is_err() {
                return;
            }
        });

        let (outgoing, to_write) =
            std::sync::mpsc::sync_channel::<HostMessage>(limits.max_queued_outgoing.max(1));
        std::thread::spawn(move || {
            for message in to_write {
                if jsonl::write_message(&mut writer, &message).is_err() {
                    // The runtime is gone; dropping `to_write` makes the
                    // next `send` fail.
                    return;
                }
            }
        });

        Self {
            outgoing: std::sync::Mutex::new(Some(outgoing)),
            incoming: std::sync::Mutex::new(incoming),
            closer: std::sync::Mutex::new(Some(closer)),
            closing,
            closed: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn received(&self, incoming: Incoming) -> std::io::Result<Option<RuntimeMessage>> {
        match incoming {
            Incoming::Message(message) => message.map(Some),
            Incoming::Closed => {
                self.closed
                    .store(true, std::sync::atomic::Ordering::Release);
                Ok(None)
            }
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::Acquire)
    }

    /// A message already queued, or `Some(Ok(None))` for the end of the
    /// stream; `None` when the caller has to wait.
    fn try_received(
        &self,
        incoming: &std::sync::mpsc::Receiver<Incoming>,
    ) -> Option<std::io::Result<Option<RuntimeMessage>>> {
        use std::sync::mpsc::TryRecvError;
        match incoming.try_recv() {
            Ok(incoming) => Some(self.received(incoming)),
            Err(TryRecvError::Disconnected) => Some(Ok(None)),
            Err(TryRecvError::Empty) if self.closing.load(std::sync::atomic::Ordering::Acquire) => {
                Some(self.received(Incoming::Closed))
            }
            Err(TryRecvError::Empty) => None,
        }
    }
}

fn poisoned<T>(_: T) -> std::io::Error {
    std::io::Error::other("transport lock poisoned by a panicking thread")
}

fn broken_pipe() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::BrokenPipe,
        "the runtime can no longer receive messages",
    )
}

impl Transport for JsonLinesTransport {
    fn send(&self, message: &HostMessage) -> std::io::Result<()> {
        use std::sync::mpsc::TrySendError;
        let outgoing = self.outgoing.lock().map_err(poisoned)?;
        let Some(sender) = outgoing.as_ref() else {
            return Err(broken_pipe());
        };
        match sender.try_send(message.clone()) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "the runtime is not reading its messages",
            )),
            Err(TrySendError::Disconnected(_)) => Err(broken_pipe()),
        }
    }

    fn recv(&self) -> std::io::Result<Option<RuntimeMessage>> {
        if self.is_closed() {
            return Ok(None);
        }
        let incoming = self.incoming.lock().map_err(poisoned)?;
        if let Some(result) = self.try_received(&incoming) {
            return result;
        }
        match incoming.recv() {
            Ok(incoming) => self.received(incoming),
            Err(std::sync::mpsc::RecvError) => Ok(None),
        }
    }

    fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> std::io::Result<Option<RuntimeMessage>> {
        use std::sync::mpsc::RecvTimeoutError;
        if self.is_closed() {
            return Ok(None);
        }
        let incoming = self.incoming.lock().map_err(poisoned)?;
        if let Some(result) = self.try_received(&incoming) {
            return result;
        }
        match incoming.recv_timeout(timeout) {
            Ok(incoming) => self.received(incoming),
            Err(RecvTimeoutError::Disconnected) => Ok(None),
            Err(RecvTimeoutError::Timeout) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("no message from the runtime within {timeout:?}"),
            )),
        }
    }

    fn close(&self) {
        // Before the marker: a `recv` that finds the queue empty from now
        // on reports the end of the stream even if the marker is not queued.
        self.closing
            .store(true, std::sync::atomic::Ordering::Release);
        if let Ok(mut outgoing) = self.outgoing.lock() {
            // Ends the writer thread, which drops (closes) the stream.
            outgoing.take();
        }
        if let Ok(mut closer) = self.closer.lock() {
            if let Some(closer) = closer.take() {
                // Wakes a `recv` blocked on an empty queue. A full queue
                // means no `recv` is blocked; see `closing`.
                let _ = closer.try_send(Incoming::Closed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Write};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn round_trips_host_messages() {
        let mut buffer = Vec::new();
        jsonl::write_message(
            &mut buffer,
            &HostMessage::ExecuteCommand {
                id: RequestId(7),
                command: "helloWorld.sayHello".to_string(),
                arguments: vec![serde_json::json!({ "uri": "file:///a" })],
            },
        )
        .unwrap();

        let mut reader = BufReader::new(buffer.as_slice());
        let decoded: HostMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(
            decoded,
            HostMessage::ExecuteCommand {
                id: RequestId(7),
                command: "helloWorld.sayHello".to_string(),
                arguments: vec![serde_json::json!({ "uri": "file:///a" })],
            }
        );
    }

    #[test]
    fn request_ids_are_plain_numbers_on_the_wire() {
        let json = serde_json::to_string(&HostMessage::Activate { id: RequestId(3) }).unwrap();
        assert_eq!(json, r#"{"type":"activate","id":3}"#);
    }

    #[test]
    fn errors_may_or_may_not_carry_a_request_id() {
        let with_id: RuntimeMessage =
            serde_json::from_str(r#"{"type":"error","id":4,"message":"boom"}"#).unwrap();
        assert_eq!(
            with_id,
            RuntimeMessage::Error {
                id: Some(RequestId(4)),
                message: "boom".to_string()
            }
        );
        let without_id: RuntimeMessage =
            serde_json::from_str(r#"{"type":"error","message":"bad json"}"#).unwrap();
        assert_eq!(
            without_id,
            RuntimeMessage::Error {
                id: None,
                message: "bad json".to_string()
            }
        );
    }

    #[test]
    fn read_message_returns_none_on_eof() {
        let mut reader = BufReader::new(&b""[..]);
        let decoded: Option<HostMessage> = jsonl::read_message(&mut reader).unwrap();
        assert_eq!(decoded, None);
    }

    /// In-memory stream the test can inspect while the writer thread owns
    /// it.
    #[derive(Clone, Default)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuf {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl SharedBuf {
        /// Writes happen on another thread: wait (bounded) for them.
        fn wait_for(&self, expected: &[u8]) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while *self.0.lock().unwrap() != expected {
                assert!(
                    Instant::now() < deadline,
                    "wrote {:?}",
                    String::from_utf8_lossy(&self.0.lock().unwrap())
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// A byte stream that never produces data nor EOF, like a runtime
    /// that is alive but silent.
    struct Silent;

    impl std::io::Read for Silent {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_secs(3600));
            Ok(0)
        }
    }

    /// A runtime that stopped reading its stdin: every write blocks.
    struct Stuck;

    impl Write for Stuck {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_secs(3600));
            Ok(0)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A runtime that is gone: every write fails.
    struct Gone;

    impl Write for Gone {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn json_lines_transport_reads_and_writes() {
        let input = b"{\"type\":\"command_executed\",\"id\":1}\n";
        let written = SharedBuf::default();
        let transport = JsonLinesTransport::new(BufReader::new(&input[..]), written.clone());
        transport
            .send(&HostMessage::Activate { id: RequestId(1) })
            .unwrap();
        assert_eq!(
            transport.recv().unwrap(),
            Some(RuntimeMessage::CommandExecuted {
                id: RequestId(1),
                result: None
            })
        );
        assert_eq!(transport.recv().unwrap(), None);
        written.wait_for(b"{\"type\":\"activate\",\"id\":1}\n");
    }

    #[test]
    fn transport_can_be_shared_between_a_reader_and_writers() {
        fn shareable<T: Send + Sync>(_: &T) {}
        let written = SharedBuf::default();
        let transport = JsonLinesTransport::new(BufReader::new(Silent), written.clone());
        shareable(&transport);
        let transport = Arc::new(transport);
        let writer = {
            let transport = transport.clone();
            std::thread::spawn(move || transport.send(&HostMessage::Shutdown))
        };
        writer.join().unwrap().unwrap();
        written.wait_for(b"{\"type\":\"shutdown\"}\n");
    }

    #[test]
    fn send_never_blocks_on_a_runtime_that_stopped_reading() {
        let transport = JsonLinesTransport::new(BufReader::new(Silent), Stuck);
        let started = Instant::now();
        for id in 0..100 {
            transport
                .send(&HostMessage::Activate { id: RequestId(id) })
                .unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn send_fails_once_the_runtime_is_gone() {
        let transport = JsonLinesTransport::new(BufReader::new(Silent), Gone);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match transport.send(&HostMessage::Shutdown) {
                Ok(()) => assert!(Instant::now() < deadline, "send never failed"),
                Err(error) => {
                    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn close_ends_a_recv_blocked_on_a_live_peer() {
        let transport = Arc::new(JsonLinesTransport::new(
            BufReader::new(Silent),
            SharedBuf::default(),
        ));
        let (result_sender, result) = std::sync::mpsc::channel();
        let receiver = transport.clone();
        std::thread::spawn(move || {
            let _ = result_sender.send(receiver.recv());
        });
        std::thread::sleep(Duration::from_millis(20));
        transport.close();
        let received = result
            .recv_timeout(Duration::from_secs(5))
            .expect("recv still blocked after close");
        assert_eq!(received.unwrap(), None);
        assert_eq!(transport.recv().unwrap(), None);
        assert_eq!(
            transport.send(&HostMessage::Shutdown).unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn messages_received_before_close_are_still_returned() {
        let input = b"{\"type\":\"activated\",\"id\":1}\n";
        let transport = JsonLinesTransport::new(BufReader::new(&input[..]), SharedBuf::default());
        // Let the reader thread queue the message before closing.
        std::thread::sleep(Duration::from_millis(50));
        transport.close();
        assert_eq!(
            transport.recv().unwrap(),
            Some(RuntimeMessage::Activated { id: RequestId(1) })
        );
        assert_eq!(transport.recv().unwrap(), None);
    }

    #[test]
    fn recv_timeout_gives_up_on_a_silent_runtime() {
        let transport = JsonLinesTransport::new(BufReader::new(Silent), SharedBuf::default());
        let started = Instant::now();
        let error = transport
            .recv_timeout(Duration::from_millis(50))
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_unreadable_answer_to_a_request_fails_that_request() {
        // A value out of range for its field: valid JSON, not a valid message.
        let input = b"{\"type\":\"provided\",\"id\":5,\"result\":{\"feature\":\"folding_ranges\",\"ranges\":[{\"start\":-1,\"end\":2}]}}\n\
{\"type\":\"activated\",\"id\":6}\n";
        let transport = JsonLinesTransport::new(BufReader::new(&input[..]), SharedBuf::default());
        let timeout = Duration::from_secs(5);
        match transport.recv_timeout(timeout).unwrap() {
            Some(RuntimeMessage::Error {
                id: Some(RequestId(5)),
                message,
            }) => {
                assert!(
                    message.starts_with("unreadable provided from the runtime"),
                    "{message}"
                );
            }
            other => panic!("{other:?}"),
        }
        // The stream goes on.
        assert_eq!(
            transport.recv_timeout(timeout).unwrap(),
            Some(RuntimeMessage::Activated { id: RequestId(6) })
        );
    }

    #[test]
    fn an_unreadable_line_without_a_request_is_still_reported_as_such() {
        for line in [
            &b"{\"type\":\"provided\",\"result\":1}\n"[..],
            b"{\"type\":\"nonsense\",\"id\":\"x\"}\n",
            b"not json\n",
        ] {
            let transport = JsonLinesTransport::new(BufReader::new(line), SharedBuf::default());
            let error = transport.recv_timeout(Duration::from_secs(5)).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{line:?}");
        }
    }

    #[test]
    fn recv_timeout_returns_available_messages_then_eof() {
        let input = b"{\"type\":\"activated\",\"id\":1}\n";
        let transport = JsonLinesTransport::new(BufReader::new(&input[..]), SharedBuf::default());
        let timeout = Duration::from_secs(5);
        assert_eq!(
            transport.recv_timeout(timeout).unwrap(),
            Some(RuntimeMessage::Activated { id: RequestId(1) })
        );
        assert_eq!(transport.recv_timeout(timeout).unwrap(), None);
    }

    #[test]
    fn an_unparseable_line_does_not_close_the_channel() {
        let input = b"not json\n{\"type\":\"activated\",\"id\":1}\n";
        let transport = JsonLinesTransport::new(BufReader::new(&input[..]), SharedBuf::default());
        assert_eq!(
            transport.recv().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(
            transport.recv().unwrap(),
            Some(RuntimeMessage::Activated { id: RequestId(1) })
        );
    }

    #[test]
    fn a_line_over_the_limit_is_skipped_without_losing_the_next_one() {
        let input = concat!(
            r#"{"type":"execute_command","id":1,"command":"far.too.long"}"#,
            "\n",
            r#"{"type":"shutdown"}"#,
            "\n",
        );
        // A tiny buffer: the long line arrives in many pieces.
        let mut reader = BufReader::with_capacity(4, input.as_bytes());
        let error = jsonl::read_message_with_limit::<_, HostMessage>(&mut reader, 20).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(
            error.to_string().contains("longer than 20 bytes"),
            "{error}"
        );
        assert_eq!(
            jsonl::read_message_with_limit(&mut reader, 20).unwrap(),
            Some(HostMessage::Shutdown)
        );
        assert_eq!(
            jsonl::read_message_with_limit::<_, HostMessage>(&mut reader, 20).unwrap(),
            None
        );
    }

    #[test]
    fn an_endless_line_is_never_held_in_memory() {
        /// A runtime writing one line that never ends, then EOF.
        struct Endless(usize);
        impl std::io::Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = buf.len().min(self.0);
                buf[..n].fill(b'x');
                self.0 -= n;
                Ok(n)
            }
        }
        let mut reader = BufReader::new(Endless(64 << 20));
        let error =
            jsonl::read_message_with_limit::<_, RuntimeMessage>(&mut reader, 1024).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    /// Endless stream of valid runtime messages; counts the bytes read.
    struct Chatty(Arc<std::sync::atomic::AtomicUsize>);

    impl std::io::Read for Chatty {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            const LINE: &[u8] = b"{\"type\":\"register_command\",\"command\":\"a\"}\n";
            let n = buf.len().min(LINE.len());
            buf[..n].copy_from_slice(&LINE[..n]);
            self.0.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
            Ok(n)
        }
    }

    fn small_queues() -> TransportLimits {
        TransportLimits {
            max_queued_incoming: 2,
            max_queued_outgoing: 2,
            ..TransportLimits::default()
        }
    }

    #[test]
    fn a_flooding_runtime_is_held_back_not_buffered() {
        let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let transport = JsonLinesTransport::with_limits(
            BufReader::with_capacity(64, Chatty(read.clone())),
            SharedBuf::default(),
            small_queues(),
        );
        std::thread::sleep(Duration::from_millis(100));
        let bytes = read.load(std::sync::atomic::Ordering::Relaxed);
        assert!(bytes < 1024, "read {bytes} bytes nobody received");
        assert_eq!(
            transport.recv().unwrap(),
            Some(RuntimeMessage::RegisterCommand {
                command: "a".into()
            })
        );
    }

    #[test]
    fn close_ends_the_stream_even_with_a_full_queue() {
        let transport = JsonLinesTransport::with_limits(
            BufReader::new(Chatty(Arc::default())),
            SharedBuf::default(),
            small_queues(),
        );
        std::thread::sleep(Duration::from_millis(50));
        transport.close();
        let mut received = 0;
        while transport.recv().unwrap().is_some() {
            received += 1;
            assert!(received < 10, "a closed transport kept receiving");
        }
        assert_eq!(transport.recv().unwrap(), None);
    }

    #[test]
    fn send_fails_fast_once_the_outgoing_queue_is_full() {
        let transport =
            JsonLinesTransport::with_limits(BufReader::new(Silent), Stuck, small_queues());
        let started = Instant::now();
        let error = (0..10)
            .find_map(|_| transport.send(&HostMessage::Shutdown).err())
            .expect("a stuck runtime's queue never filled up");
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn skips_blank_lines() {
        let mut reader = BufReader::new(&b"\n\n{\"type\":\"activated\",\"id\":2}\n"[..]);
        let decoded: RuntimeMessage = jsonl::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(decoded, RuntimeMessage::Activated { id: RequestId(2) });
    }
}
