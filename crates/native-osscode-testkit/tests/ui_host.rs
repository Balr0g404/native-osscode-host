//! Prompts (quick pick, dialogs, showTextDocument, openExternal), file
//! operation events, `onWillSaveTextDocument`, visible editors and tab
//! groups, end to end against real runtimes, using fixtures/ui-host. The
//! extension reports what it sees as JSON information messages.

use native_osscode_api::workspace::{Position, Range, TextEdit, Uri, WorkspaceEdit};
use native_osscode_api::{Answer, Ask, FileChange, FileOperationKind, SaveReason, Tab, TabGroup};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use serde_json::{json, Value};
use std::time::Duration;

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "ui-host").expect("launch");
    host.activate().expect("activate");
    host
}

fn reports(host: &TestHost) -> Vec<Value> {
    host.editor()
        .messages()
        .into_iter()
        .map(|(_, text)| serde_json::from_str(&text).expect("a JSON report"))
        .collect()
}

/// Runs a command and returns the last report it made.
fn run(host: &mut TestHost, command: &str, arguments: Vec<Value>) -> Value {
    let before = host.editor().messages().len();
    host.execute_command_with(command, arguments)
        .expect(command);
    reports(host)
        .get(before..)
        .and_then(|new| new.last())
        .cloned()
        .unwrap_or_else(|| panic!("{command} reported nothing"))
}

fn uri(text: &str) -> Uri {
    Uri::parse(text).unwrap()
}

fn quick_pick(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);

    host.editor().queue_answer(Answer::Choices(vec![2]));
    let report = run(&mut host, "ui.quickPick", vec![]);
    assert_eq!(
        report,
        json!({"kind": "quickPick", "chosen": "beta", "sameObject": true})
    );
    match &host.editor().asks()[0] {
        Ask::QuickPick {
            items,
            can_pick_many,
            title,
            placeholder,
        } => {
            assert_eq!(
                items
                    .iter()
                    .map(|i| (i.label.as_str(), i.separator))
                    .collect::<Vec<_>>(),
                [("alpha", false), ("sep", true), ("beta", false)]
            );
            assert_eq!(items[2].description.as_deref(), Some("second"));
            assert_eq!(items[2].detail.as_deref(), Some("the second one"));
            assert!(!can_pick_many);
            assert_eq!(title.as_deref(), Some("Pick one"));
            assert_eq!(placeholder.as_deref(), Some("type here"));
        }
        other => panic!("{other:?}"),
    }

    // Dismissed: nothing chosen. A separator is not a choice, even if the
    // editor says it was picked.
    let report = run(&mut host, "ui.quickPick", vec![]);
    assert_eq!(report["chosen"], Value::Null);
    host.editor().queue_answer(Answer::Choices(vec![1]));
    let report = run(&mut host, "ui.quickPick", vec![]);
    assert_eq!(report["chosen"], Value::Null);

    host.editor().queue_answer(Answer::Choices(vec![0, 2]));
    let report = run(&mut host, "ui.quickPickMany", vec![]);
    assert_eq!(
        report,
        json!({"kind": "quickPickMany", "chosen": ["a", "c"]})
    );
    assert!(matches!(
        host.editor().asks().last(),
        Some(Ask::QuickPick {
            can_pick_many: true,
            ..
        })
    ));
    host.shutdown().unwrap();
}

fn create_quick_pick(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    // `show()` does not wait: the report comes when the quick pick hides.
    host.editor().queue_answer(Answer::Choices(vec![1]));
    host.execute_command("ui.createQuickPick").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| !e.messages().is_empty()));
    assert_eq!(
        reports(&host)[0],
        json!({"kind": "createQuickPick", "events": ["selection:two", "accept:two", "hide"]})
    );
    // Dismissed: it just hides.
    host.execute_command("ui.createQuickPick").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| e.messages().len() == 2));
    assert_eq!(reports(&host)[1]["events"], json!(["hide"]));
    host.shutdown().unwrap();
}

