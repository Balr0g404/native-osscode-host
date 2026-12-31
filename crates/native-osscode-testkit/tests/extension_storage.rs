//! What an `ExtensionContext` keeps for an extension (`globalState`,
//! `workspaceState`, the storage folders), from one run to the next, end to
//! end on Node and Deno, using fixtures/extension-storage.

use native_osscode_api::workspace::Uri;
use native_osscode_runtime::{ExtensionRuntime, Storage};
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const ID: &str = "native-osscode-host.extension-storage";

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "native-osscode-storage-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Not created: the runtime does it.
    fn storage(&self) -> PathBuf {
        self.0.join("storage")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn node_in(storage: &Path) -> impl ExtensionRuntime {
    node_runtime().with_storage(Storage::Directory(storage.to_path_buf()))
}

/// The fixture, activated in the workspace `folder` (none: no folder open).
fn start(runtime: &dyn ExtensionRuntime, folder: Option<&str>) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "extension-storage").expect("launch");
    if let Some(folder) = folder {
        host.set_workspace_folders(vec![(Uri::file(folder, false), "work".into())])
            .unwrap();
    }
    host.activate().expect("activate");
    host
}

fn report(host: &mut TestHost) -> Value {
    host.execute_command_returning("storage.report", Vec::new())
        .expect("report")
        .expect("a report")
}

fn set(host: &mut TestHost, arguments: Vec<Value>) {
    host.execute_command_with("storage.set", arguments)
        .expect("set");
}

fn state_is_kept_from_one_run_to_the_next(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime, Some("/one"));
    assert_eq!(report(&mut host)["global"], Value::Null);
    set(&mut host, vec![json!({ "n": 1 })]);
    let first = report(&mut host);
    host.shutdown().expect("shutdown");

    let mut host = start(runtime, Some("/one"));
    let second = report(&mut host);
    assert_eq!(second["global"], json!({ "n": 1 }));
    assert_eq!(second["workspace"], json!({ "n": 1 }));
    assert_eq!(second["globalStorage"], first["globalStorage"]);
    assert_eq!(second["storage"], first["storage"]);
    // Never written to disk: see SECURITY.md.
    assert_eq!(second["secret"], Value::Null);
    // `undefined` removes the key.
    set(&mut host, vec![Value::Null]);
    host.shutdown().expect("shutdown");

    let mut host = start(runtime, Some("/one"));
    assert_eq!(report(&mut host)["globalKeys"], json!([]));
    host.shutdown().expect("shutdown");
}

#[test]
fn state_is_kept_on_node() {
    let work = TempDir::new("node");
    state_is_kept_from_one_run_to_the_next(&node_in(&work.storage()));
}

#[test]
fn state_is_kept_on_deno() {
    require!(Deno);
    let work = TempDir::new("deno");
    let runtime = deno_runtime().with_storage(Storage::Directory(work.storage()));
    state_is_kept_from_one_run_to_the_next(&runtime);
}

#[test]
fn each_workspace_has_its_own_state_and_folder() {
    let work = TempDir::new("workspaces");
    let runtime = node_in(&work.storage());
    let mut one = start(&runtime, Some("/one"));
    set(&mut one, vec![json!("one")]);
    let first = report(&mut one);
    one.shutdown().expect("shutdown");

    let mut two = start(&runtime, Some("/two"));
    let second = report(&mut two);
    assert_eq!(second["global"], "one");
    assert_eq!(second["workspace"], Value::Null);
    assert_eq!(second["globalStorage"], first["globalStorage"]);
    assert_ne!(second["storage"], first["storage"]);
    two.shutdown().expect("shutdown");
}

#[test]
fn without_a_workspace_there_is_no_workspace_storage() {
    let work = TempDir::new("no-workspace");
    let runtime = node_in(&work.storage());
    let mut host = start(&runtime, None);
    set(&mut host, vec![json!("window")]);
    let found = report(&mut host);
    assert_eq!(found["storage"], Value::Null);
    assert_eq!(found["workspace"], "window");
    host.shutdown().expect("shutdown");

    let mut host = start(&runtime, None);
    let found = report(&mut host);
    assert_eq!(found["global"], "window");
    assert_eq!(found["workspace"], Value::Null);
    host.shutdown().expect("shutdown");
}

#[test]
fn two_runtimes_of_one_extension_keep_each_others_keys() {
    let work = TempDir::new("shared");
    let runtime = node_in(&work.storage());
    let mut one = start(&runtime, None);
    let mut two = start(&runtime, None);
    set(&mut one, vec![json!(1), json!("one")]);
    one.shutdown().expect("shutdown");
    set(&mut two, vec![json!(2), json!("two")]);
    two.shutdown().expect("shutdown");

    let mut host = start(&runtime, None);
    assert_eq!(report(&mut host)["globalKeys"], json!(["one", "two"]));
    host.shutdown().expect("shutdown");
}

#[test]
fn a_damaged_state_file_and_a_value_json_cannot_hold_do_no_harm() {
    let work = TempDir::new("damaged");
    let state = work.storage().join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join(format!("{ID}.json")), "{ \"value\": ").unwrap();
    let runtime = node_in(&work.storage());

    let mut host = start(&runtime, None);
    assert_eq!(report(&mut host)["globalKeys"], json!([]));
    assert_eq!(
        host.execute_command_returning("storage.cyclic", Vec::new())
            .unwrap(),
        Some(json!("refused"))
    );
    set(&mut host, vec![json!("kept")]);
    host.shutdown().expect("shutdown");

    let mut host = start(&runtime, None);
    assert_eq!(report(&mut host)["globalKeys"], json!(["value"]));
    host.shutdown().expect("shutdown");
}

/// `Storage::Session` is the tests' default, and what a runtime falls back
/// to when the folder it is given cannot be used.
#[test]
fn session_storage_is_removed_with_the_runtime() {
    let work = TempDir::new("session");
    let file = work.0.join("a-file");
    std::fs::write(&file, "").unwrap();
    for runtime in [
        node_runtime(),
        node_runtime().with_storage(Storage::Directory(file)),
    ] {
        let mut host = start(&runtime, Some("/one"));
        set(&mut host, vec![json!(1)]);
        let folder = PathBuf::from(report(&mut host)["globalStorage"].as_str().unwrap());
        assert!(folder.is_dir(), "{}", folder.display());
        host.shutdown().expect("shutdown");
        assert!(!folder.exists(), "{} is left behind", folder.display());

        let mut host = start(&runtime, Some("/one"));
        assert_eq!(report(&mut host)["global"], Value::Null);
        host.shutdown().expect("shutdown");
    }
}

#[cfg(unix)]
#[test]
fn only_the_person_can_enter_the_storage() {
    use std::os::unix::fs::PermissionsExt;

    let work = TempDir::new("modes");
    let runtime = node_in(&work.storage());
    let mut kept = start(&runtime, Some("/one"));
    set(&mut kept, vec![json!(1)]);
    let folder = PathBuf::from(report(&mut kept)["globalStorage"].as_str().unwrap());
    kept.shutdown().expect("shutdown");
    let mut session = start(&node_runtime(), None);
    let temporary = PathBuf::from(report(&mut session)["globalStorage"].as_str().unwrap());
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&work.storage()), 0o700);
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&temporary), 0o700);
    assert_eq!(
        mode(&work.storage().join("state").join(format!("{ID}.json"))),
        0o600
    );
    session.shutdown().expect("shutdown");
}
