//! `TestEditor`: a minimal fake [`EditorHost`] that records what extensions
//! do, and [`TestHost`], a blocking harness over the asynchronous
//! [`ExtensionHost`] that feeds it — used to drive extension runtimes
//! end-to-end without a real IDE (docs/PLAN.md §29).

use futures::executor::block_on;
use futures::StreamExt;
use futures_timer::Delay;
use native_osscode_api::decoration::{Decoration, DecorationHost, DecorationStyle};
use native_osscode_api::languages::LanguageConfiguration;
use native_osscode_api::languages::{Grammar, LanguageContribution, LanguageRegistry, SnippetFile};
use native_osscode_api::status::{Progress, StatusHost, StatusItem};
use native_osscode_api::testing::{Test, TestController, TestEvent, TestState, TestingHost};
use native_osscode_api::theme::color_theme::ColorTheme;
use native_osscode_api::theme::editor_theme::EditorTheme;
use native_osscode_api::theme::file_icon_theme::FileIconTheme;
use native_osscode_api::theme::product_icon_theme::ProductIconTheme;
use native_osscode_api::tree::{TreeHost, TreeItem, TreeReveal, TreeView};
use native_osscode_api::webview::{Webview, WebviewHost};
use native_osscode_api::workspace::language::{
    CodeAction, CompletionItem, CompletionList, Diagnostic, FormattingOptions, Hover, Location,
    ProviderKind,
};
use native_osscode_api::workspace::store::ContentChange;
use native_osscode_api::workspace::{
    DocumentEvent, DocumentStore, Position, Range, Selection, StoreError, TextDocument, TextEdit,
    Uri, WorkspaceEdit,
};
use native_osscode_api::{
    Answer, Ask, CommandHost, ContributingExtension, ContributionHost, EditOutcome, EditorHost,
    FileChange, FileOperationKind, LanguageHost, MessageSeverity, PromptHost, SaveReason,
    SelectionChangeKind, TabGroup, WindowHost, WorkspaceHost,
};
use native_osscode_core::{ExtensionHost, HostError, Notifications};
use native_osscode_manifest::ActivationEvent;
use native_osscode_platform::{NativePlatform, Platform};
use native_osscode_runtime::{DenoRuntime, ExtensionRuntime, NodeRuntime, RuntimeKind, Storage};
use std::cell::{Cell, Ref, RefCell};
use std::collections::BTreeMap;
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
    testing: RefCell<TestingLog>,
    webviews: RefCell<BTreeMap<String, TestWebview>>,
    language_configurations: RefCell<BTreeMap<String, (String, LanguageConfiguration)>>,
    status_items: RefCell<BTreeMap<String, StatusItem>>,
    status_changes: Cell<usize>,
    progress: RefCell<Vec<(String, Progress)>>,
    contexts: RefCell<BTreeMap<String, Option<serde_json::Value>>>,
    tree_views: RefCell<BTreeMap<String, TreeView>>,
    tree_changes: RefCell<Vec<(String, Option<Vec<TreeItem>>)>>,
    tree_reveals: RefCell<Vec<(String, TreeReveal)>>,
    commands: RefCell<Vec<String>>,
    messages: RefCell<Vec<(MessageSeverity, String)>>,
    contributions: RefCell<Vec<Contribution>>,
    languages: RefCell<LanguageRegistry>,
    documents: RefCell<DocumentStore>,
    edits: RefCell<Vec<WorkspaceEdit>>,
    refuse_edits: std::cell::Cell<bool>,
    /// Changes the editor made itself (applying an extension's edit) that
    /// the extension has not been told about yet.
    unreported: RefCell<Vec<DocumentEvent>>,
    outputs: RefCell<Vec<(String, String)>>,
    /// What each diagnostic collection reports per document.
    diagnostics: RefCell<Vec<(String, Uri, Vec<Diagnostic>)>>,
    /// The decoration types that exist, and the ranges each document has of
    /// them.
    decoration_types: RefCell<BTreeMap<String, DecorationStyle>>,
    decorations: RefCell<BTreeMap<(String, String), Vec<Decoration>>>,
    /// Questions extensions asked, in order.
    asks: RefCell<Vec<Ask>>,
    /// `(kind, uri)` of each "ask again" the extension's providers sent.
    provider_changes: RefCell<Vec<(ProviderKind, Option<Uri>)>>,
    /// The answers to give to the next questions, in order; a question
    /// beyond them is dismissed.
    answers: RefCell<std::collections::VecDeque<Answer>>,
    /// Questions the editor leaves open, to be answered by hand.
    defer_asks: std::cell::Cell<bool>,
    /// `(ask_id, question)` of the deferred questions.
    deferred: RefCell<Vec<(u64, Ask)>>,
}

