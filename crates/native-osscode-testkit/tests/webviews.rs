//! Webviews (`fixtures/webviews`), under both runtimes.

use native_osscode_api::webview::CommandUris;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost, TestWebview,
};
use serde_json::{json, Value};
use std::time::Duration;

const LONG: Duration = Duration::from_secs(10);

fn start(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "webviews").unwrap();
    host.activate().unwrap();
    host
}

fn run(host: &mut TestHost, what: &str) -> Value {
    host.execute_command_returning("webviews.run", vec![json!(what)])
        .unwrap()
        .unwrap_or_default()
}

/// The webview there is, once `ready` holds.
fn webview(host: &mut TestHost, ready: impl Fn(&TestWebview) -> bool) -> (String, TestWebview) {
    assert!(host.wait_until(LONG, |editor| editor.webviews().values().any(&ready)));
    host.editor().webviews().pop_first().unwrap()
}

fn a_panel_reaches_the_editor(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    assert_eq!(run(&mut host, "open"), json!([true, true]));
    let (key, shown) = webview(&mut host, |webview| !webview.messages.is_empty());
    assert_eq!(shown.webview.title, "Demo", "told once, as it is");
    assert_eq!(shown.webview.view_type, "demo");
    assert_eq!(shown.webview.view, None);
    assert!(shown.webview.scripts && shown.webview.forms);
    assert_eq!(
        shown.webview.command_uris,
        CommandUris::Only(vec!["webviews.followed".into()])
    );
    assert_eq!(shown.webview.roots.len(), 1);
    assert!(shown.webview.roots[0].ends_with("media"));
    assert!(shown
        .html
        .contains("https://file%2B.vscode-resource.vscode-cdn.net/"));
    assert_eq!(shown.messages, [r#"{"hello":"é"}"#]);

    // Bytes, there and back.
    run(&mut host, "bytes");
    let (_, shown) = webview(&mut host, |webview| webview.messages.len() == 2);
    let sent: Value = serde_json::from_str(&shown.messages[1]).unwrap();
    assert_eq!(
        sent["bytes"],
        json!({ "$osscode.bytes": "AQL/", "as": "Uint8Array" })
    );
    let back = json!({ "bytes": sent["bytes"], "n": 1 }).to_string();
    host.host().webview_message(&key, back).unwrap();
    assert_eq!(
        run(&mut host, "received"),
        json!([{ "bytes": [1, 2, 255], "n": 1 }])
    );

    run(&mut host, "long");
    let (_, shown) = webview(&mut host, |webview| webview.html.len() > 1_900_000);
    assert!(shown.html.contains("x😀é") && shown.html.ends_with("é</p>"));

    run(&mut host, "reveal");
    webview(&mut host, |webview| webview.revealed == [true]);
}

fn a_panel_knows_whether_it_is_seen_and_is_closed(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    run(&mut host, "open");
    let (key, _) = webview(&mut host, |webview| !webview.html.is_empty());
    for (visible, active) in [(true, true), (false, false), (false, false), (true, false)] {
        host.host()
            .set_webview_state(&key, visible, active)
            .unwrap();
    }
    host.host().close_webview(&key).unwrap();
    assert!(host.wait_until(LONG, |editor| editor.webviews().is_empty()));
    assert_eq!(
        run(&mut host, "states"),
        json!([[false, false], [true, false], "disposed"])
    );
    assert_eq!(run(&mut host, "closed"), json!("Webview is disposed"));
    // Too late: nothing happens.
    host.host().webview_message(&key, "1".into()).unwrap();
    assert_eq!(run(&mut host, "received"), json!([]));

    run(&mut host, "open");
    webview(&mut host, |webview| !webview.html.is_empty());
    run(&mut host, "close");
    assert!(host.wait_until(LONG, |editor| editor.webviews().is_empty()));
}

fn a_view_is_made_when_it_is_asked_for(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    assert!(host.editor().webviews().is_empty());
    let ask = |host: &mut TestHost, view: &'static str| {
        host.call(move |host| Box::pin(async move { host.resolve_webview_view(view).await }))
    };
    ask(&mut host, "webviews.view").unwrap();
    let (key, shown) = webview(&mut host, |webview| !webview.revealed.is_empty());
    assert_eq!(shown.webview.view.as_deref(), Some("webviews.view"));
    assert_eq!(shown.webview.title, "Drawn");
    assert!(shown.html.contains("A view"));
    // The extension's folder, as no folder is open.
    assert_eq!(shown.webview.roots.len(), 1);

    // Asked for again, it is the same; closed, another.
    ask(&mut host, "webviews.view").unwrap();
    let (same, _) = webview(&mut host, |webview| webview.revealed.len() == 2);
    assert_eq!(same, key);
    host.host().close_webview(&key).unwrap();
    assert!(host.wait_until(LONG, |editor| editor.webviews().is_empty()));
    ask(&mut host, "webviews.view").unwrap();
    let (other, _) = webview(&mut host, |webview| !webview.html.is_empty());
    assert_ne!(other, key);

    assert!(ask(&mut host, "nobodys").is_err());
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
    a_panel_reaches_the_editor,
    a_panel_knows_whether_it_is_seen_and_is_closed,
    a_view_is_made_when_it_is_asked_for,
);
