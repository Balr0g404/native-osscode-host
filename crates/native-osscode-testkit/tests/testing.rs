//! Tests that extensions find and run (`fixtures/testing`), under both
//! runtimes.

use native_osscode_api::testing::{TestEvent, TestProfileKind, TestState};
use native_osscode_api::workspace::store::ContentChange;
use native_osscode_api::workspace::{Position, Range, Uri};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::time::Duration;
use TestState::*;

const LONG: Duration = Duration::from_secs(10);
const SUMS: &str = "\
# small
1 + 1 = 2
0 + 2 = 2
2 + 2 = 5
# odd
1 + 2 = ?
1 + 3 = x
";

fn run(host: &mut TestHost, what: &str) -> Value {
    host.execute_command_returning("testing.run", vec![json!(what)])
        .unwrap()
        .unwrap_or_default()
}

/// The extension, with a file of tests open and found.
fn start(runtime: &dyn ExtensionRuntime, text: &str) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "testing").unwrap();
    host.activate().unwrap();
    let uri = Uri::parse("file:///w/a.sums").unwrap();
    host.open_document(&uri, "plaintext", text).unwrap();
    let last = text.lines().last().unwrap();
    assert!(host.wait_until(LONG, |editor| editor.testing().key(last).is_some()));
    host
}

fn key(host: &TestHost, label: &str) -> String {
    host.editor().testing().key(label).unwrap()
}

/// Runs tests and waits for the end.
fn run_tests(host: &mut TestHost, run: &str, include: Option<&[&str]>, exclude: &[&str]) {
    let keys =
        |labels: &[&str]| -> Vec<String> { labels.iter().map(|label| key(host, label)).collect() };
    let (include, exclude) = (include.map(keys), keys(exclude));
    host.host()
        .run_tests("sums", run, "1", include, exclude)
        .unwrap();
    assert!(host.wait_until(LONG, |editor| editor.testing().ended(run)));
}

fn tests_are_found_and_keep_their_keys(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime, SUMS);
    let (small, sum) = {
        let log = host.editor().testing();
        let controller = &log.controllers["sums"];
        assert_eq!(controller.label, "Sums");
        assert!(controller.refreshes && controller.resolves);
        let profiles: Vec<_> = controller
            .profiles
            .iter()
            .map(|profile| (&*profile.label, profile.kind, profile.default, &profile.tag))
            .collect();
        assert_eq!(
            profiles,
            [
                ("Run", TestProfileKind::Run, true, &None),
                ("Slow", TestProfileKind::Run, false, &Some("slow".into())),
            ]
        );
        assert_eq!(log.tests.len(), 8);
        let file = &log.tests[&log.key("a.sums").unwrap()];
        assert!(file.resolves && file.parent.is_none());
        let group = &log.tests[&log.key("small").unwrap()];
        assert_eq!(group.parent.as_ref(), Some(&file.key));
        let sum = &log.tests[&log.key("0 + 2 = 2").unwrap()];
        assert_eq!(sum.parent.as_ref(), Some(&group.key));
        assert_eq!(sum.tags, ["slow"]);
        assert_eq!(sum.sort.as_deref(), Some("0002"));
        assert_eq!(sum.uri, Uri::parse("file:///w/a.sums").ok());
        assert_eq!(
            sum.range.unwrap(),
            Range {
                start: Position {
                    line: 2,
                    character: 0
                },
                end: Position {
                    line: 2,
                    character: 9
                }
            }
        );
        (group.key.clone(), sum.key.clone())
    };

    // Found again by other items, on another line.
    let uri = Uri::parse("file:///w/a.sums").unwrap();
    let whole = ContentChange {
        range: None,
        text: "# small\n0 + 2 = 2".into(),
    };
    host.change_document(&uri, &[whole]).unwrap();
    assert!(host.wait_until(LONG, |editor| editor.testing().tests.len() == 3));
    assert_eq!(key(&host, "small"), small);
    assert_eq!(key(&host, "0 + 2 = 2"), sum);
    let line = host.editor().testing().tests[&sum]
        .range
        .unwrap()
        .start
        .line;
    assert_eq!(line, 1);

    host.host().resolve_tests("sums", None).unwrap();
    host.host().resolve_tests("sums", None).unwrap();
    let file = key(&host, "a.sums");
    host.host().resolve_tests("sums", Some(&file)).unwrap();
    assert!(host.wait_until(LONG, |editor| !editor.testing().tests[&file].resolves));
    host.host().refresh_tests("sums").unwrap();
    host.host().refresh_tests("nobodys").unwrap();
    // Each is looked for once.
    assert_eq!(
        run(&mut host, "handled"),
        json!(["all", "a.sums", "refresh"])
    );
    assert!(host.wait_until(LONG, |editor| editor.testing().tests[&file].resolves));

    run(&mut host, "rename");
    assert!(host.wait_until(LONG, |editor| {
        let controller = &editor.testing().controllers["sums"];
        controller.label == "Additions" && controller.profiles.len() == 1
    }));
    run(&mut host, "dispose");
    assert!(host.wait_until(LONG, |editor| editor.testing().controllers.is_empty()));
}