impl TestEditor {
    /// The decoration types the extension created and did not dispose.
    pub fn decoration_types(&self) -> Vec<DecorationStyle> {
        self.decoration_types.borrow().values().cloned().collect()
    }

    /// The decorated ranges of `uri`, each with the style of its type.
    pub fn decorations(&self, uri: &Uri) -> Vec<(DecorationStyle, Decoration)> {
        let types = self.decoration_types.borrow();
        self.decorations
            .borrow()
            .iter()
            .filter(|((_, decorated), _)| *decorated == uri.to_string())
            .flat_map(|((key, _), ranges)| ranges.iter().map(move |range| (key, range)))
            .map(|(key, range)| (types[key].clone(), range.clone()))
            .collect()
    }

    /// Providers that said what they answer changed, in order.
    pub fn provider_changes(&self) -> Vec<(ProviderKind, Option<Uri>)> {
        self.provider_changes.borrow().clone()
    }

    /// Questions extensions asked (quick picks, dialogs, links), in order.
    pub fn asks(&self) -> Vec<Ask> {
        self.asks.borrow().clone()
    }

    /// Answers the next question with `answer`; later ones queue behind it.
    pub fn queue_answer(&self, answer: Answer) {
        self.answers.borrow_mut().push_back(answer);
    }

    /// Leaves later questions open instead of answering them: see
    /// [`TestEditor::deferred_asks`] and [`TestHost::answer`].
    pub fn set_defer_asks(&self, defer: bool) {
        self.defer_asks.set(defer);
    }

    /// The open questions, as `(ask_id, question)`.
    pub fn deferred_asks(&self) -> Vec<(u64, Ask)> {
        self.deferred.borrow().clone()
    }

    /// Workspace edits extensions asked for, accepted or not, in order.
    pub fn edits(&self) -> Vec<WorkspaceEdit> {
        self.edits.borrow().clone()
    }

    /// Makes every later `applyEdit` fail, as an editor that refuses
    /// (read-only workspace, say) would.
    pub fn set_refuse_edits(&self, refuse: bool) {
        self.refuse_edits.set(refuse);
    }

    /// What the editor was told of tests.
    pub fn testing(&self) -> Ref<'_, TestingLog> {
        self.testing.borrow()
    }

    /// The webviews there are, by key.
    pub fn webviews(&self) -> BTreeMap<String, TestWebview> {
        self.webviews.borrow().clone()
    }

    /// The language configurations registered now, with their language.
    pub fn language_configurations(&self) -> Vec<(String, LanguageConfiguration)> {
        let all = self.language_configurations.borrow();
        all.values().cloned().collect()
    }

    /// The status bar items shown now, and how many times one changed.
    pub fn status_items(&self) -> (BTreeMap<String, StatusItem>, usize) {
        (
            self.status_items.borrow().clone(),
            self.status_changes.get(),
        )
    }

    /// The progress of tasks, in order, by key.
    pub fn progress_reports(&self) -> Vec<(String, Progress)> {
        self.progress.borrow().clone()
    }

    /// The keys extensions set with `setContext`, `None` once unset.
    pub fn contexts(&self) -> BTreeMap<String, Option<serde_json::Value>> {
        self.contexts.borrow().clone()
    }

    /// The tree views extensions have now.
    pub fn tree_views(&self) -> BTreeMap<String, TreeView> {
        self.tree_views.borrow().clone()
    }

    /// The changes of trees since the last call, in order.
    pub fn take_tree_changes(&self) -> Vec<(String, Option<Vec<TreeItem>>)> {
        self.tree_changes.take()
    }

    /// What extensions asked to reveal, in order.
    pub fn tree_reveals(&self) -> Vec<(String, TreeReveal)> {
        self.tree_reveals.borrow().clone()
    }

    /// Text written to output channels, as `(channel, text)` in order.
    pub fn outputs(&self) -> Vec<(String, String)> {
        self.outputs.borrow().clone()
    }

    /// Diagnostics reported so far as `(collection, document, diagnostics)`,
    /// in the order each pair first appeared; documents a collection left
    /// empty are not listed.
    pub fn diagnostics(&self) -> Vec<(String, Uri, Vec<Diagnostic>)> {
        self.diagnostics.borrow().clone()
    }

    /// A copy of an open document.
    pub fn document(&self, uri: &Uri) -> Option<TextDocument> {
        self.documents.borrow().get(uri).cloned()
    }

    /// Text of an open document.
    pub fn document_text(&self, uri: &Uri) -> Option<String> {
        self.documents
            .borrow()
            .get(uri)
            .map(|document| document.text().to_owned())
    }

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

    fn set_context(&self, key: &str, value: Option<&serde_json::Value>) {
        self.contexts
            .borrow_mut()
            .insert(key.to_owned(), value.cloned());
    }
}

