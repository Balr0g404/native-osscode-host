//! Tests, from their wire form to the editor's.

use std::collections::HashMap;

use native_osscode_api::testing::{
    Test, TestController, TestEvent, TestMessage, TestProfile, TestProfileKind, TestState,
};
use native_osscode_api::workspace::Uri;
use native_osscode_protocol::{WireTest, WireTestController, WireTestEvent, WireTestMessage};

use crate::language;

/// Messages of one test that are kept.
const MAX_MESSAGES: usize = 1000;

fn uri(text: Option<String>) -> Option<Uri> {
    Uri::parse(&text?).ok()
}

pub(crate) fn controller(wire: WireTestController) -> TestController {
    TestController {
        label: wire.label,
        refreshes: wire.refreshes,
        resolves: wire.resolves,
        profiles: wire
            .profiles
            .into_iter()
            .map(|profile| TestProfile {
                key: profile.key,
                label: profile.label,
                kind: match profile.kind.as_str() {
                    "debug" => TestProfileKind::Debug,
                    "coverage" => TestProfileKind::Coverage,
                    _ => TestProfileKind::Run,
                },
                default: profile.default,
                tag: profile.tag,
                continuous: profile.continuous,
            })
            .collect(),
    }
}

pub(crate) fn tests(wire: Vec<WireTest>) -> Vec<Test> {
    wire.into_iter()
        .map(|test| Test {
            key: test.key,
            parent: test.parent,
            label: test.label,
            uri: uri(test.uri),
            range: test.range.map(language::range),
            description: test.description,
            sort: test.sort,
            error: test.error,
            tags: test.tags,
            busy: test.busy,
            resolves: test.resolves,
        })
        .collect()
}

fn message(wire: WireTestMessage) -> TestMessage {
    TestMessage {
        text: wire.text,
        expected: wire.expected,
        actual: wire.actual,
        uri: uri(wire.uri),
        range: wire.range.map(language::range),
    }
}

/// The messages that came before the state of their test, by run and test.
#[derive(Default)]
pub(crate) struct Early(HashMap<(String, String), Vec<TestMessage>>);

impl Early {
    /// `None`: nothing to tell yet, or a state this host does not know.
    pub(crate) fn event(&mut self, run: &str, wire: WireTestEvent) -> Option<TestEvent> {
        Some(match wire {
            WireTestEvent::Begin { name } => TestEvent::Begin { name },
            WireTestEvent::Messages { test, messages } => {
                let early = self.0.entry((run.to_string(), test)).or_default();
                let room = MAX_MESSAGES.saturating_sub(early.len());
                early.extend(messages.into_iter().take(room).map(message));
                return None;
            }
            WireTestEvent::State {
                test,
                state,
                duration,
                messages,
            } => {
                let mut all = self
                    .0
                    .remove(&(run.to_string(), test.clone()))
                    .unwrap_or_default();
                let room = MAX_MESSAGES.saturating_sub(all.len());
                all.extend(messages.into_iter().take(room).map(message));
                TestEvent::State {
                    test,
                    state: match state.as_str() {
                        "queued" => TestState::Queued,
                        "running" => TestState::Running,
                        "passed" => TestState::Passed,
                        "failed" => TestState::Failed,
                        "errored" => TestState::Errored,
                        "skipped" => TestState::Skipped,
                        _ => return None,
                    },
                    duration,
                    messages: all,
                }
            }
            WireTestEvent::Output {
                text,
                test,
                uri: at,
                range,
            } => TestEvent::Output {
                text,
                test,
                uri: uri(at),
                range: range.map(language::range),
            },
            WireTestEvent::End => {
                self.0.retain(|(owner, _), _| owner != run);
                TestEvent::End
            }
        })
    }
}
