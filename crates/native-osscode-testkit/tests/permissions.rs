//! What a limited extension may reach (docs/PLAN.md M21), as Node and Deno
//! enforce it, using fixtures/permissions.

use native_osscode_core::HostError;
use native_osscode_runtime::{
    Access, ExtensionRuntime, LaunchError, Permissions, RuntimeKind, Storage,
};
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    /// `work` and `work-elsewhere`, each with a `file`, and room for storage.
    fn new(label: &str, kind: RuntimeKind) -> Self {
        // The one of macOS is behind a link.
        let temporary = std::env::temp_dir();
        #[cfg(unix)]
        let temporary = temporary.canonicalize().unwrap();
        let dir = temporary.join(format!(
            "native-osscode-permissions-{label}-{kind}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["work", "work-elsewhere"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join("file"), folder).unwrap();
        }
        Self(dir)
    }

    fn path(&self, path: &str) -> String {
        self.0.join(path).to_str().unwrap().to_string()
    }

    fn only(&self, folder: &str) -> Access {
        Access::Paths(vec![self.0.join(folder)])
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn runtime(
    kind: RuntimeKind,
    storage: &Path,
    permissions: Option<Permissions>,
) -> Box<dyn ExtensionRuntime> {
    let storage = Storage::Directory(storage.join("storage"));
    match (kind, permissions) {
        (RuntimeKind::Deno, None) => Box::new(deno_runtime().with_storage(storage)),
        (RuntimeKind::Deno, Some(permissions)) => Box::new(
            deno_runtime()
                .with_storage(storage)
                .with_permissions(permissions),
        ),
        (_, None) => Box::new(node_runtime().with_storage(storage)),
        (_, Some(permissions)) => Box::new(
            node_runtime()
                .with_storage(storage)
                .with_permissions(permissions),
        ),
    }
}

fn start(kind: RuntimeKind, dir: &TempDir, permissions: Option<Permissions>) -> TestHost {
    let runtime = runtime(kind, &dir.0, permissions);
    let mut host = launch_fixture_with_runtime(&*runtime, "permissions").expect("launch");
    host.activate().expect("activate");
    host
}

fn attempt(host: &mut TestHost, what: &str, argument: impl Into<Value>) -> Value {
    host.execute_command_returning("permissions.try", vec![json!(what), argument.into()])
        .expect("the command answers")
        .expect("with a value")
}

#[track_caller]
fn allowed(host: &mut TestHost, what: &str, argument: impl Into<Value>, expected: Value) {
    let result = attempt(host, what, argument);
    assert_eq!(result, json!({ "done": expected }), "{what}");
}

#[track_caller]
fn refused(host: &mut TestHost, what: &str, argument: impl Into<Value>) {
    let result = attempt(host, what, argument);
    assert!(result.get("refused").is_some(), "{what}: {result}");
}

/// The network open, so that every version of Node accepts the rest.
fn limits(read: Access, write: Access) -> Permissions {
    Permissions {
        read,
        write,
        network: true,
        run: false,
    }
}

fn files_and_programs_are_limited(kind: RuntimeKind) {
    let dir = TempDir::new("files", kind);
    let permissions = limits(dir.only("work"), Access::default());
    let mut host = start(kind, &dir, Some(permissions));
    for read in ["read", "read through the API"] {
        allowed(&mut host, read, dir.path("work/file"), json!("work"));
        refused(&mut host, read, dir.path("work-elsewhere/file"));
        refused(&mut host, read, dir.path("work/../work-elsewhere/file"));
    }
    refused(&mut host, "write", dir.path("work/new"));
    refused(&mut host, "run", Value::Null);
    host.shutdown().expect("shutdown");

    // What can be written can be read, and nothing else can.
    let permissions = limits(Access::default(), dir.only("work"));
    let mut host = start(kind, &dir, Some(permissions));
    allowed(&mut host, "write", dir.path("work/new"), Value::Null);
    allowed(&mut host, "read", dir.path("work/new"), json!("written"));
    refused(&mut host, "write", dir.path("work-elsewhere/new"));
    refused(&mut host, "read", dir.path("work-elsewhere/file"));
    host.shutdown().expect("shutdown");
    assert!(!dir.0.join("work-elsewhere/new").exists());

    let mut host = start(kind, &dir, Some(limits(Access::All, Access::default())));
    allowed(
        &mut host,
        "read",
        dir.path("work-elsewhere/file"),
        json!("work-elsewhere"),
    );
    refused(&mut host, "write", dir.path("work/other"));
    host.shutdown().expect("shutdown");
}

#[test]
fn node_limits_files_and_programs() {
    files_and_programs_are_limited(RuntimeKind::Node);
}

#[test]
fn deno_limits_files_and_programs() {
    require!(Deno);
    files_and_programs_are_limited(RuntimeKind::Deno);
}

fn programs_run_when_allowed(kind: RuntimeKind) {
    let dir = TempDir::new("run", kind);
    let permissions = Permissions {
        run: true,
        ..limits(Access::default(), Access::default())
    };
    let mut host = start(kind, &dir, Some(permissions));
    allowed(&mut host, "run", Value::Null, json!("ran"));
    allowed(&mut host, "worker", Value::Null, json!("worked"));
    host.shutdown().expect("shutdown");
}

#[test]
fn node_runs_programs_when_allowed() {
    programs_run_when_allowed(RuntimeKind::Node);
}

#[test]
fn deno_runs_programs_when_allowed() {
    require!(Deno);
    programs_run_when_allowed(RuntimeKind::Deno);
}

fn the_network_is_limited(kind: RuntimeKind) {
    let dir = TempDir::new("network", kind);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let open = limits(Access::default(), Access::default());
    let mut host = start(kind, &dir, Some(open));
    allowed(&mut host, "connect", port, json!("connected"));
    host.shutdown().expect("shutdown");

    let runtime = runtime(kind, &dir.0, Some(Permissions::default()));
    let mut host = match launch_fixture_with_runtime(&*runtime, "permissions") {
        Ok(host) => host,
        // Node before 25: the extension does not start, rather than start
        // with more than it was given.
        Err(HostError::Launch(LaunchError::CannotEnforce { kind, what })) => {
            assert_eq!(kind, RuntimeKind::Node);
            assert!(what.contains("network"), "{what}");
            return;
        }
        Err(error) => panic!("{error}"),
    };
    host.activate().expect("activate");
    refused(&mut host, "connect", port);
    // Deno allows this site without being told to.
    refused(&mut host, "import", "https://esm.sh/is-odd@3.0.1");
    host.shutdown().expect("shutdown");
}

#[test]
fn node_limits_the_network_or_does_not_start() {
    the_network_is_limited(RuntimeKind::Node);
}

#[test]
fn deno_limits_the_network() {
    require!(Deno);
    the_network_is_limited(RuntimeKind::Deno);
}

fn state_is_kept_apart(kind: RuntimeKind) {
    let dir = TempDir::new("state", kind);
    let folder = |permissions| {
        let mut host = start(kind, &dir, permissions);
        let kept = attempt(&mut host, "keep state", Value::Null);
        host.shutdown().expect("shutdown");
        PathBuf::from(kept["done"].as_str().unwrap_or_else(|| panic!("{kept}")))
    };
    let free = folder(None);
    let limits = limits(Access::default(), Access::default());
    let limited = folder(Some(limits.clone()));
    let own = dir
        .0
        .join("storage/limited/native-osscode-host.permissions");
    assert!(limited.starts_with(&own), "{}", limited.display());
    assert!(!free.starts_with(&own), "{}", free.display());

    // Others run what they downloaded there.
    let mut host = start(kind, &dir, Some(limits));
    let file = free.join("file").to_str().unwrap().to_string();
    refused(&mut host, "write", file);
    host.shutdown().expect("shutdown");
}

#[test]
fn node_keeps_the_state_of_a_limited_extension_apart() {
    state_is_kept_apart(RuntimeKind::Node);
}

#[test]
fn deno_keeps_the_state_of_a_limited_extension_apart() {
    require!(Deno);
    state_is_kept_apart(RuntimeKind::Deno);
}

/// Node takes `*` for anything, Deno `,` for the next path: such a folder
/// would give more than itself.
#[test]
fn a_path_the_runtime_would_misread_is_refused() {
    for (kind, name) in [(RuntimeKind::Node, "a*"), (RuntimeKind::Deno, "a,b")] {
        let dir = TempDir::new("special", kind);
        let permissions = limits(dir.only(name), Access::default());
        let runtime = runtime(kind, &dir.0, Some(permissions));
        if kind == RuntimeKind::Deno {
            require!(Deno);
        }
        match launch_fixture_with_runtime(&*runtime, "permissions").err() {
            Some(HostError::Launch(LaunchError::CannotEnforce { what, .. })) => {
                assert!(what.contains(name), "{what}");
            }
            other => panic!("{other:?}"),
        }
    }
}

/// As the temporary folder of macOS, and many a home folder.
#[cfg(unix)]
#[test]
fn a_limited_extension_can_be_under_a_link() {
    use native_osscode_core::ExtensionHost;
    use native_osscode_platform::NativePlatform;

    for kind in [RuntimeKind::Node, RuntimeKind::Deno] {
        if kind == RuntimeKind::Deno {
            require!(Deno);
        }
        let dir = TempDir::new("link", kind);
        let real = dir.0.join("work/extension");
        std::fs::create_dir(&real).unwrap();
        for file in ["package.json", "extension.js", "worker.js"] {
            let source = native_osscode_testkit::fixture_dir("permissions").join(file);
            std::fs::copy(source, real.join(file)).unwrap();
        }
        std::os::unix::fs::symlink(dir.0.join("work"), dir.0.join("link")).unwrap();
        let permissions = limits(dir.only("link"), Access::default());
        let runtime = runtime(kind, &dir.0, Some(permissions));
        let (host, notifications) =
            ExtensionHost::launch(&*runtime, &NativePlatform, &dir.0.join("link/extension"))
                .expect("launch");
        let mut host = TestHost::new(host, notifications);
        host.activate().expect("activate");
        for file in ["link/file", "work/file"] {
            allowed(&mut host, "read", dir.path(file), json!("work"));
        }
        host.shutdown().expect("shutdown");
    }
}