impl WindowHost for TestEditor {
    fn append_output(&self, channel: &str, text: &str) {
        self.outputs
            .borrow_mut()
            .push((channel.to_owned(), text.to_owned()));
    }

    fn show_message(&self, severity: MessageSeverity, message: &str) {
        self.messages
            .borrow_mut()
            .push((severity, message.to_string()));
    }
}

impl WorkspaceHost for TestEditor {
    fn apply_edit(&self, edit: &WorkspaceEdit) -> EditOutcome {
        self.edits.borrow_mut().push(edit.clone());
        if self.refuse_edits.get() {
            return EditOutcome::refused();
        }
        match self.documents.borrow_mut().apply_edit(edit) {
            Ok(applied) => EditOutcome {
                applied: true,
                events: applied.events,
            },
            Err(_) => EditOutcome::refused(),
        }
    }
}

impl LanguageHost for TestEditor {
    fn set_diagnostics(&self, collection: &str, uri: &Uri, diagnostics: &[Diagnostic]) {
        let mut all = self.diagnostics.borrow_mut();
        all.retain(|(c, u, _)| !(c == collection && u == uri));
        if !diagnostics.is_empty() {
            all.push((collection.to_owned(), uri.clone(), diagnostics.to_vec()));
        }
    }

    fn set_language_configuration(
        &self,
        key: &str,
        language: &str,
        configuration: Option<&LanguageConfiguration>,
    ) {
        let mut all = self.language_configurations.borrow_mut();
        match configuration {
            Some(configuration) => {
                all.insert(key.to_owned(), (language.to_owned(), configuration.clone()))
            }
            None => all.remove(key),
        };
    }

    fn provider_changed(&self, kind: ProviderKind, uri: Option<&Uri>) {
        self.provider_changes
            .borrow_mut()
            .push((kind, uri.cloned()));
    }

    fn clear_diagnostics(&self, collection: &str, uri: Option<&Uri>) {
        self.diagnostics
            .borrow_mut()
            .retain(|(c, u, _)| !(c == collection && uri.is_none_or(|uri| uri == u)));
    }
}

impl DecorationHost for TestEditor {
    fn create_decoration_type(&self, key: &str, style: &DecorationStyle) {
        self.decoration_types
            .borrow_mut()
            .insert(key.to_owned(), style.clone());
    }

    fn remove_decoration_type(&self, key: &str) {
        self.decoration_types.borrow_mut().remove(key);
        self.decorations.borrow_mut().retain(|(of, _), _| of != key);
    }

    fn set_decorations(&self, key: &str, uri: &Uri, decorations: &[Decoration]) {
        assert!(self.decoration_types.borrow().contains_key(key), "{key}");
        self.decorations
            .borrow_mut()
            .insert((key.to_owned(), uri.to_string()), decorations.to_vec());
    }
}