fn a_run_tells_how_each_test_went(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime, SUMS);
    run_tests(&mut host, "1", None, &["0 + 2 = 2"]);
    {
        let log = host.editor().testing();
        let states = |label: &str| log.states("1", &log.key(label).unwrap());
        assert_eq!(states("1 + 1 = 2"), [Queued, Running, Passed]);
        assert_eq!(states("2 + 2 = 5"), [Queued, Running, Failed]);
        assert_eq!(states("1 + 2 = ?"), [Queued, Running, Skipped]);
        assert_eq!(states("1 + 3 = x"), [Queued, Running, Errored]);
        assert!(states("0 + 2 = 2").is_empty());
        assert_eq!(
            log.events[0].1,
            TestEvent::Begin {
                name: Some("Run".into())
            }
        );
        let failed = log.key("2 + 2 = 5").unwrap();
        let (message, took) = log
            .events
            .iter()
            .find_map(|(_, event)| match event {
                TestEvent::State {
                    test,
                    state: Failed,
                    messages,
                    duration,
                } if *test == failed => Some((messages[0].clone(), *duration)),
                _ => None,
            })
            .unwrap();
        assert_eq!(took, Some(3.0));
        assert_eq!(message.text, "Wrong sum");
        assert_eq!(
            (message.expected.as_deref(), message.actual.as_deref()),
            (Some("4"), Some("5"))
        );
        // The test's place, as the message has none.
        assert_eq!(message.range.unwrap().start.line, 3);
        assert!(log.events.iter().any(|(_, event)| matches!(
            event,
            TestEvent::Output { text, test, .. }
                if text == "2 + 2 is 4\r\n" && test.as_ref() == Some(&failed)
        )));
    }
    run_tests(&mut host, "2", Some(&["small"]), &["2 + 2 = 5"]);
    assert_eq!(
        run(&mut host, "handled"),
        json!([
            ["Run", ["all"], ["0 + 2 = 2"]],
            ["Run", ["small"], ["2 + 2 = 5"]]
        ])
    );

    // A handler that fails, and a profile there is not.
    host.host()
        .run_tests("sums", "3", "2", None, Vec::new())
        .unwrap();
    host.host()
        .run_tests("sums", "4", "9", None, Vec::new())
        .unwrap();
    assert!(host.wait_until(LONG, |editor| {
        let log = editor.testing();
        log.ended("3") && log.ended("4")
    }));
    assert!(host.editor().testing().events.iter().any(|(run, event)| {
        run == "3" && matches!(event, TestEvent::Output { text, .. } if text.contains("too slow"))
    }));
}

fn a_run_is_cancelled(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime, "# slow\n1 + 1 = wait\n1 + 1 = 2");
    host.host()
        .run_tests("sums", "1", "1", None, Vec::new())
        .unwrap();
    let waiting = key(&host, "1 + 1 = wait");
    assert!(host.wait_until(LONG, |editor| {
        editor.testing().states("1", &waiting).contains(&Running)
    }));
    host.host().cancel_test_run("sums", "1").unwrap();
    assert!(host.wait_until(LONG, |editor| editor.testing().ended("1")));
    let next = key(&host, "1 + 1 = 2");
    assert_eq!(host.editor().testing().states("1", &next), [Queued]);
}

fn an_extension_runs_tests_by_itself(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime, SUMS);
    run(&mut host, "own");
    assert!(host.wait_until(LONG, |editor| editor.testing().ended("e1")));
    {
        let log = host.editor().testing();
        let own = log.key("own = 1").expect("told before its result");
        // More than a line of the protocol holds.
        let messages = log
            .events
            .iter()
            .find_map(|(_, event)| match event {
                TestEvent::State { test, messages, .. } if *test == own => Some(messages),
                _ => None,
            })
            .unwrap();
        assert_eq!(messages.len(), 30);
        assert!(messages[29].text.starts_with("29x"));
    }
    run(&mut host, "outdate");
    assert!(host.wait_until(LONG, |editor| editor.testing().outdated == [None]));
}

fn wrong_items_are_refused(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime, SUMS);
    let wrongs = run(&mut host, "wrongs");
    let wrongs: Vec<&str> = wrongs
        .as_array()
        .unwrap()
        .iter()
        .map(|wrong| wrong.as_str().unwrap())
        .collect();
    for (wrong, expected) in wrongs.iter().zip([
        "TestItem with ID \"made up\" is invalid",
        "is from controller \"other\"",
        "duplicate test item ID twice",
        "may not include",
        "duplicate controller with ID \"sums\"",
    ]) {
        assert!(wrong.contains(expected), "{wrong}");
    }
    assert_eq!(wrongs.len(), 5);
    assert_eq!(run(&mut host, "parents"), json!([0, "two", true]));
}

macro_rules! both_runtimes {
    ($($name:ident),* $(,)?) => {
        mod node {
            use super::*;
            $(#[test] fn $name() { super::$name(&node_runtime()); })*
        }
        mod deno {
            use super::*;
            $(#[test] fn $name() { require!(Deno); super::$name(&deno_runtime()); })*
        }
    };
}

both_runtimes!(
    tests_are_found_and_keep_their_keys,
    a_run_tells_how_each_test_went,
    a_run_is_cancelled,
    an_extension_runs_tests_by_itself,
    wrong_items_are_refused,
);
