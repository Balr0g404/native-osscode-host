//! M10 (docs/PLAN.md §29): `vscode.workspace` documents and events, end to end
//! against real runtimes, using fixtures/workspace-docs. The editor side is
//! `TestHost`'s `DocumentStore`; the extension reports what it sees as JSON
//! information messages.

use native_osscode_api::workspace::store::ContentChange;
use native_osscode_api::workspace::{Position, Range, Uri};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use serde_json::{json, Value};

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "workspace-docs").expect("launch");
    host.activate().expect("activate");
    host
}

/// What the extension reported so far, as JSON, oldest first.
fn reports(host: &TestHost) -> Vec<Value> {
    host.editor()
        .messages()
        .into_iter()
        .map(|(_, text)| serde_json::from_str(&text).expect("a JSON report"))
        .collect()
}

/// Runs a command: it also proves every message sent before it was handled,
/// since the runtime reads its input in order.
fn run(host: &mut TestHost, command: &str) -> Value {
    let before = host.editor().messages().len();
    host.execute_command(command).expect(command);
    let reports = reports(host);
    reports
        .get(before..)
        .and_then(|new| new.last())
        .cloned()
        .unwrap_or_else(|| panic!("{command} reported nothing"))
}

fn insert(line: u32, character: u32, text: &str) -> ContentChange {
    let at = Position::new(line, character);
    ContentChange {
        range: Some(Range::new(at, at)),
        text: text.to_owned(),
    }
}

fn document_lifecycle(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let uri = Uri::file("/work/app/src/main.rs", false);

    host.set_workspace_folders(vec![(Uri::file("/work/app", false), "app".into())])
        .unwrap();
    host.open_document(&uri, "rust", "fn main() {}\n").unwrap();
    host.change_document(&uri, &[insert(0, 11, " 😀 ")])
        .unwrap();
    host.save_document(&uri).unwrap();
    let state = run(&mut host, "workspaceDocs.report");

    let all = reports(&host);
    assert_eq!(
        all[0],
        json!({"kind": "folders", "added": ["app"], "removed": []})
    );
    assert_eq!(all[1]["kind"], "open");
    assert_eq!(all[1]["uri"], "file:///work/app/src/main.rs");
    assert_eq!(all[1]["languageId"], "rust");
    assert_eq!(all[1]["version"], 1);
    assert_eq!(all[1]["isDirty"], false);

    // Edit events arrive with the document already updated.
    assert_eq!(all[2]["kind"], "change");
    assert_eq!(all[2]["text"], "fn main() { 😀 }\n");
    assert_eq!(all[2]["version"], 2);
    assert_eq!(all[2]["isDirty"], true);
    assert_eq!(all[2]["changes"][0]["start"], json!([0, 11]));
    assert_eq!(all[2]["changes"][0]["rangeOffset"], 11);
    assert_eq!(all[2]["changes"][0]["rangeLength"], 0);

    assert_eq!(all[3]["kind"], "save");
    assert_eq!(all[3]["isDirty"], false);

    assert_eq!(
        state,
        json!({
            "kind": "state",
            "documents": ["file:///work/app/src/main.rs"],
            "folders": ["file:///work/app"],
            "relative": "src/main.rs",
            "folderOfFirst": "app",
        })
    );

    host.close_document(&uri).unwrap();
    let state = run(&mut host, "workspaceDocs.report");
    let all = reports(&host);
    assert_eq!(
        all[5],
        json!({"kind": "close", "uri": "file:///work/app/src/main.rs", "isClosed": true})
    );
    assert_eq!(state["documents"], json!([]));

    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

fn apply_edit_round_trip(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let uri = Uri::file("/work/a.txt", false);
    host.open_document(&uri, "plaintext", "one\ntwo").unwrap();

    let report = run(&mut host, "workspaceDocs.edit");
    // The editor applied the edit...
    assert_eq!(
        host.editor().document_text(&uri).as_deref(),
        Some("// edited\none\ntwo")
    );
    assert_eq!(host.editor().edits().len(), 1);
    // ...and the extension's document was already up to date when
    // `applyEdit` resolved.
    assert_eq!(report["applied"], true);
    assert_eq!(report["text"], "// edited\none\ntwo");
    assert_eq!(report["version"], 2);

    // An editor that refuses: `applyEdit` resolves false, nothing changes.
    host.editor().set_refuse_edits(true);
    let report = run(&mut host, "workspaceDocs.edit");
    assert_eq!(report["applied"], false);
    assert_eq!(report["version"], 2);
    assert_eq!(
        host.editor().document_text(&uri).as_deref(),
        Some("// edited\none\ntwo")
    );

    host.shutdown().expect("shutdown");
}

fn positions_and_unicode(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let uri = Uri::file("/work/u.txt", false);
    host.open_document(&uri, "plaintext", "a😀b\r\ncafé\r\n")
        .unwrap();
    let report = run(&mut host, "workspaceDocs.positions");
    assert_eq!(report["lineCount"], 3);
    assert_eq!(report["eol"], 2); // vscode.EndOfLine.CRLF
    assert_eq!(report["end"], json!([2, 0]));
    assert_eq!(report["offsetOfLine1"], 6); // a + 😀(2) + b + \r\n
    assert_eq!(report["clamped"], json!([0, 1])); // not inside the surrogate pair
    assert_eq!(report["line1"], "café");
    assert_eq!(report["range"], "a😀");
    host.shutdown().expect("shutdown");
}

fn uris(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let report = run(&mut host, "workspaceDocs.uris");
    assert_eq!(report["string"], "file:///tmp/a%20b/%C3%A9.txt");
    assert_eq!(report["roundTrip"], "/tmp/a b/é.txt");
    assert_eq!(report["drive"], "/c:/Users/Ann/x.txt");
    assert_eq!(report["withFragment"], "file:///tmp/a%20b/%C3%A9.txt#L3");
    host.shutdown().expect("shutdown");
}

#[test]
fn node_document_lifecycle() {
    document_lifecycle(&node_runtime());
}

#[test]
fn deno_document_lifecycle() {
    native_osscode_testkit::require!(Deno);
    document_lifecycle(&deno_runtime());
}

#[test]
fn node_apply_edit_round_trip() {
    apply_edit_round_trip(&node_runtime());
}

#[test]
fn deno_apply_edit_round_trip() {
    native_osscode_testkit::require!(Deno);
    apply_edit_round_trip(&deno_runtime());
}

#[test]
fn node_positions_and_unicode() {
    positions_and_unicode(&node_runtime());
}

#[test]
fn deno_positions_and_unicode() {
    native_osscode_testkit::require!(Deno);
    positions_and_unicode(&deno_runtime());
}

#[test]
fn node_uris() {
    uris(&node_runtime());
}

#[test]
fn deno_uris() {
    native_osscode_testkit::require!(Deno);
    uris(&deno_runtime());
}