/// The tests as the editor knows them, one controller's after another's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TestingLog {
    pub controllers: BTreeMap<String, TestController>,
    /// By key, for one controller at a time.
    pub tests: BTreeMap<String, Test>,
    pub events: Vec<(String, TestEvent)>,
    pub outdated: Vec<Option<Vec<String>>>,
}

impl TestingLog {
    /// The key of the test with this label.
    pub fn key(&self, label: &str) -> Option<String> {
        self.tests
            .values()
            .find(|test| test.label == label)
            .map(|test| test.key.clone())
    }

    /// Whether the run ended.
    pub fn ended(&self, run: &str) -> bool {
        self.events
            .iter()
            .any(|(each, event)| each == run && *event == TestEvent::End)
    }

    /// The states the test went through in the run.
    pub fn states(&self, run: &str, key: &str) -> Vec<TestState> {
        self.events
            .iter()
            .filter(|(each, _)| each == run)
            .filter_map(|(_, event)| match event {
                TestEvent::State { test, state, .. } if test == key => Some(*state),
                _ => None,
            })
            .collect()
    }
}

impl TestingHost for TestEditor {
    fn set_test_controller(&self, controller: &str, state: Option<&TestController>) {
        let mut log = self.testing.borrow_mut();
        match state {
            Some(state) => {
                log.controllers.insert(controller.into(), state.clone());
            }
            None => {
                log.controllers.remove(controller);
                log.tests.clear();
            }
        }
    }

    fn change_tests(&self, _: &str, tests: &[Test], removed: &[String]) {
        let mut log = self.testing.borrow_mut();
        for key in removed {
            log.tests.remove(key);
        }
        for test in tests {
            log.tests.insert(test.key.clone(), test.clone());
        }
    }

    fn test_run(&self, _: &str, run: &str, event: &TestEvent) {
        let mut log = self.testing.borrow_mut();
        log.events.push((run.to_owned(), event.clone()));
    }

    fn outdate_tests(&self, _: &str, tests: Option<&[String]>) {
        let mut log = self.testing.borrow_mut();
        log.outdated.push(tests.map(<[String]>::to_vec));
    }
}

/// A webview as the editor knows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TestWebview {
    pub webview: Webview,
    pub html: String,
    pub messages: Vec<String>,
    /// Each time it was to be revealed, whether the focus was to stay.
    pub revealed: Vec<bool>,
}

impl WebviewHost for TestEditor {
    fn set_webview(&self, key: &str, webview: Option<&Webview>) {
        let mut all = self.webviews.borrow_mut();
        match webview {
            Some(webview) => all.entry(key.to_owned()).or_default().webview = webview.clone(),
            None => {
                all.remove(key);
            }
        }
    }

    fn set_webview_html(&self, key: &str, html: &str) {
        if let Some(known) = self.webviews.borrow_mut().get_mut(key) {
            known.html = html.to_owned();
        }
    }

    fn post_to_webview(&self, key: &str, message: &str) {
        if let Some(known) = self.webviews.borrow_mut().get_mut(key) {
            known.messages.push(message.to_owned());
        }
    }

    fn reveal_webview(&self, key: &str, preserve_focus: bool) {
        if let Some(known) = self.webviews.borrow_mut().get_mut(key) {
            known.revealed.push(preserve_focus);
        }
    }
}

impl StatusHost for TestEditor {
    fn set_status_item(&self, key: &str, item: Option<&StatusItem>) {
        self.status_changes.set(self.status_changes.get() + 1);
        let mut items = self.status_items.borrow_mut();
        match item {
            Some(item) => items.insert(key.to_owned(), item.clone()),
            None => items.remove(key),
        };
    }

    fn progress(&self, key: &str, progress: &Progress) {
        self.progress
            .borrow_mut()
            .push((key.to_owned(), progress.clone()));
    }
}

impl TreeHost for TestEditor {
    fn update_tree_view(&self, view: &str, state: &TreeView) {
        self.tree_views
            .borrow_mut()
            .insert(view.to_owned(), state.clone());
    }

    fn remove_tree_view(&self, view: &str) {
        self.tree_views.borrow_mut().remove(view);
    }

