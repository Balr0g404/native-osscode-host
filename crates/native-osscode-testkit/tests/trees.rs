//! Tree views (`fixtures/trees`): what an extension puts in a panel, and what
//! the person does there, under both runtimes.

use native_osscode_api::tree::{TreeEvent, TreeIcon, TreeItem, TreeItemState};
use native_osscode_api::workspace::Uri;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::time::Duration;

const VIEW: &str = "garden.plants";

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "trees").unwrap();
    // `onView:` is implied by the view's declaration.
    assert!(host
        .fire_activation(&native_osscode_manifest::ActivationEvent::OnView(
            VIEW.into()
        ))
        .unwrap());
    host
}

fn children(host: &mut TestHost, view: &str, item: Option<&str>) -> Vec<TreeItem> {
    let (view, item) = (view.to_string(), item.map(str::to_string));
    host.call(move |host| {
        Box::pin(async move { host.tree_children(&view, item.as_deref()).await.unwrap() })
    })
}

fn execute(
    host: &mut TestHost,
    view: &str,
    item: &str,
    command: Option<&'static str>,
    selected: Vec<String>,
) -> Result<(), String> {
    let (view, item) = (view.to_string(), item.to_string());
    host.call(move |host| {
        Box::pin(async move {
            host.execute_tree_item(&view, &item, command, &selected)
                .await
                .map_err(|error| error.to_string())
        })
    })
}

fn change(host: &mut TestHost, what: &str) -> Value {
    host.execute_command_returning("garden.change", vec![json!(what)])
        .unwrap()
        .unwrap_or_default()
}

fn log(host: &mut TestHost) -> Value {
    host.execute_command_returning("garden.log", Vec::new())
        .unwrap()
        .unwrap()
}

fn handles(items: &[TreeItem]) -> Vec<&str> {
    items.iter().map(|item| item.handle.as_str()).collect()
}

fn the_items_are_read_as_the_extension_describes_them(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    host.wait_until(Duration::from_secs(5), |editor| {
        editor
            .tree_views()
            .get(VIEW)
            .is_some_and(|view| view.title.is_some())
    });
    let view = host.editor().tree_views()[VIEW].clone();
    assert_eq!(view.title.as_deref(), Some("My plants"));
    assert_eq!(view.message.as_deref(), Some("Spring"));
    assert_eq!(view.badge.unwrap().value, 4);
    assert!(view.can_select_many);

    let roots = children(&mut host, VIEW, None);
    assert_eq!(handles(&roots), ["1/trees", "1/flowers"]);
    assert_eq!(
        roots[0],
        TreeItem {
            handle: "1/trees".into(),
            label: "trees".into(),
            description: Some("2 plants".into()),
            icon: Some(TreeIcon::Theme {
                id: "folder".into(),
                color: Some("charts.green".into()),
            }),
            state: TreeItemState::Collapsed,
            ..TreeItem::default()
        }
    );
    // Two items of the same name are two items.
    let roses = children(&mut host, VIEW, Some("1/flowers"));
    assert_eq!(handles(&roses), ["1/flowers/0:rose", "1/flowers/1:rose"]);
    let rose = &roses[0];
    assert_eq!(rose.label, "rose");
    assert_eq!(rose.state, TreeItemState::Leaf);
    assert_eq!(rose.context.as_deref(), Some("plant"));
    assert_eq!(rose.checked, Some(false));
    assert_eq!(rose.command.as_deref(), Some("garden.pick"));
    let tooltip = rose.tooltip.as_ref().unwrap();
    assert_eq!(
        (tooltip.value.as_str(), tooltip.markdown),
        ("plain *text*", false)
    );
    match rose.icon.as_ref().unwrap() {
        TreeIcon::Image { light, dark } => {
            assert!(light.path().ends_with("/fixtures/trees/l.svg"), "{light}");
            assert_eq!(dark, &Uri::file("/d.svg", false));
        }
        icon => panic!("{icon:?}"),
    }
    // Gone, or never there: nothing, not an error.
    assert!(children(&mut host, VIEW, Some("1/nothing")).is_empty());
}

fn an_item_named_by_its_file_is_resolved_when_asked(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let items = children(&mut host, "garden.simple", None);
    assert_eq!(items[0].label, "a.txt");
    assert_eq!(items[0].resource, Some(Uri::file("/w/dir/a.txt", false)));
    assert_eq!(items[0].tooltip, None);
    assert_eq!(items[0].context.as_deref(), Some("simple"));
    let handle = items[0].handle.clone();
    let resolved = host
        .call(|host| {
            let handle = handle.clone();
            Box::pin(async move { host.resolve_tree_item("garden.simple", &handle).await })
        })
        .unwrap()
        .unwrap();
    assert!(resolved.tooltip.unwrap().markdown);
    // Its command was not known before.
    execute(&mut host, "garden.simple", &handle, None, Vec::new()).unwrap();
    let log = log(&mut host);
    assert_eq!(log["log"], json!([["picked", "late", null]]));
    assert_eq!(log["resolutions"], 1, "resolved once");

    change(&mut host, "dispose");
    assert!(!host.editor().tree_views().contains_key("garden.simple"));
}

