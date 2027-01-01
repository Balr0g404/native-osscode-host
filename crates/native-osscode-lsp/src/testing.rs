//! Tests over LSP (docs/EDITOR-PROTOCOL.md, "Tests"). An editor with a list
//! of tests opts in and gets them (`osscode/testController`, `osscode/tests`,
//! `osscode/testRun`). Any other gets what LSP has: a lens over each test that
//! runs it, a diagnostic where one failed, the progress of the run, and what
//! the tests print in the log.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use native_osscode_api::status::{Progress, ProgressLocation};
use native_osscode_api::testing::{
    Test, TestController, TestEvent, TestMessage, TestProfile, TestProfileKind, TestState,
};
use native_osscode_api::workspace::features::CodeLens;
use native_osscode_api::workspace::language::{Command, Diagnostic, DiagnosticSeverity};
use native_osscode_api::workspace::{Range, Uri};
use serde_json::{json, Value};

use crate::convert::range_json;
use crate::hub::{lock, Hub, SessionHandle};

/// The command of the lenses: `[extension, controller, test]`.
pub(crate) const RUN: &str = "osscode.tests.run";
/// Every test there is.
pub(crate) const RUN_ALL: &str = "osscode.tests.runAll";
pub(crate) const COMMANDS: [&str; 2] = [RUN, RUN_ALL];

/// Tests kept, all extensions together.
const MAX_TESTS: usize = 200_000;
/// Diagnostics for one test that failed.
const MAX_FAILURES: usize = 20;

/// Changes within this time ask for the lenses again once.
const REFRESH_DELAY: Duration = Duration::from_millis(200);

/// An extension and the id of one of its controllers.
type Name = (String, String);

#[derive(Default)]
struct Known {
    state: TestController,
    tests: HashMap<String, Test>,
    /// By test: how it went the last time.
    results: HashMap<String, Outcome>,
    /// What was asked to be looked for: `None`, the first tests.
    resolved: HashSet<Option<String>>,
}

struct Outcome {
    state: TestState,
    messages: Vec<TestMessage>,
    /// The extension said it is of another time.
    outdated: bool,
}

struct Run {
    name: Option<String>,
    total: HashSet<String>,
    done: HashSet<String>,
    failed: HashSet<String>,
}

/// The tests there are, and the runs that are not over.
#[derive(Default)]
pub(crate) struct Tests {
    controllers: BTreeMap<Name, Known>,
    runs: HashMap<(String, String), Run>,
}

fn ended(state: TestState) -> bool {
    !matches!(state, TestState::Queued | TestState::Running)
}

fn state_name(state: TestState) -> &'static str {
    match state {
        TestState::Queued => "queued",
        TestState::Running => "running",
        TestState::Passed => "passed",
        TestState::Failed => "failed",
        TestState::Errored => "errored",
        TestState::Skipped => "skipped",
    }
}

fn kind_name(kind: TestProfileKind) -> &'static str {
    match kind {
        TestProfileKind::Run => "run",
        TestProfileKind::Debug => "debug",
        TestProfileKind::Coverage => "coverage",
    }
}

/// Without the fields that say nothing.
fn compact(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|_, field| !field.is_null());
    }
    value
}

fn controller_json(extension: &str, id: &str, state: Option<&TestController>) -> Value {
    let state = state.map(|state| {
        let profiles: Vec<Value> = state
            .profiles
            .iter()
            .map(|profile| {
                compact(json!({
                    "profile": profile.key,
                    "label": profile.label,
                    "kind": kind_name(profile.kind),
                    "default": profile.default,
                    "tag": profile.tag,
                }))
            })
            .collect();
        json!({
            "label": state.label,
            "refreshes": state.refreshes,
            "resolves": state.resolves,
            "profiles": profiles,
        })
    });
    json!({ "extension": extension, "controller": id, "state": state })
}

fn test_json(test: &Test) -> Value {
    compact(json!({
        "test": test.key,
        "parent": test.parent,
        "label": test.label,
        "uri": test.uri.as_ref().map(Uri::to_string),
        "range": test.range.map(range_json),
        "description": test.description,
        "sortText": test.sort,
        "error": test.error,
        "tags": test.tags,
        "busy": test.busy,
        "resolves": test.resolves,
    }))
}

fn tests_json(extension: &str, id: &str, tests: &[Test], removed: &[String]) -> Value {
    json!({
        "extension": extension,
        "controller": id,
        "tests": tests.iter().map(test_json).collect::<Vec<_>>(),
        "removed": removed,
    })
}

