//! The cursors of an editor end to end on Node and Deno, with
//! fixtures/selection: what the editor reports, and what an extension moves.

use native_osscode_api::workspace::{Position, Selection, Uri};
use native_osscode_api::{Answer, Ask, SelectionChangeKind};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::time::Duration;

fn selection(anchor: (u32, u32), active: (u32, u32)) -> Selection {
    Selection::new(
        Position::new(anchor.0, anchor.1),
        Position::new(active.0, active.1),
    )
}

/// The fixture, with a document in its active editor.
fn start(runtime: &dyn ExtensionRuntime) -> (TestHost, Uri) {
    let mut host = launch_fixture_with_runtime(runtime, "selection").expect("launch");
    host.activate().expect("activate");
    let uri = Uri::file("/w/a.txt", false);
    host.open_document(&uri, "plaintext", "one\ntwo 😀\nthree")
        .unwrap();
    host.set_active_document(Some(&uri)).unwrap();
    (host, uri)
}

fn run(host: &mut TestHost, command: &str, arguments: Vec<Value>) -> Value {
    host.execute_command_returning(&format!("selection.{command}"), arguments)
        .expect(command)
        .unwrap_or(Value::Null)
}

fn check_reported(runtime: &dyn ExtensionRuntime) {
    let (mut host, uri) = start(runtime);
    let report = run(&mut host, "report", vec![]);
    assert_eq!(report["main"], json!([0, 0, 0, 0]));
    assert_eq!(report["events"], json!([]));

    // Backwards: the cursor is before the anchor.
    let backwards = selection((1, 3), (0, 1));
    let keyboard = Some(SelectionChangeKind::Keyboard);
    host.set_selections(&uri, &[backwards], keyboard).unwrap();
    // The same again is no change.
    host.set_selections(&uri, &[backwards], None).unwrap();
    // Nor is an editor without a cursor one.
    host.set_selections(&uri, &[], None).unwrap();
    assert_eq!(
        run(&mut host, "report", vec![]),
        json!({
            "selections": [[1, 3, 0, 1]],
            "main": [1, 3, 0, 1],
            "isSelection": true,
            "reversed": true,
            "text": "ne\ntwo",
            "events": [[true, 1, [1, 3, 0, 1]]],
        })
    );

    // Several, one past the end and one inside a surrogate pair; no kind.
    let several = [selection((2, 9), (9, 9)), selection((1, 5), (1, 5))];
    host.set_selections(&uri, &several, None).unwrap();
    let report = run(&mut host, "report", vec![]);
    assert_eq!(report["selections"], json!([[2, 5, 2, 5], [1, 4, 1, 4]]));
    assert_eq!(
        report["events"],
        json!([[true, null, [2, 5, 2, 5], [1, 4, 1, 4]]])
    );

    // A document nobody opened.
    let other = Uri::file("/w/other.txt", false);
    host.set_selections(&other, &several, None).unwrap();
    assert_eq!(run(&mut host, "report", vec![])["events"], json!([]));

    // An editor opened again starts over.
    host.close_document(&uri).unwrap();
    host.open_document(&uri, "plaintext", "one").unwrap();
    host.set_active_document(Some(&uri)).unwrap();
    let report = run(&mut host, "report", vec![]);
    assert_eq!(report["main"], json!([0, 0, 0, 0]));
    assert_eq!(host.editor().messages(), []);
}

fn check_more_than_a_message_holds(runtime: &dyn ExtensionRuntime) {
    let (mut host, uri) = start(runtime);
    let far = u32::MAX;
    let many = vec![selection((far, far), (far, far)); 20_000];
    host.set_selections(&uri, &many, None).unwrap();
    let report = run(&mut host, "report", vec![]);
    assert_eq!(report["selections"].as_array().unwrap().len(), 8_000);
}

fn check_moved(runtime: &dyn ExtensionRuntime) {
    let (mut host, uri) = start(runtime);
    host.editor().set_defer_asks(true);
    // Read back at once; the editor is asked for the first, then the last.
    let assigned = vec![
        json!([[0, 1, 0, 1]]),
        json!([[0, 2, 0, 2]]),
        json!([[2, 99, 1, 0], [0, 0, 0, 3]]),
    ];
    let read = run(&mut host, "select", assigned);
    assert_eq!(read, json!([[2, 99, 1, 0], [0, 0, 0, 3]]));
    let wait = Duration::from_secs(10);
    assert!(host.wait_until(wait, |editor| editor.deferred_asks().len() == 1));
    let (first, asked) = host.editor().deferred_asks()[0].clone();
    let select = |selections| Ask::Select {
        uri: uri.clone(),
        selections,
    };
    assert_eq!(asked, select(vec![selection((0, 1), (0, 1))]));
    host.answer(first, Answer::Done(true));
    assert!(host.wait_until(wait, |editor| editor.asks().len() == 2));
    let last = vec![selection((2, 5), (1, 0)), selection((0, 0), (0, 3))];
    assert_eq!(host.editor().asks()[1], select(last.clone()));

    // The event comes when the editor says so.
    assert_eq!(run(&mut host, "report", vec![])["events"], json!([]));
    let command = Some(SelectionChangeKind::Command);
    host.set_selections(&uri, &last, command).unwrap();
    assert_eq!(
        run(&mut host, "report", vec![])["events"],
        json!([[true, 3, [2, 5, 1, 0], [0, 0, 0, 3]]])
    );

    assert_eq!(
        run(&mut host, "misuse", vec![]),
        json!([
            "Illegal argument: selection",
            "Illegal argument: selections"
        ])
    );
    // A closed editor has no cursor to move.
    host.close_document(&uri).unwrap();
    run(&mut host, "stale", vec![]);
    assert_eq!(host.editor().asks().len(), 2);
    assert_eq!(host.editor().messages(), []);
}

#[test]
fn an_extension_reads_the_cursors_the_editor_reports_on_node() {
    check_reported(&node_runtime());
}

#[test]
fn an_extension_reads_the_cursors_the_editor_reports_on_deno() {
    require!(Deno);
    check_reported(&deno_runtime());
}

#[test]
fn thousands_of_cursors_fit_in_a_message_on_node() {
    check_more_than_a_message_holds(&node_runtime());
}

#[test]
fn an_extension_moves_the_cursors_on_node() {
    check_moved(&node_runtime());
}

#[test]
fn an_extension_moves_the_cursors_on_deno() {
    require!(Deno);
    check_moved(&deno_runtime());
}
