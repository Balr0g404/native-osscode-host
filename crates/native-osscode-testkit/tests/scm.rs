//! Source control (`fixtures/scm`), shown as a tree view, under both runtimes.

use native_osscode_api::tree::TreeItem;
use native_osscode_api::{Answer, Ask, MessageSeverity};
use native_osscode_manifest::ActivationEvent;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::time::Duration;

const VIEW: &str = "osscode.scm";
const LONG: Duration = Duration::from_secs(10);

fn start(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "scm").unwrap();
    host.fire_activation(&ActivationEvent::OnStartupFinished)
        .unwrap();
    assert!(host.wait_until(LONG, |editor| editor.tree_views().contains_key(VIEW)));
    host
}

fn run(host: &mut TestHost, arguments: Value) -> Value {
    let arguments = arguments.as_array().unwrap().clone();
    host.execute_command_returning("pen.run", arguments)
        .unwrap()
        .unwrap_or_default()
}

fn children(host: &mut TestHost, item: Option<&TreeItem>) -> Vec<TreeItem> {
    let item = item.map(|item| item.handle.clone());
    host.call(move |host| {
        Box::pin(async move { host.tree_children(VIEW, item.as_deref()).await.unwrap() })
    })
}

fn execute(
    host: &mut TestHost,
    item: &TreeItem,
    command: Option<&'static str>,
    selected: &[&TreeItem],
) {
    let item = item.handle.clone();
    let selected: Vec<String> = selected.iter().map(|item| item.handle.clone()).collect();
    host.call(move |host| {
        Box::pin(async move {
            host.execute_tree_item(VIEW, &item, command, &selected)
                .await
                .unwrap()
        })
    });
}

fn labels(items: &[TreeItem]) -> Vec<&str> {
    items.iter().map(|item| item.label.as_str()).collect()
}

fn changes_are_a_tree(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    assert!(host.wait_until(LONG, |editor| editor.tree_views()[VIEW].badge.is_some()));
    let view = host.editor().tree_views()[VIEW].clone();
    assert_eq!(view.title.as_deref(), Some("Source Control"));
    assert_eq!(view.badge.unwrap().value, 2);

    let controls = children(&mut host, None);
    assert_eq!(labels(&controls), ["Pen"]);
    assert_eq!(
        controls[0].context.as_deref(),
        Some("scmProvider\npen\nfile:///w\n")
    );
    let inside = children(&mut host, Some(&controls[0]));
    // The empty group hides.
    assert_eq!(labels(&inside), ["Message", "Commit", "Changes"]);
    assert_eq!(inside[2].description.as_deref(), Some("2"));
    let files = children(&mut host, Some(&inside[2]));
    assert_eq!(labels(&files), ["a.txt", "b.txt"]);
    assert!(files[0]
        .resource
        .as_ref()
        .is_some_and(|uri| uri.to_string() == "file:///w/src/a.txt"));
    assert_eq!(
        files[0].context.as_deref(),
        Some("scmResourceState\npen\nfile:///w\nchanges\nedited")
    );

    execute(&mut host, &files[1], None, &[]);
    execute(&mut host, &controls[0], Some("pen.pull"), &[]);
    execute(&mut host, &inside[2], Some("pen.stageAll"), &[]);
    // The item that is clicked, and not those selected elsewhere.
    execute(&mut host, &files[0], Some("pen.stage"), &[&files[1]]);
    assert_eq!(
        run(&mut host, json!(["heard"])),
        json!([
            "open b.txt",
            "pull Pen",
            "stage all of Changes",
            "stage /w/src/a.txt"
        ])
    );
    let inside = children(&mut host, Some(&controls[0]));
    assert_eq!(labels(&inside), ["Message", "Commit", "Staged", "Changes"]);

    let status = host.editor().status_items().0;
    assert!(status.values().any(|item| item.text == "$(sync) main"));
}

fn a_message_is_written_and_committed(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    let control = children(&mut host, None).remove(0);
    run(&mut host, json!(["template", "feat: "]));
    let inside = children(&mut host, Some(&control));
    assert_eq!(inside[0].label, "feat: ");
    host.editor()
        .queue_answer(Answer::Text(Some("feat: ink".into())));
    execute(&mut host, &inside[0], None, &[]);
    let Some(Ask::InputBox {
        value, placeholder, ..
    }) = host.editor().asks().pop()
    else {
        panic!("the person writes the message");
    };
    assert_eq!(value.as_deref(), Some("feat: "));
    assert_eq!(placeholder.as_deref(), Some("Message"));
    assert_eq!(
        run(&mut host, json!(["message"])),
        json!(["feat: ink", true])
    );
    execute(&mut host, &inside[1], None, &[]);
    assert_eq!(
        run(&mut host, json!(["heard"])),
        json!(["commit pen: feat: ink"])
    );
    assert_eq!(run(&mut host, json!(["message"])), json!(["", true]));
}

fn proposed_apis_are_for_those_that_enable_them(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    assert_eq!(
        run(&mut host, json!(["proposed"])),
        json!([7, "Warning", "function", "undefined"])
    );
    assert!(host.wait_until(LONG, |editor| {
        editor
            .messages()
            .contains(&(MessageSeverity::Warning, "too long".into()))
    }));
    run(&mut host, json!(["push"]));
    let control = children(&mut host, None).remove(0);
    let inside = children(&mut host, Some(&control));
    assert_eq!(labels(&inside), ["Message", "Commit", "Push 1", "Changes"]);

    let mut other = launch_fixture_with_runtime(runtime, "api-surface").unwrap();
    other.activate().unwrap();
    let proposals = other
        .execute_command_returning("apiSurface.proposals", Vec::new())
        .unwrap();
    assert_eq!(proposals, Some(json!(["undefined", "undefined"])));
}

fn the_view_lives_as_long_as_a_source_control(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    run(&mut host, json!(["count", 7]));
    assert!(host.wait_until(LONG, |editor| {
        let badge = editor.tree_views()[VIEW].badge.clone();
        badge.is_some_and(|badge| badge.value == 7)
    }));
    run(&mut host, json!(["second"]));
    assert_eq!(labels(&children(&mut host, None)), ["Pen", "Ink"]);
    run(&mut host, json!(["end"]));
    assert_eq!(labels(&children(&mut host, None)), ["Ink"]);
    assert!(host.editor().status_items().0.is_empty());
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
    changes_are_a_tree,
    a_message_is_written_and_committed,
    proposed_apis_are_for_those_that_enable_them,
    the_view_lives_as_long_as_a_source_control,
);
