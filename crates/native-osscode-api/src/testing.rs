//! The tests extensions find and run (`tests.createTestController`).

use native_osscode_workspace::{Range, Uri};

/// What finds and runs the tests of a kind, without its tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestController {
    pub label: String,
    /// `ExtensionHost::refresh_tests` has it look for its tests again.
    pub refreshes: bool,
    /// `ExtensionHost::resolve_tests` has it look for its first tests.
    pub resolves: bool,
    /// The ways to run its tests.
    pub profiles: Vec<TestProfile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestProfileKind {
    Run,
    Debug,
    Coverage,
}

/// A way to run tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestProfile {
    pub key: String,
    pub label: String,
    pub kind: TestProfileKind,
    /// Used when the person does not choose one.
    pub default: bool,
    /// It runs the tests that have this tag only.
    pub tag: Option<String>,
    /// It can run tests again each time the code changes.
    pub continuous: bool,
}

/// A test, or a group of tests. Its key stays the same when the extension
/// finds it again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Test {
    pub key: String,
    /// The key of the group it is in; `None`: one of the first.
    pub parent: Option<String>,
    pub label: String,
    pub uri: Option<Uri>,
    pub range: Option<Range>,
    pub description: Option<String>,
    /// What to sort it by among its siblings, instead of its label.
    pub sort: Option<String>,
    /// Why the extension could not load it.
    pub error: Option<String>,
    pub tags: Vec<String>,
    /// The extension is looking for its children.
    pub busy: bool,
    /// `ExtensionHost::resolve_tests` has its children looked for.
    pub resolves: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestState {
    Queued,
    Running,
    Passed,
    Failed,
    /// It could not run.
    Errored,
    Skipped,
}

/// Why a test failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestMessage {
    /// Text, or Markdown.
    pub text: String,
    pub expected: Option<String>,
    pub actual: Option<String>,
    pub uri: Option<Uri>,
    pub range: Option<Range>,
}

/// What happens in a run.
#[derive(Debug, Clone, PartialEq)]
pub enum TestEvent {
    Begin {
        name: Option<String>,
    },
    State {
        test: String,
        state: TestState,
        /// In milliseconds.
        duration: Option<f64>,
        messages: Vec<TestMessage>,
    },
    /// What the tests print, as for a terminal: colors, `\r\n`.
    Output {
        text: String,
        test: Option<String>,
        uri: Option<Uri>,
        range: Option<Range>,
    },
    End,
}

/// The tests of extensions. A controller is named by its id.
pub trait TestingHost {
    /// The controller as it is now; `None`: it is gone, its tests with it.
    fn set_test_controller(&self, controller: &str, state: Option<&TestController>);
    /// Tests that are new or changed, each after its parent, and the keys of
    /// those that are gone.
    fn change_tests(&self, controller: &str, tests: &[Test], removed: &[String]);
    /// What happens in run `run`: one that `ExtensionHost::run_tests` started,
    /// or the extension.
    fn test_run(&self, controller: &str, run: &str, event: &TestEvent);
    /// The results of these tests, or of all, are of another time.
    fn outdate_tests(&self, controller: &str, tests: Option<&[String]>);
}

/// A [`TestingHost`] that shows nothing: the default.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTesting;

impl TestingHost for NoTesting {
    fn set_test_controller(&self, _: &str, _: Option<&TestController>) {}
    fn change_tests(&self, _: &str, _: &[Test], _: &[String]) {}
    fn test_run(&self, _: &str, _: &str, _: &TestEvent) {}
    fn outdate_tests(&self, _: &str, _: Option<&[String]>) {}
}