    fn tree_changed(&self, view: &str, items: Option<&[TreeItem]>) {
        self.tree_changes
            .borrow_mut()
            .push((view.to_owned(), items.map(<[_]>::to_vec)));
    }

    fn reveal_tree_item(&self, view: &str, reveal: &TreeReveal) {
        self.tree_reveals
            .borrow_mut()
            .push((view.to_owned(), reveal.clone()));
    }
}

impl PromptHost for TestEditor {
    fn shows_messages(&self) -> bool {
        true
    }

    fn ask(&self, ask_id: u64, ask: &Ask) -> Option<Answer> {
        self.asks.borrow_mut().push(ask.clone());
        if self.defer_asks.get() {
            self.deferred.borrow_mut().push((ask_id, ask.clone()));
            return None;
        }
        Some(
            self.answers
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| ask.dismissed()),
        )
    }
}

impl EditorHost for TestEditor {
    fn prompts(&self) -> &dyn PromptHost {
        self
    }

    fn decorations(&self) -> &dyn DecorationHost {
        self
    }

    fn trees(&self) -> &dyn TreeHost {
        self
    }

    fn status(&self) -> &dyn StatusHost {
        self
    }

    fn testing(&self) -> &dyn TestingHost {
        self
    }

    fn webviews(&self) -> &dyn WebviewHost {
        self
    }

    fn languages(&self) -> &dyn LanguageHost {
        self
    }

    fn workspace(&self) -> &dyn WorkspaceHost {
        self
    }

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
/// workspace. Extensions keep nothing from one test to the next.
pub fn node_runtime() -> NodeRuntime {
    NodeRuntime::new(
        workspace_root()
            .join("runtimes")
            .join("node")
            .join("host.js"),
    )
    .with_storage(Storage::Session)
}

/// The Deno alternative runtime (docs/PLAN.md §29, M3), using
/// `runtimes/deno/host.js` from this workspace.
pub fn deno_runtime() -> DenoRuntime {
    DenoRuntime::new(
        workspace_root()
            .join("runtimes")
            .join("deno")
            .join("host.js"),
    )
    .with_storage(Storage::Session)
}

/// Something a test needs that `cargo test` cannot set up by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prerequisite {
    /// A `deno` binary on `PATH`.
    Deno,
    /// `fixtures/native-addon` compiled with `npx node-gyp rebuild`.
    NativeAddon,
    /// `npm ci` run in `fixtures/eslint-project`.
    EslintProject,
}

impl Prerequisite {
    fn is_met(self) -> bool {
        match self {
            Prerequisite::Deno => NativePlatform.find_executable("deno").is_some(),
            Prerequisite::NativeAddon => fixture_dir("native-addon")
                .join("build")
                .join("Release")
                .join("addon.node")
                .is_file(),
            Prerequisite::EslintProject => fixture_dir("eslint-project")
                .join("node_modules")
                .join("eslint")
                .join("package.json")
                .is_file(),
        }
    }

    fn how_to_meet(self) -> &'static str {
        match self {
            Prerequisite::Deno => "install Deno 2.x and put `deno` on PATH",
            Prerequisite::NativeAddon => {
                "run `npx --yes node-gyp rebuild` in fixtures/native-addon"
            }
            Prerequisite::EslintProject => "run `npm ci` in fixtures/eslint-project",
        }
    }
}

/// Set (to anything but `0`) to make a missing [`Prerequisite`] fail the
/// test instead of skipping it. CI sets it, so nothing is skipped there.
pub const REQUIRE_ALL_ENV: &str = "OSSCODE_REQUIRE_ALL";

/// Whether `prerequisite` is met. When it is not, the test should return
/// at once (see [`require!`]): this prints why it is skipped, or panics if
/// [`REQUIRE_ALL_ENV`] is set.
pub fn prerequisite_met(prerequisite: Prerequisite) -> bool {
    if prerequisite.is_met() {
        return true;
    }
    let required = std::env::var_os(REQUIRE_ALL_ENV).is_some_and(|value| value != "0");
    assert!(
        !required,
        "{prerequisite:?} is missing ({REQUIRE_ALL_ENV} is set): {}",
        prerequisite.how_to_meet()
    );
    eprintln!(
        "skipped: {prerequisite:?} is missing; {}",
        prerequisite.how_to_meet()
    );
    false
}

