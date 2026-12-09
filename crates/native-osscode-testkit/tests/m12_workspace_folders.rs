//! M12 (docs/PLAN.md §29): `vscode.workspace.workspaceFolders`,
//! `onDidChangeWorkspaceFolders` and `getWorkspaceFolder`, end to end on
//! Node, using fixtures/workspace-folders. Ported from the M12 workspace
//! folder work that was developed in parallel with the M10–M12 runtime
//! shims, so its regression cases run against the implementation in
//! runtimes/shared/workspace.cjs.

use native_osscode_api::workspace::Uri;
use native_osscode_api::MessageSeverity;
use native_osscode_testkit::launch_fixture;

/// `workspaceFolders` is `undefined` until a folder is set, the change
/// event fires only for real diffs, and `getWorkspaceFolder` matches a
/// document against the folders the editor reported.
#[test]
fn workspace_folders_are_reported_changed_and_matched() {
    let mut host = launch_fixture("workspace-folders").expect("launch node runtime");
    host.activate().expect("activate extension");

    // No workspace open yet.
    host.execute_command("workspaceFolders.report")
        .expect("execute command");

    host.set_workspace_folders(vec![(Uri::file("/root", false), "root".into())])
        .unwrap();
    host.execute_command("workspaceFolders.report")
        .expect("execute command");

    // A full replacement with none left closes the workspace again.
    host.set_workspace_folders(vec![]).unwrap();
    host.execute_command("workspaceFolders.report")
        .expect("execute command");

    assert_eq!(
        host.editor().messages(),
        vec![
            // Before any folder was ever set.
            (MessageSeverity::Information, "folders:none".to_string()),
            (MessageSeverity::Information, "events:".to_string()),
            (MessageSeverity::Information, "match:none".to_string()),
            // After setting `[root]`.
            (
                MessageSeverity::Information,
                "folders:0:root:file:///root".to_string()
            ),
            (
                MessageSeverity::Information,
                "events:added:root|removed:".to_string()
            ),
            (MessageSeverity::Information, "match:root".to_string()),
            // After setting `[]`.
            (MessageSeverity::Information, "folders:none".to_string()),
            (
                MessageSeverity::Information,
                "events:added:root|removed:;added:|removed:root".to_string()
            ),
            (MessageSeverity::Information, "match:none".to_string()),
        ]
    );
}

/// Re-pushing an identical folder list, or renaming a folder while keeping
/// its uri, must not fire `onDidChangeWorkspaceFolders`: the diff is keyed
/// on uri. The rename is still visible through `workspaceFolders` at once.
#[test]
fn reordering_or_renaming_in_place_does_not_fire_a_change_event() {
    let mut host = launch_fixture("workspace-folders").expect("launch node runtime");
    host.activate().expect("activate extension");

    let root = |name: &str| (Uri::file("/root", false), name.to_string());
    host.set_workspace_folders(vec![root("root")]).unwrap();
    host.set_workspace_folders(vec![root("root")]).unwrap(); // identical re-push
    host.set_workspace_folders(vec![root("ROOT")]).unwrap(); // rename only, same uri

    host.execute_command("workspaceFolders.report")
        .expect("execute command");

    let messages = host.editor().messages();
    assert!(
        messages.contains(&(
            MessageSeverity::Information,
            "folders:0:ROOT:file:///root".to_string()
        )),
        "the rename itself is reflected: {messages:?}"
    );
    assert!(
        messages.contains(&(
            MessageSeverity::Information,
            "events:added:root|removed:".to_string()
        )),
        "only the first, real change fired an event: {messages:?}"
    );
    assert_eq!(
        messages
            .iter()
            .filter(|(_, text)| text.starts_with("events:"))
            .count(),
        1,
        "{messages:?}"
    );
}

/// `getWorkspaceFolder` picks the longest matching folder, whatever order
/// the folders were pushed in.
#[test]
fn nested_folders_use_the_longest_match_regardless_of_push_order() {
    let mut host = launch_fixture("workspace-folders").expect("launch node runtime");
    host.activate().expect("activate extension");

    let root = (Uri::file("/root", false), "root".to_string());
    let nested = (Uri::file("/root/nested", false), "nested".to_string());

    host.set_workspace_folders(vec![nested.clone(), root.clone()])
        .unwrap();
    host.execute_command("workspaceFolders.reportNested")
        .expect("execute command");

    host.set_workspace_folders(vec![root, nested]).unwrap();
    host.execute_command("workspaceFolders.reportNested")
        .expect("execute command");

    assert_eq!(
        host.editor().messages(),
        vec![
            (
                MessageSeverity::Information,
                "nestedMatch:nested".to_string()
            ),
            (
                MessageSeverity::Information,
                "nestedMatch:nested".to_string()
            ),
        ],
        "the nested folder wins both times, regardless of push order"
    );
}