fn event_json(event: &TestEvent) -> Value {
    compact(match event {
        TestEvent::Begin { name } => json!({ "kind": "begin", "name": name }),
        TestEvent::State {
            test,
            state,
            duration,
            messages,
        } => {
            let messages: Vec<Value> = messages
                .iter()
                .map(|message| {
                    compact(json!({
                        "message": message.text,
                        "expected": message.expected,
                        "actual": message.actual,
                        "uri": message.uri.as_ref().map(Uri::to_string),
                        "range": message.range.map(range_json),
                    }))
                })
                .collect();
            json!({
                "kind": "state",
                "test": test,
                "state": state_name(*state),
                "duration": duration,
                "messages": (!messages.is_empty()).then_some(messages),
            })
        }
        TestEvent::Output {
            text,
            test,
            uri,
            range,
        } => json!({
            "kind": "output",
            "text": text,
            "test": test,
            "uri": uri.as_ref().map(Uri::to_string),
            "range": range.map(range_json),
        }),
        TestEvent::End => json!({ "kind": "end" }),
    })
}

/// The collection of the diagnostics of a controller. No extension can have
/// one with this name.
fn collection(id: &str) -> String {
    format!("\0tests/{id}")
}

impl Known {
    /// The profile to run `test` with when the person chose none.
    fn profile(&self, kind: TestProfileKind, test: Option<&Test>) -> Option<&TestProfile> {
        let fits = |profile: &&TestProfile| {
            profile.kind == kind
                && match (&profile.tag, test) {
                    (Some(tag), Some(test)) => test.tags.contains(tag),
                    _ => true,
                }
        };
        let mut all = self.state.profiles.iter().filter(fits);
        all.clone()
            .find(|profile| profile.default)
            .or_else(|| all.next())
    }

    fn failures_in(&self, uri: &Uri) -> Vec<Diagnostic> {
        let mut found: Vec<Diagnostic> = self
            .results
            .iter()
            .filter(|(_, outcome)| matches!(outcome.state, TestState::Failed | TestState::Errored))
            .flat_map(|(_, outcome)| outcome.messages.iter().take(MAX_FAILURES))
            .filter(|message| message.uri.as_ref() == Some(uri))
            .filter_map(|message| {
                let mut text = message.text.clone();
                if let (Some(expected), Some(actual)) = (&message.expected, &message.actual) {
                    text.push_str(&format!("\nexpected: {expected}\nactual: {actual}"));
                }
                Some(Diagnostic {
                    range: message.range?,
                    message: text,
                    severity: DiagnosticSeverity::Error,
                    source: Some(self.state.label.clone()),
                    code: None,
                    tags: Vec::new(),
                })
            })
            .collect();
        found.sort_by_key(|diagnostic| {
            let Range { start, .. } = diagnostic.range;
            (start.line, start.character)
        });
        found
    }

    /// The documents the messages of `tests` are in.
    fn places<'a>(&self, tests: impl IntoIterator<Item = &'a String>) -> HashSet<Uri> {
        tests
            .into_iter()
            .filter_map(|test| self.results.get(test))
            .flat_map(|outcome| &outcome.messages)
            .filter_map(|message| message.uri.clone())
            .collect()
    }
}

impl Tests {
    pub(crate) fn controllers_of(&self, extension: &str) -> Vec<String> {
        self.controllers
            .keys()
            .filter(|(owner, _)| owner == extension)
            .map(|(_, id)| id.clone())
            .collect()
    }

    /// A lens over each test of the document that can be run.
    fn lenses(&self, uri: &Uri) -> Vec<CodeLens> {
        let mut lenses = Vec::new();
        for ((extension, id), known) in &self.controllers {
            let groups: HashSet<&String> = known
                .tests
                .values()
                .filter_map(|test| test.parent.as_ref())
                .collect();
            for test in known.tests.values() {
                let (Some(range), true) = (test.range, test.uri.as_ref() == Some(uri)) else {
                    continue;
                };
                if known.profile(TestProfileKind::Run, Some(test)).is_none() {
                    continue;
                }
                let mark = match known.results.get(&test.key) {
                    Some(outcome) if !outcome.outdated => match outcome.state {
                        TestState::Passed => "✓",
                        TestState::Failed | TestState::Errored => "✗",
                        TestState::Queued | TestState::Running => "…",
                        TestState::Skipped => "▷",
                    },
                    _ => "▶",
                };
                let what = if groups.contains(&test.key) {
                    "Run tests"
                } else {
                    "Run test"
                };
                lenses.push(CodeLens {
                    range,
                    command: Some(Command {
                        title: format!("{mark} {what}"),
                        command: RUN.to_string(),
                        arguments: vec![json!(extension), json!(id), json!(test.key)],
                    }),
                });
            }
        }
        lenses.sort_by_key(|lens| (lens.range.start.line, lens.range.start.character));
        lenses
    }