/// Returns from the current test, which then passes, when a
/// [`Prerequisite`] is missing; see [`prerequisite_met`].
#[macro_export]
macro_rules! require {
    ($($prerequisite:ident),+ $(,)?) => {
        $(
            if !$crate::prerequisite_met($crate::Prerequisite::$prerequisite) {
                return;
            }
        )+
    };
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

    /// The editor opened a document: the extension hears about it.
    pub fn open_document(
        &mut self,
        uri: &Uri,
        language_id: &str,
        text: &str,
    ) -> Result<(), String> {
        // A document of this language opening may be what activates the
        // extension; it must be up before it hears about the document.
        let activating = ActivationEvent::OnLanguage(language_id.to_owned());
        let activation = self.host.activate_on(&activating);
        serve(
            activation,
            &self.host,
            &mut self.notifications,
            &self.editor,
        )
        .map_err(|error| error.to_string())?;
        let event =
            self.editor
                .documents
                .borrow_mut()
                .open(uri.clone(), language_id, text.to_owned());
        self.forward(event)
    }

    pub fn change_document(&mut self, uri: &Uri, changes: &[ContentChange]) -> Result<(), String> {
        let event = self.editor.documents.borrow_mut().change(uri, changes);
        self.forward(event)
    }

    pub fn save_document(&mut self, uri: &Uri) -> Result<(), String> {
        let event = self.editor.documents.borrow_mut().save(uri);
        self.forward(event)
    }

    pub fn close_document(&mut self, uri: &Uri) -> Result<(), String> {
        let event = self.editor.documents.borrow_mut().close(uri);
        self.editor
            .decorations
            .borrow_mut()
            .retain(|(_, decorated), _| *decorated != uri.to_string());
        self.forward(event)
    }

    /// The editor fired an activation event (startup finished, say):
    /// activates the extension if it declared it. Returns whether it did.
    pub fn fire_activation(&mut self, event: &ActivationEvent) -> Result<bool, HostError> {
        let activation = self.host.activate_on(event);
        serve(
            activation,
            &self.host,
            &mut self.notifications,
            &self.editor,
        )
    }

    /// Serves the runtime's notifications until `done` holds for the editor
    /// or `timeout` passes; returns whether it held. For what an extension
    /// does on its own time, such as a language server answering.
    pub fn wait_until(&mut self, timeout: Duration, done: impl Fn(&TestEditor) -> bool) -> bool {
        let start = std::time::Instant::now();
        loop {
            self.dispatch_ready();
            if done(&self.editor) {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Serves notifications until the extension has registered a provider
    /// of `kind` for the open document `uri`, or `timeout` passes.
    pub fn wait_for_provider(&mut self, timeout: Duration, kind: ProviderKind, uri: &Uri) -> bool {
        let Ok(document) = self.document(uri) else {
            return false;
        };
        let start = std::time::Instant::now();
        loop {
            pump(&self.host, &mut self.notifications, &self.editor);
            if self.host.has_provider(kind, &document) {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether the person trusts the workspace.
    pub fn set_workspace_trusted(&mut self, trusted: bool) -> Result<(), String> {
        self.host
            .set_workspace_trusted(trusted)
            .map_err(|error| error.to_string())
    }

    /// Sets the editor's settings (dotted keys: `{"prettier.semi": false}`).
    pub fn set_configuration(&mut self, values: serde_json::Value) -> Result<(), String> {
        self.host
            .set_configuration(values)
            .map_err(|error| error.to_string())
    }

    /// The document of the active text editor, or none.
    pub fn set_active_document(&mut self, uri: Option<&Uri>) -> Result<(), String> {
        self.host
            .set_active_document(uri)
            .map_err(|error| error.to_string())
    }

    /// Where the cursors are in the editor of `uri`, and what moved them.
    pub fn set_selections(
        &mut self,
        uri: &Uri,
        selections: &[Selection],
        kind: Option<SelectionChangeKind>,
    ) -> Result<(), String> {
        self.host
            .set_selections(uri, selections, kind)
            .map_err(|error| error.to_string())
    }

    /// The visible text editors show these documents.
    pub fn set_visible_documents(&mut self, uris: &[Uri]) -> Result<(), String> {
        self.host
            .set_visible_documents(uris)
            .map_err(|error| error.to_string())
    }

    /// The editor's tab groups.
    pub fn set_tab_groups(&mut self, groups: &[TabGroup]) -> Result<(), String> {
        self.host
            .set_tab_groups(groups)
            .map_err(|error| error.to_string())
    }

    /// Files were created, deleted or renamed.
    pub fn notify_files_changed(
        &mut self,
        operation: FileOperationKind,
        files: &[FileChange],
    ) -> Result<(), String> {
        self.host
            .notify_files_changed(operation, files)
            .map_err(|error| error.to_string())
    }

    /// Files are about to be created, deleted or renamed: the edit the
    /// extension's listeners asked for.
    pub fn will_change_files(
        &mut self,
        operation: FileOperationKind,
        files: &[FileChange],
    ) -> Result<Option<WorkspaceEdit>, HostError> {
        let request = self.host.will_change_files(operation, files);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    /// The open document `uri` is about to be saved: the edits the
    /// extension's listeners asked for.
    pub fn will_save(&mut self, uri: &Uri, reason: SaveReason) -> Result<Vec<TextEdit>, HostError> {
        let document = self.document(uri)?;
        let request = self.host.will_save(&document, reason);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    /// Answers a question the editor left open, then serves the runtime.
    pub fn answer(&mut self, ask_id: u64, answer: Answer) {
        self.editor
            .deferred
            .borrow_mut()
            .retain(|(id, _)| *id != ask_id);
        self.host.answer(ask_id, answer);
    }

    /// Sets the workspace folders, and tells the extension.
    pub fn set_workspace_folders(&mut self, folders: Vec<(Uri, String)>) -> Result<(), String> {
        let mut store = self.editor.documents.borrow_mut();
        store.set_folders(folders);
        self.host
            .set_workspace_folders(store.folders())
            .map_err(|error| error.to_string())
    }

    /// Runs any `ExtensionHost` request to completion while serving the
    /// runtime's notifications: `host.call(|h| Box::pin(h.provide_references(..)))`.
    /// For the language features that have no method of their own here.
    pub fn call<'a, T>(
        &'a mut self,
        make: impl FnOnce(
            &'a ExtensionHost,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
    ) -> T {
        let Self {
            host,
            notifications,
            editor,
        } = self;
        let request = make(host);
        serve(request, host, notifications, editor)
    }

    /// A copy of the open document `uri`, as the editor would hand it to
    /// `ExtensionHost::provide_*`.
    pub fn document_snapshot(&self, uri: &Uri) -> Result<TextDocument, HostError> {
        self.document(uri)
    }

    fn document(&self, uri: &Uri) -> Result<TextDocument, HostError> {
        self.editor
            .documents
            .borrow()
            .get(uri)
            .cloned()
            .ok_or_else(|| HostError::Runtime(format!("document is not open: {uri}")))
    }

    /// Completions for the open document `uri`.
    pub fn provide_completion(
        &mut self,
        uri: &Uri,
        position: Position,
        trigger_character: Option<&str>,
    ) -> Result<CompletionList, HostError> {
        let document = self.document(uri)?;
        let request = self
            .host
            .provide_completion(&document, position, trigger_character);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    /// What the provider that offered `item` adds to it.
    pub fn resolve_completion(
        &mut self,
        item: &CompletionItem,
    ) -> Result<CompletionItem, HostError> {
        let request = self.host.resolve_completion(item);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    pub fn provide_hover(
        &mut self,
        uri: &Uri,
        position: Position,
    ) -> Result<Vec<Hover>, HostError> {
        let document = self.document(uri)?;
        let request = self.host.provide_hover(&document, position);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    pub fn provide_definition(
        &mut self,
        uri: &Uri,
        position: Position,
    ) -> Result<Vec<Location>, HostError> {
        let document = self.document(uri)?;
        let request = self.host.provide_definition(&document, position);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    pub fn provide_formatting(
        &mut self,
        uri: &Uri,
        options: FormattingOptions,
    ) -> Result<Option<Vec<TextEdit>>, HostError> {
        let document = self.document(uri)?;
        let request = self.host.provide_formatting(&document, options);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    pub fn provide_range_formatting(
        &mut self,
        uri: &Uri,
        range: Range,
        options: FormattingOptions,
    ) -> Result<Option<Vec<TextEdit>>, HostError> {
        let document = self.document(uri)?;
        let request = self
            .host
            .provide_range_formatting(&document, range, options);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    pub fn provide_code_actions(
        &mut self,
        uri: &Uri,
        range: Range,
        only: &[&str],
    ) -> Result<Vec<CodeAction>, HostError> {
        let document = self.document(uri)?;
        let request = self.host.provide_code_actions(&document, range, only);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    fn forward(&self, event: Result<DocumentEvent, StoreError>) -> Result<(), String> {
        let event = event.map_err(|error| error.to_string())?;
        self.host
            .notify_document(&event)
            .map_err(|error| error.to_string())
    }

    /// Applies the notifications received so far to the editor.
    pub fn dispatch_ready(&mut self) {
        pump(&self.host, &mut self.notifications, &self.editor);
    }

    pub fn activate(&mut self) -> Result<(), HostError> {
        let request = self.host.activate();
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    /// Runs a command with arguments, as an editor does for a code action's
    /// command. (Activates the extension first, if the command's
    /// `onCommand` event does.)
    pub fn execute_command_with(
        &mut self,
        command: &str,
        arguments: Vec<serde_json::Value>,
    ) -> Result<(), HostError> {
        let event = ActivationEvent::OnCommand(command.to_owned());
        let activation = self.host.activate_on(&event);
        serve(
            activation,
            &self.host,
            &mut self.notifications,
            &self.editor,
        )?;
        let request = self.host.execute_command_with(command, arguments);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    /// Runs a command and gives back what it returned (JSON data only).
    pub fn execute_command_returning(
        &mut self,
        command: &str,
        arguments: Vec<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, HostError> {
        let event = ActivationEvent::OnCommand(command.to_owned());
        let activation = self.host.activate_on(&event);
        serve(
            activation,
            &self.host,
            &mut self.notifications,
            &self.editor,
        )?;
        let request = self.host.execute_command_returning(command, arguments);
        serve(request, &self.host, &mut self.notifications, &self.editor)
    }

    pub fn execute_command(&mut self, command: &str) -> Result<(), HostError> {
        let event = ActivationEvent::OnCommand(command.to_owned());
        let activation = self.host.activate_on(&event);
        serve(
            activation,
            &self.host,
            &mut self.notifications,
            &self.editor,
        )?;
        let request = self.host.execute_command(command);
        serve(request, &self.host, &mut self.notifications, &self.editor)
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

/// Applies the notifications received so far to `editor`, then tells the
/// runtime about the document changes the editor made on its own.
fn pump(host: &ExtensionHost, notifications: &mut Notifications, editor: &TestEditor) {
    while notifications.dispatch_ready(editor) {}
    let unreported: Vec<_> = editor.unreported.borrow_mut().drain(..).collect();
    for event in unreported {
        let _ = host.notify_document(&event);
    }
}

/// Runs `request` to completion while serving the runtime's notifications,
/// as an IDE's UI thread would: a command that awaits `applyEdit` only
/// finishes once the editor has answered it.
fn serve<T>(
    request: impl std::future::Future<Output = T>,
    host: &ExtensionHost,
    notifications: &mut Notifications,
    editor: &TestEditor,
) -> T {
    use futures::future::{select, Either};
    let mut request = Box::pin(request);
    let result = loop {
        match block_on(select(request, Delay::new(Duration::from_millis(5)))) {
            Either::Left((result, _)) => break result,
            Either::Right(((), pending)) => {
                request = pending;
                pump(host, notifications, editor);
            }
        }
    };
    pump(host, notifications, editor);
    result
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