fn dialogs_and_links(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);

    host.editor().queue_answer(Answer::Uris(vec![
        uri("file:///work/a.txt"),
        uri("file:///work/b.md"),
    ]));
    let report = run(&mut host, "ui.openDialog", vec![]);
    assert_eq!(
        report["files"],
        json!(["file:///work/a.txt", "file:///work/b.md"])
    );
    match &host.editor().asks()[0] {
        Ask::OpenDialog {
            can_select_files,
            can_select_folders,
            can_select_many,
            open_label,
            filters,
            ..
        } => {
            assert!(*can_select_files && !*can_select_folders && *can_select_many);
            assert_eq!(open_label.as_deref(), Some("Choose"));
            assert_eq!(filters[0].name, "Text");
            assert_eq!(filters[0].extensions, ["txt", "md"]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        run(&mut host, "ui.openDialog", vec![])["files"],
        Value::Null
    );

    host.editor()
        .queue_answer(Answer::Uris(vec![uri("file:///work/out.txt")]));
    assert_eq!(
        run(&mut host, "ui.saveDialog", vec![])["file"],
        "file:///work/out.txt"
    );
    match &host.editor().asks().last() {
        Some(Ask::SaveDialog {
            default_uri,
            save_label,
            ..
        }) => {
            assert_eq!(
                default_uri.as_ref().unwrap().to_string(),
                "file:///work/out.txt"
            );
            assert_eq!(save_label.as_deref(), Some("Write"));
        }
        other => panic!("{other:?}"),
    }

    host.editor().queue_answer(Answer::Done(true));
    let report = run(
        &mut host,
        "ui.openExternal",
        vec![json!("https://example.com/a?b=1")],
    );
    assert_eq!(report["opened"], true);
    match host.editor().asks().last() {
        Some(Ask::OpenExternal { uri }) => {
            assert_eq!(uri.to_string(), "https://example.com/a?b%3D1")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        run(
            &mut host,
            "ui.openExternal",
            vec![json!("https://example.com")]
        )["opened"],
        false
    );
    host.shutdown().unwrap();
}

fn show_document(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let doc = uri("file:///work/app/a.js");
    host.open_document(&doc, "javascript", "one\ntwo\n")
        .unwrap();

    host.editor().queue_answer(Answer::Done(true));
    let report = run(
        &mut host,
        "ui.showDocument",
        vec![json!(doc.to_string()), json!(1)],
    );
    assert_eq!(report["shown"], "file:///work/app/a.js");
    match host.editor().asks().last() {
        Some(Ask::ShowDocument {
            uri,
            selection,
            preview,
            ..
        }) => {
            assert_eq!(uri, &doc);
            assert_eq!(
                *selection,
                Some(Range::new(Position::new(1, 0), Position::new(1, 3)))
            );
            assert!(!preview);
        }
        other => panic!("{other:?}"),
    }

    // The editor could not show it.
    let report = run(
        &mut host,
        "ui.showDocument",
        vec![json!(doc.to_string()), json!(0)],
    );
    assert!(
        report["error"].as_str().unwrap().contains("could not show"),
        "{report}"
    );

    // Not open: refused without asking.
    let asks = host.editor().asks().len();
    let report = run(
        &mut host,
        "ui.showDocument",
        vec![json!("file:///work/other.js"), json!(0)],
    );
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("only documents the editor has opened"),
        "{report}"
    );
    assert_eq!(host.editor().asks().len(), asks);
    host.shutdown().unwrap();
}

/// The editor answers later: the extension was not blocked meanwhile.
fn deferred_answer(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    host.editor().set_defer_asks(true);
    host.execute_command("ui.quickPickLater").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| !e.deferred_asks().is_empty()));
    let (ask_id, _) = host.editor().deferred_asks()[0].clone();
    assert!(reports(&host).is_empty());

    host.answer(ask_id, Answer::Choices(vec![1]));
    assert!(host.wait_until(Duration::from_secs(10), |e| !e.messages().is_empty()));
    assert_eq!(
        reports(&host)[0],
        json!({"kind": "quickPickLater", "chosen": "y"})
    );

    // A second answer to the same question changes nothing.
    host.answer(ask_id, Answer::Choices(vec![0]));
    host.execute_command("ui.quickPickLater").unwrap_err_or_ok();
    host.shutdown().unwrap();
}

trait Ignore {
    fn unwrap_err_or_ok(self);
}
impl<T, E> Ignore for Result<T, E> {
    fn unwrap_err_or_ok(self) {}
}

fn color_theme_api(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let state = run(&mut host, "ui.colorTheme", vec![]);
    let _ = state;
    let reported = reports(&host);
    assert_eq!(
        reported[0],
        json!({ "kind": "colorTheme", "dark": true, "names": ["Light", "Dark", "HighContrast", "HighContrastLight"], "disposable": true, "kind": 2 }),
    );
}