    /// What was not looked for yet, and may have tests of the document: the
    /// first tests of each controller, and the groups whose place holds it.
    fn take_unresolved(&mut self, uri: &Uri) -> Vec<(Name, Option<String>)> {
        let wanted = uri.to_string();
        let mut found = Vec::new();
        for (name, known) in &mut self.controllers {
            if known.state.resolves && known.resolved.insert(None) {
                found.push((name.clone(), None));
            }
            for test in known.tests.values() {
                let holds = test.resolves
                    && test.uri.as_ref().is_some_and(|place| {
                        let place = place.to_string();
                        wanted
                            .strip_prefix(place.trim_end_matches('/'))
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                    });
                if holds && known.resolved.insert(Some(test.key.clone())) {
                    found.push((name.clone(), Some(test.key.clone())));
                }
            }
        }
        found
    }

    /// All there is, for a client that comes.
    fn all(&self) -> Vec<(&'static str, Value)> {
        let mut all = Vec::new();
        for ((extension, id), known) in &self.controllers {
            let state = controller_json(extension, id, Some(&known.state));
            all.push(("osscode/testController", state));
            // Each after its parent.
            let mut children: HashMap<Option<&String>, Vec<&Test>> = HashMap::new();
            for test in known.tests.values() {
                children.entry(test.parent.as_ref()).or_default().push(test);
            }
            let mut ordered = Vec::new();
            let mut next = vec![None];
            while let Some(parent) = next.pop() {
                for test in children.remove(&parent).unwrap_or_default() {
                    next.push(Some(&test.key));
                    ordered.push(test.clone());
                }
            }
            if !ordered.is_empty() {
                all.push(("osscode/tests", tests_json(extension, id, &ordered, &[])));
            }
        }
        all
    }
}

impl Hub {
    /// A test controller of extension `id` as it is now, or its end.
    pub fn set_test_controller(
        self: &Arc<Self>,
        id: &str,
        controller: &str,
        state: Option<&TestController>,
    ) {
        let Some(state) = state else {
            self.forget_tests(id, controller);
            self.refresh_lenses();
            return;
        };
        let name = (id.to_string(), controller.to_string());
        let mut tests = lock(&self.tests);
        tests.controllers.entry(name).or_default().state = state.clone();
        self.tell_tests(
            "osscode/testController",
            &controller_json(id, controller, Some(state)),
        );
        drop(tests);
        self.refresh_lenses();
    }

    /// A controller is gone: its tests, its failures and its runs with it.
    pub(crate) fn forget_tests(&self, id: &str, controller: &str) {
        let places = {
            let mut tests = lock(&self.tests);
            let name = (id.to_string(), controller.to_string());
            let Some(known) = tests.controllers.remove(&name) else {
                return;
            };
            self.tell_tests(
                "osscode/testController",
                &controller_json(id, controller, None),
            );
            known.places(known.results.keys())
        };
        self.show_failures(id, controller, places);
    }

    pub fn change_tests(
        self: &Arc<Self>,
        id: &str,
        controller: &str,
        changed: &[Test],
        removed: &[String],
    ) {
        let places = {
            let mut tests = lock(&self.tests);
            let count: usize = tests
                .controllers
                .values()
                .map(|known| known.tests.len())
                .sum();
            let name = (id.to_string(), controller.to_string());
            let Some(known) = tests.controllers.get_mut(&name) else {
                return;
            };
            let places = known.places(removed);
            for key in removed {
                known.tests.remove(key);
                known.results.remove(key);
                known.resolved.remove(&Some(key.clone()));
            }
            let room = MAX_TESTS.saturating_sub(count);
            let kept = &changed[..changed.len().min(room)];
            for test in kept {
                known.tests.insert(test.key.clone(), test.clone());
            }
            self.tell_tests("osscode/tests", &tests_json(id, controller, kept, removed));
            places
        };
        self.show_failures(id, controller, places);
        self.refresh_lenses();
    }