fn what_the_person_does_reaches_the_extension(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    children(&mut host, VIEW, None);
    let trees = children(&mut host, VIEW, Some("1/trees"));
    let (oak, elm) = (trees[0].handle.clone(), trees[1].handle.clone());
    for event in [
        TreeEvent::Visible { visible: true },
        TreeEvent::Visible { visible: true },
        TreeEvent::Expanded {
            item: "1/trees".into(),
        },
        TreeEvent::Selected {
            items: vec![oak.clone(), elm.clone(), "1/gone".into()],
        },
        TreeEvent::Checked {
            item: oak.clone(),
            checked: true,
        },
        TreeEvent::Collapsed {
            item: "1/trees".into(),
        },
        TreeEvent::Collapsed {
            item: "1/gone".into(),
        },
    ] {
        host.host().notify_tree(VIEW, &event).unwrap();
    }
    execute(&mut host, VIEW, &oak, None, Vec::new()).unwrap();
    execute(
        &mut host,
        VIEW,
        &elm,
        Some("garden.water"),
        vec![oak.clone(), elm.clone()],
    )
    .unwrap();
    assert_eq!(
        log(&mut host)["log"],
        json!([
            ["visible", true, true],
            ["expanded", "trees"],
            ["selected", ["oak", "elm"], ["oak", "elm"]],
            ["checked", [["oak", 1]]],
            ["collapsed", "trees"],
            ["picked", "oak", 7],
            ["watered", "elm", ["oak", "elm"]],
        ])
    );
    let gone = execute(&mut host, VIEW, "1/gone", None, Vec::new()).unwrap_err();
    assert!(gone.contains("no longer in the tree"), "{gone}");
}

fn changes_say_what_to_ask_for_again(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    children(&mut host, VIEW, None);
    let before = children(&mut host, VIEW, Some("1/trees"));
    host.editor().take_tree_changes();

    change(&mut host, "rename");
    host.wait_until(Duration::from_secs(5), |editor| {
        !editor.take_tree_changes().is_empty()
    });
    let after = children(&mut host, VIEW, Some("1/trees"));
    assert_eq!(after[0].handle, before[0].handle, "it keeps its handle");
    assert_eq!(after[1].label, "ash");

    // A hundred changes at once are two: the first, and the rest.
    std::thread::sleep(Duration::from_millis(250));
    change(&mut host, "flood");
    host.wait_until(Duration::from_millis(600), |_| false);
    let changes = host.editor().take_tree_changes();
    assert_eq!(
        changes,
        [(VIEW.to_string(), None), (VIEW.to_string(), None)]
    );
}

fn the_keys_of_conditions_reach_the_editor(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    change(&mut host, "dry");
    let contexts = host.editor().contexts();
    assert_eq!(contexts["garden.dry"], Some(json!(true)));
    assert_eq!(contexts["garden.ready"], Some(json!(["yes"])));
    change(&mut host, "rain");
    let contexts = host.editor().contexts();
    assert_eq!(contexts["garden.dry"], None);
    assert_eq!(contexts["garden.ready"], Some(json!(false)));
}

fn an_item_is_revealed_with_its_ancestors(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    // Nothing was shown yet: the extension is asked for the way there.
    change(&mut host, "reveal");
    let reveals = host.editor().tree_reveals();
    let (view, reveal) = &reveals[0];
    assert_eq!(view, VIEW);
    assert_eq!(handles(&reveal.path), ["1/flowers", "1/flowers/1:rose"]);
    assert!(reveal.select && reveal.focus);
    assert_eq!(reveal.expand, 3);

    // The command VS Code makes for each view.
    change(&mut host, "focus");
    let reveals = host.editor().tree_reveals();
    let (view, reveal) = &reveals[1];
    assert_eq!(view, "garden.simple");
    assert!(reveal.path.is_empty() && reveal.focus);
}

fn failures_and_floods_stay_in_the_tree(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    assert_eq!(
        change(&mut host, "misuse"),
        "Options with treeDataProvider is mandatory"
    );
    change(&mut host, "huge");
    children(&mut host, VIEW, None);
    // More than a message holds: cut, not lost.
    let items = children(&mut host, VIEW, Some("1/trees"));
    assert!((1000..30_000).contains(&items.len()), "{}", items.len());
    assert_eq!(items[0].label, "tree 0");

    change(&mut host, "fail");
    let error = host
        .call(|host| Box::pin(host.tree_children(VIEW, None)))
        .unwrap_err();
    assert!(error.to_string().contains("no plants today"), "{error}");
    // A view the extension has not made has no items, and no command.
    assert!(children(&mut host, "garden.unknown", None).is_empty());
    let error = execute(&mut host, "garden.unknown", "a", None, Vec::new()).unwrap_err();
    assert!(error.contains("no tree view named"), "{error}");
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
    the_items_are_read_as_the_extension_describes_them,
    an_item_named_by_its_file_is_resolved_when_asked,
    what_the_person_does_reaches_the_extension,
    changes_say_what_to_ask_for_again,
    the_keys_of_conditions_reach_the_editor,
    an_item_is_revealed_with_its_ancestors,
    failures_and_floods_stay_in_the_tree,
);
