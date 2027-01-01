//! Status bar items and progress (`fixtures/status`), under both runtimes.

use native_osscode_api::decoration::DecorationColor;
use native_osscode_api::status::{Progress, ProgressLocation, StatusItem};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::time::Duration;

const LONG: Duration = Duration::from_secs(10);

/// The fixture, its item on the bar.
fn start(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "status").unwrap();
    host.activate().unwrap();
    assert!(host.wait_until(LONG, |editor| editor.status_items().0.len() == 1));
    host
}

fn run(host: &mut TestHost, what: &str) -> Value {
    host.execute_command_returning("status.run", vec![json!(what)])
        .unwrap()
        .unwrap_or_default()
}

fn an_item_is_shown_as_it_is_now(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    let (items, told) = host.editor().status_items();
    assert_eq!(told, 1, "six properties, told once");
    let (key, item) = items.first_key_value().unwrap();
    let key = key.clone();
    let tooltip = item.tooltip.as_ref().unwrap();
    assert_eq!(
        (tooltip.value.as_str(), tooltip.markdown),
        ("**all** fine", true)
    );
    assert_eq!(
        *item,
        StatusItem {
            text: "$(check) fine".into(),
            name: Some("Main".into()),
            tooltip: item.tooltip.clone(),
            color: Some(DecorationColor::Theme("charts.green".into())),
            background: None,
            command: Some("status.click".into()),
            left: false,
            priority: Some(10.5),
        }
    );
    let click = key.clone();
    host.call(|host| Box::pin(async move { host.execute_status_item(&click).await }))
        .unwrap();
    assert_eq!(run(&mut host, "clicks"), json!(["me"]));

    run(&mut host, "change");
    assert!(host.wait_until(LONG, |editor| editor.status_items().0[&key].text == "100%"));
    let (items, told) = host.editor().status_items();
    assert_eq!(told, 2);
    let item = &items[&key];
    assert_eq!(item.command, None);
    assert!(!item.tooltip.as_ref().unwrap().markdown);
    assert_eq!(
        item.background.as_deref(),
        Some("statusBarItem.errorBackground")
    );
    // Without a command, nothing to run; nor for one that is gone.
    for key in [key.clone(), "none".into()] {
        host.call(|host| Box::pin(async move { host.execute_status_item(&key).await }))
            .unwrap();
    }

    run(&mut host, "dispose");
    host.wait_until(Duration::from_millis(100), |_| false);
    assert!(host.editor().status_items().0.is_empty(), "and it stays so");
}

fn a_message_is_shown_for_a_time(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    run(&mut host, "message");
    let saved = |host: &TestHost| {
        let items = host.editor().status_items().0;
        items.values().any(|item| item.text == "saved")
    };
    assert!(host.wait_until(LONG, |editor| editor.status_items().0.len() == 2));
    assert!(saved(&host));
    assert!(host.wait_until(LONG, |editor| editor.status_items().0.len() == 1));
    assert!(!saved(&host));
}

fn progress_is_told_from_its_start_to_its_end(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    // Over before it is worth showing.
    assert_eq!(run(&mut host, "quick"), 1);
    assert_eq!(run(&mut host, "fail"), "no progress");
    run(&mut host, "start");
    assert!(host.wait_until(LONG, |editor| !editor.progress_reports().is_empty()));
    let (key, begun) = host.editor().progress_reports()[0].clone();
    assert_eq!(
        begun,
        Progress::Begin {
            title: Some("Indexing".into()),
            location: ProgressLocation::Notification,
            cancellable: true,
            message: Some("a.js".into()),
            percentage: Some(25.0),
        }
    );
    host.host().cancel_progress(&key).unwrap();
    assert!(host.wait_until(LONG, |editor| editor.progress_reports().len() == 2));
    assert_eq!(host.editor().progress_reports()[1], (key, Progress::End));
    assert_eq!(run(&mut host, "clicks"), json!(["cancelled", "done"]));

    run(&mut host, "report");
    assert!(host.wait_until(LONG, |editor| editor.progress_reports().len() == 5));
    let reports = host.editor().progress_reports();
    assert!(matches!(
        &reports[2].1,
        Progress::Begin { location: ProgressLocation::View(view), cancellable: false, .. }
            if view == "some.view"
    ));
    assert_eq!(
        reports[3].1,
        Progress::Report {
            message: Some("two".into()),
            percentage: Some(100.0),
        }
    );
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
    an_item_is_shown_as_it_is_now,
    a_message_is_shown_for_a_time,
    progress_is_told_from_its_start_to_its_end,
);
