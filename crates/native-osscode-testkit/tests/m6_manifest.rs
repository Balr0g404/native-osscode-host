//! M6 (docs/PLAN.md §29): what the runtimes do with the manifest's entry
//! points. An extension without code activates as a no-op, as in VS Code.
//! A web-only one is refused by a desktop runtime — this project's choice:
//! VS Code's desktop host silently treats it as a no-op, which hides that
//! the extension does not work.

use native_osscode_core::{ExtensionHost, HostError};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use std::path::PathBuf;

fn declarative_extension_activates_without_code(runtime: &dyn ExtensionRuntime) {
    let mut host = launch_fixture_with_runtime(runtime, "declarative-theme").expect("launch");
    host.activate()
        .unwrap_or_else(|error| panic!("{}: {error}", runtime.kind()));
    assert!(host.editor().commands().is_empty());
    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

fn browser_only_extension_is_refused(runtime: &dyn ExtensionRuntime) {
    let mut host = launch_fixture_with_runtime(runtime, "browser-only").expect("launch");
    match host.activate() {
        Err(HostError::Runtime(message)) => {
            // Not just any failure: the fixture's path contains "browser" too.
            assert!(
                message.contains("no `main`"),
                "{}: {message}",
                runtime.kind()
            )
        }
        other => panic!(
            "{}: expected a runtime error, got {other:?}",
            runtime.kind()
        ),
    }
    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

#[test]
fn node_declarative_extension_activates_without_code() {
    declarative_extension_activates_without_code(&node_runtime());
}

#[test]
fn deno_declarative_extension_activates_without_code() {
    native_osscode_testkit::require!(Deno);
    declarative_extension_activates_without_code(&deno_runtime());
}

#[test]
fn node_browser_only_extension_is_refused() {
    browser_only_extension_is_refused(&node_runtime());
}

#[test]
fn deno_browser_only_extension_is_refused() {
    native_osscode_testkit::require!(Deno);
    browser_only_extension_is_refused(&deno_runtime());
}

/// VS Code tests `main` for truthiness: `""` means no code.
fn empty_main_is_no_code(runtime: &dyn ExtensionRuntime) {
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "native-osscode-empty-main-{}-{}",
        runtime.kind(),
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{ "name": "empty-main", "publisher": "p", "version": "1.0.0",
             "engines": { "vscode": "^1.80.0" }, "main": "" }"#,
    )
    .unwrap();
    let (host, notifications) =
        ExtensionHost::launch(runtime, &NativePlatform, &dir).expect("launch");
    let mut host = TestHost::new(host, notifications);
    let activated = host.activate();
    let _ = host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    activated.unwrap_or_else(|error| panic!("{}: {error}", runtime.kind()));
}

#[test]
fn node_empty_main_is_no_code() {
    empty_main_is_no_code(&node_runtime());
}

#[test]
fn deno_empty_main_is_no_code() {
    native_osscode_testkit::require!(Deno);
    empty_main_is_no_code(&deno_runtime());
}