    /// What happens in a run.
    pub fn test_run(self: &Arc<Self>, id: &str, controller: &str, run: &str, event: &TestEvent) {
        let task = (id.to_string(), run.to_string());
        let mut places = HashSet::new();
        let mut progress = None;
        {
            let mut tests = lock(&self.tests);
            let Tests { controllers, runs } = &mut *tests;
            let name = (id.to_string(), controller.to_string());
            match event {
                TestEvent::Begin { name } => {
                    let run = Run {
                        name: name.clone(),
                        total: HashSet::new(),
                        done: HashSet::new(),
                        failed: HashSet::new(),
                    };
                    runs.insert(task, run);
                    progress = Some(Progress::Begin {
                        title: Some(match name {
                            Some(name) => format!("Tests: {name}"),
                            None => "Tests".to_string(),
                        }),
                        location: ProgressLocation::Window,
                        cancellable: true,
                        message: None,
                        percentage: None,
                    });
                }
                TestEvent::State {
                    test,
                    state,
                    messages,
                    ..
                } => {
                    if let Some(run) = runs.get_mut(&task) {
                        run.total.insert(test.clone());
                        if ended(*state) && run.done.insert(test.clone()) {
                            if matches!(state, TestState::Failed | TestState::Errored) {
                                run.failed.insert(test.clone());
                            }
                            progress = Some(Progress::Report {
                                message: Some(run.summary()),
                                percentage: None,
                            });
                        }
                    }
                    if let Some(known) = controllers.get_mut(&name) {
                        places = known.places([test]);
                        places.extend(messages.iter().filter_map(|message| message.uri.clone()));
                        let outcome = Outcome {
                            state: *state,
                            messages: messages.clone(),
                            outdated: false,
                        };
                        known.results.insert(test.clone(), outcome);
                    }
                }
                TestEvent::Output { .. } => {}
                TestEvent::End => {
                    let run = runs.remove(&task);
                    // What did not end did not run.
                    if let (Some(run), Some(known)) = (&run, controllers.get_mut(&name)) {
                        known.results.retain(|test, outcome| {
                            ended(outcome.state) || !run.total.contains(test)
                        });
                    }
                    if let Some(run) = run {
                        self.say_outcome(id, &run);
                        progress = Some(Progress::End);
                    }
                }
            }
            self.tell_tests(
                "osscode/testRun",
                &json!({
                    "extension": id,
                    "controller": controller,
                    "run": run,
                    "event": event_json(event),
                }),
            );
        }
        match event {
            TestEvent::Output { text, .. } => self.log_test(id, text),
            TestEvent::State { messages, .. } => {
                // The others are diagnostics.
                let nowhere = messages
                    .iter()
                    .filter(|message| message.uri.is_none() || message.range.is_none());
                for message in nowhere {
                    self.log_test(id, &message.text);
                }
            }
            _ => {}
        }
        if let Some(progress) = progress {
            self.progress(id, &format!("{PROGRESS}{controller}/{run}"), &progress);
        }
        if !matches!(event, TestEvent::Output { .. }) {
            self.show_failures(id, controller, places);
            self.refresh_lenses();
        }
    }

    pub fn outdate_tests(
        self: &Arc<Self>,
        id: &str,
        controller: &str,
        outdated: Option<&[String]>,
    ) {
        {
            let mut tests = lock(&self.tests);
            let name = (id.to_string(), controller.to_string());
            let Some(known) = tests.controllers.get_mut(&name) else {
                return;
            };
            for (test, outcome) in &mut known.results {
                outcome.outdated |= outdated.is_none_or(|outdated| outdated.contains(test));
            }
            self.tell_tests(
                "osscode/testsOutdated",
                &compact(json!({ "extension": id, "controller": controller, "tests": outdated })),
            );
        }
        self.refresh_lenses();
    }

    fn log_test(&self, id: &str, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.tell_others(
            "window/logMessage",
            &json!({ "type": 4, "message": format!("[{id} / tests] {}", text.trim_end()) }),
        );
    }

    /// Tells the clients that show tests.
    fn tell_tests(&self, method: &str, params: &Value) {
        for session in self.sessions() {
            if session.shows_tests.load(Ordering::SeqCst) {
                session.output.notify(method, params.clone());
            }
        }
    }

    /// Tells the clients that do not.
    fn tell_others(&self, method: &str, params: &Value) {
        for session in self.sessions() {
            if !session.shows_tests.load(Ordering::SeqCst) {
                session.output.notify(method, params.clone());
            }
        }
    }