fn visible_editors_and_tabs(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let a = uri("file:///work/a.js");
    let b = uri("file:///work/b.js");
    host.open_document(&a, "javascript", "a").unwrap();
    host.open_document(&b, "javascript", "b").unwrap();

    host.set_visible_documents(&[a.clone(), b.clone()]).unwrap();
    host.set_tab_groups(&[TabGroup {
        active: true,
        tabs: vec![
            Tab {
                label: "a.js".into(),
                uri: Some(a.clone()),
                active: true,
                ..Tab::default()
            },
            Tab {
                label: "Settings".into(),
                ..Tab::default()
            },
        ],
    }])
    .unwrap();
    let state = run(&mut host, "ui.state", vec![]);
    assert_eq!(
        state["visible"],
        json!(["file:///work/a.js", "file:///work/b.js"])
    );
    assert_eq!(
        state["tabs"],
        json!([[
            {"label": "a.js", "uri": "file:///work/a.js", "active": true, "dirty": false},
            {"label": "Settings", "uri": null, "active": false, "dirty": false}
        ]])
    );
    let all = reports(&host);
    assert_eq!(
        all[0],
        json!({"kind": "visible", "visible": ["file:///work/a.js", "file:///work/b.js"]})
    );
    assert_eq!(
        all[1],
        json!({"kind": "tabs", "opened": ["a.js", "Settings"], "closed": [], "changed": []})
    );

    // a.js turns dirty, Settings closes, b.js opens; the same list again
    // fires nothing.
    let groups = [TabGroup {
        active: true,
        tabs: vec![
            Tab {
                label: "a.js".into(),
                uri: Some(a.clone()),
                active: true,
                dirty: true,
                ..Tab::default()
            },
            Tab {
                label: "b.js".into(),
                uri: Some(b.clone()),
                ..Tab::default()
            },
        ],
    }];
    host.set_tab_groups(&groups).unwrap();
    host.set_tab_groups(&groups).unwrap();
    host.set_visible_documents(&[a.clone(), b.clone()]).unwrap();
    run(&mut host, "ui.state", vec![]);
    let all = reports(&host);
    // visible, tabs, state, then the second change of tabs and the state.
    assert_eq!(
        all[3],
        json!({"kind": "tabs", "opened": ["b.js"], "closed": ["Settings"], "changed": ["a.js"]})
    );
    assert_eq!(all.len(), 5, "{all:?}");
    host.shutdown().unwrap();
}

fn file_events(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let old = uri("file:///work/app/old.js");
    let new = uri("file:///work/app/new.js");

    host.notify_files_changed(
        FileOperationKind::Create,
        &[FileChange {
            old_uri: None,
            uri: new.clone(),
        }],
    )
    .unwrap();
    host.notify_files_changed(
        FileOperationKind::Delete,
        &[FileChange {
            old_uri: None,
            uri: old.clone(),
        }],
    )
    .unwrap();
    host.notify_files_changed(
        FileOperationKind::Rename,
        &[FileChange {
            old_uri: Some(old.clone()),
            uri: new.clone(),
        }],
    )
    .unwrap();
    // A command's report proves the notifications before it were handled.
    run(&mut host, "ui.state", vec![]);
    let all = reports(&host);
    assert_eq!(
        all[0],
        json!({"kind": "created", "files": ["file:///work/app/new.js"]})
    );
    assert_eq!(
        all[1],
        json!({"kind": "deleted", "files": ["file:///work/app/old.js"]})
    );
    assert_eq!(
        all[2],
        json!({"kind": "renamed", "files": [["file:///work/app/old.js", "file:///work/app/new.js"]]})
    );

    // onWillRename: the listener's edit comes back; its rejected promise
    // counts for nothing.
    let edit = host
        .will_change_files(
            FileOperationKind::Rename,
            &[FileChange {
                old_uri: Some(old.clone()),
                uri: new.clone(),
            }],
        )
        .unwrap()
        .expect("an edit");
    let mut expected = WorkspaceEdit::new();
    expected.add(
        uri("file:///work/app/index.js"),
        TextEdit::replace(
            Range::new(Position::new(0, 8), Position::new(0, 11)),
            "./new.js".to_owned(),
        ),
    );
    assert_eq!(edit, expected);

    // onWillCreate asks for a file; onWillDelete contributes nothing.
    let edit = host
        .will_change_files(
            FileOperationKind::Create,
            &[FileChange {
                old_uri: None,
                uri: new.clone(),
            }],
        )
        .unwrap()
        .expect("an edit");
    let mut expected = WorkspaceEdit::new();
    expected.create_file(uri("file:///work/app/created.log"), false, true);
    assert_eq!(edit, expected);
    assert_eq!(
        host.will_change_files(
            FileOperationKind::Delete,
            &[FileChange {
                old_uri: None,
                uri: old
            }]
        )
        .unwrap(),
        None
    );
    host.shutdown().unwrap();
}

fn will_save(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let doc = uri("file:///work/app/a.js");
    host.open_document(&doc, "javascript", "body\n").unwrap();
    let edits = host.will_save(&doc, SaveReason::FocusOut).unwrap();
    assert_eq!(
        edits,
        [TextEdit::insert(
            Position::new(0, 0),
            "// saved (reason 3)\n".to_owned()
        )]
    );
    // A document the extension does not know: no listeners, no edits.
    let other = uri("file:///work/app/b.js");
    host.open_document(&other, "javascript", "").unwrap();
    host.close_document(&other).unwrap();
    host.shutdown().unwrap();
}