    /// Has the clients ask for the lenses again, in a moment.
    fn refresh_lenses(self: &Arc<Self>) {
        if self.refreshing_lenses.swap(true, Ordering::SeqCst) {
            return;
        }
        let hub = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(REFRESH_DELAY);
            let Some(hub) = hub.upgrade() else {
                return;
            };
            hub.refreshing_lenses.store(false, Ordering::SeqCst);
            for session in hub.sessions() {
                if session.refreshes_lenses.load(Ordering::SeqCst) {
                    session.request_and_forget("workspace/codeLens/refresh", Value::Null);
                }
            }
        });
    }

    /// Shows the failures in these documents as they are now.
    fn show_failures(&self, id: &str, controller: &str, places: HashSet<Uri>) {
        for uri in places {
            let name = (id.to_string(), controller.to_string());
            let failures = lock(&self.tests)
                .controllers
                .get(&name)
                .map(|known| known.failures_in(&uri))
                .unwrap_or_default();
            self.set_diagnostics(id, &collection(controller), &uri, &failures);
        }
    }

    /// Says how a run went to the clients that do not show it.
    fn say_outcome(&self, id: &str, run: &Run) {
        if run.done.is_empty() {
            return;
        }
        let name = run.name.as_deref().unwrap_or("Tests");
        self.tell_others(
            "window/showMessage",
            &json!({
                    "type": if run.failed.is_empty() { 3 } else { 1 },
                    "message": format!("{id}: {name}: {}", run.summary()),
            }),
        );
    }

    /// The lenses over the tests of a document. Looks for tests that were not
    /// yet: the lenses are asked for again when some are found.
    pub(crate) fn test_lenses(&self, uri: &Uri) -> Vec<CodeLens> {
        let (lenses, resolve) = {
            let mut tests = lock(&self.tests);
            (tests.lenses(uri), tests.take_unresolved(uri))
        };
        for ((extension, controller), test) in resolve {
            if let Some(hosted) = self.host_of(&extension) {
                hosted.host.resolve_tests(&controller, test.as_deref()).ok();
            }
        }
        lenses
    }

    /// Runs tests, all of them without `include`, with this profile or the
    /// usual one. The key of the run; `None`: there is no way to run them.
    pub fn run_tests(
        &self,
        id: &str,
        controller: &str,
        profile: Option<&str>,
        include: Option<Vec<String>>,
        exclude: Vec<String>,
    ) -> Option<String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let profile = {
            let tests = lock(&self.tests);
            let known = tests
                .controllers
                .get(&(id.to_string(), controller.to_string()))?;
            match profile {
                Some(profile) => profile.to_string(),
                None => {
                    let test = include
                        .as_ref()
                        .and_then(|include| known.tests.get(include.first()?));
                    known.profile(TestProfileKind::Run, test)?.key.clone()
                }
            }
        };
        let run = format!("r{}", NEXT.fetch_add(1, Ordering::Relaxed));
        self.host_of(id)?
            .host
            .run_tests(controller, &run, &profile, include, exclude)
            .ok()?;
        Some(run)
    }

    /// One of [`COMMANDS`].
    pub(crate) fn run_test_command(&self, command: &str, arguments: &[Value]) -> bool {
        if command == RUN_ALL {
            let names: Vec<Name> = lock(&self.tests).controllers.keys().cloned().collect();
            let mut any = false;
            for (id, controller) in names {
                any |= self
                    .run_tests(&id, &controller, None, None, Vec::new())
                    .is_some();
            }
            return any;
        }
        let text = |index: usize| arguments.get(index).and_then(Value::as_str);
        let (Some(id), Some(controller), Some(test)) = (text(0), text(1), text(2)) else {
            return false;
        };
        self.run_tests(id, controller, None, Some(vec![test.to_string()]), vec![])
            .is_some()
    }

    /// `session` shows tests from now on.
    pub(crate) fn start_showing_tests(&self, session: &SessionHandle) {
        // Held, so that the client hears of each one once.
        let tests = lock(&self.tests);
        for (method, params) in tests.all() {
            session.output.notify(method, params);
        }
        session.shows_tests.store(true, Ordering::SeqCst);
    }
}

/// How the key of a run's progress begins. Those of extensions are numbers.
const PROGRESS: &str = "tests/";

/// The controller and the run of a progress that is one.
pub(crate) fn run_of_progress(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(PROGRESS)?.rsplit_once('/')
}

impl Run {
    fn summary(&self) -> String {
        let (done, failed) = (self.done.len(), self.failed.len());
        let mut text = format!("{done}/{} done", self.total.len());
        if failed > 0 {
            text.push_str(&format!(", {failed} failed"));
        }
        text
    }
}