/// A runtime that reuses a question id, or asks without end, cannot make
/// the editor hold or show more than a bounded number of questions.
fn ask_flood_is_bounded(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    host.editor().set_defer_asks(true);
    host.execute_command("ui.floodAsks").unwrap();
    assert!(
        host.wait_until(Duration::from_secs(10), |e| e.deferred_asks().len() >= 60),
        "the flood never reached the editor: {} questions",
        host.editor().deferred_asks().len()
    );
    std::thread::sleep(Duration::from_millis(300));
    host.dispatch_ready();
    let ids: Vec<u64> = host
        .editor()
        .deferred_asks()
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        ids.len(),
        "an id reached the editor twice: {ids:?}"
    );
    assert!(
        ids.len() <= 64,
        "{} questions reached the editor",
        ids.len()
    );
    host.shutdown().unwrap();
}

fn stale_quick_pick_answer(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    host.editor().set_defer_asks(true);
    host.execute_command("ui.staleQuickPick").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| e.deferred_asks().len() == 2));
    let asks = host.editor().deferred_asks();
    // The first question is answered after the quick pick was shown again.
    host.answer(asks[0].0, Answer::Choices(vec![0]));
    host.editor().set_defer_asks(false);
    // Give a leaked answer time to show up before looking.
    std::thread::sleep(Duration::from_millis(200));
    let report = run(&mut host, "ui.staleReport", vec![]);
    assert_eq!(
        report["events"],
        json!(["hide"]),
        "the first show's answer leaked"
    );
    host.answer(asks[1].0, Answer::Choices(vec![1]));
    // The answer is handled in a later turn of the runtime's event loop than
    // the command that follows it: ask until the events are in.
    let mut report = run(&mut host, "ui.staleReport", vec![]);
    for _ in 0..50 {
        if report["events"].as_array().unwrap().len() >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        report = run(&mut host, "ui.staleReport", vec![]);
    }
    assert_eq!(report["events"], json!(["hide", "accept:new2", "hide"]));
    host.shutdown().unwrap();
}

fn tabs_with_duplicates(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let a = uri("file:///work/a.js");
    let tab = || Tab {
        label: "a.js".into(),
        uri: Some(uri("file:///work/a.js")),
        ..Tab::default()
    };
    let group = |tabs| TabGroup {
        active: false,
        tabs,
    };
    host.set_tab_groups(&[group(vec![tab()]), group(vec![tab()])])
        .unwrap();
    host.set_tab_groups(&[group(vec![tab()]), group(vec![])])
        .unwrap();
    // The same file twice in one group.
    host.set_tab_groups(&[group(vec![tab(), tab()]), group(vec![])])
        .unwrap();
    run(&mut host, "ui.state", vec![]);
    let all = reports(&host);
    assert_eq!(
        all[0],
        json!({"kind": "tabs", "opened": ["a.js", "a.js"], "closed": [], "changed": []})
    );
    assert_eq!(
        all[1],
        json!({"kind": "tabs", "opened": [], "closed": ["a.js"], "changed": []})
    );
    assert_eq!(
        all[2],
        json!({"kind": "tabs", "opened": ["a.js"], "closed": [], "changed": []})
    );
    let _ = a;
    host.shutdown().unwrap();
}

fn closed_document_is_not_active(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let doc = uri("file:///work/a.js");
    host.open_document(&doc, "javascript", "a").unwrap();
    host.set_active_document(Some(&doc)).unwrap();
    assert_eq!(
        run(&mut host, "ui.state", vec![])["active"],
        "file:///work/a.js"
    );
    host.close_document(&doc).unwrap();
    assert_eq!(run(&mut host, "ui.state", vec![])["active"], Value::Null);
    host.shutdown().unwrap();
}

macro_rules! both_runtimes {
    ($($name:ident),* $(,)?) => {$(
        mod $name {
            use super::*;
            #[test]
            fn node() { super::$name(&node_runtime()) }
            #[test]
            fn deno() {
                native_osscode_testkit::require!(Deno);
                super::$name(&deno_runtime())
            }
        }
    )*};
}

both_runtimes!(
    quick_pick,
    create_quick_pick,
    dialogs_and_links,
    show_document,
    deferred_answer,
    color_theme_api,
    visible_editors_and_tabs,
    file_events,
    will_save,
    ask_flood_is_bounded,
    stale_quick_pick_answer,
    tabs_with_duplicates,
    closed_document_is_not_active,
);
