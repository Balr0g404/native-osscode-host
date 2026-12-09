//! M4 (docs/PLAN.md §29): exercises the capabilities `RuntimeCapabilities`
//! declares for Node and Deno — ESM entry points, npm dependencies,
//! child_process, worker_threads, module hooks, and a native (N-API)
//! addon — against dedicated fixtures, under both runtimes, so each
//! capability claim in `node.rs` / `deno.rs` is backed by a real run
//! rather than an assertion.
//!
//! `fixtures/native-addon` must be compiled first:
//! `cd fixtures/native-addon && npx --yes node-gyp rebuild` (see README.md).

use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime};

fn run_and_get_message(runtime: &dyn ExtensionRuntime, fixture: &str, command: &str) -> String {
    let mut host = launch_fixture_with_runtime(runtime, fixture)
        .unwrap_or_else(|error| panic!("launch {fixture} under {}: {error}", runtime.kind()));
    host.activate()
        .unwrap_or_else(|error| panic!("activate {fixture} under {}: {error}", runtime.kind()));
    host.execute_command(command).unwrap_or_else(|error| {
        panic!(
            "execute {command} in {fixture} under {}: {error}",
            runtime.kind()
        )
    });
    let messages = host.editor().messages();
    let (status, _editor) = host
        .shutdown()
        .unwrap_or_else(|error| panic!("shutdown {fixture} under {}: {error}", runtime.kind()));
    assert!(
        status.expect("local runtime has an exit status").success(),
        "{fixture} under {} should exit cleanly",
        runtime.kind()
    );
    messages
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("{fixture} under {} sent no message", runtime.kind()))
        .1
}

#[test]
fn node_activates_an_esm_entry_point() {
    let message = run_and_get_message(&node_runtime(), "esm-hello-world", "esmHelloWorld.sayHello");
    assert_eq!(message, "Hello ESM World!");
}

#[test]
fn deno_activates_an_esm_entry_point() {
    native_osscode_testkit::require!(Deno);
    let message = run_and_get_message(&deno_runtime(), "esm-hello-world", "esmHelloWorld.sayHello");
    assert_eq!(message, "Hello ESM World!");
}

#[test]
fn node_activates_a_type_module_entry_point() {
    let message = run_and_get_message(&node_runtime(), "esm-type-module", "esmTypeModule.sayHello");
    assert_eq!(message, "Hello type:module World!");
}

#[test]
fn deno_activates_a_type_module_entry_point() {
    native_osscode_testkit::require!(Deno);
    let message = run_and_get_message(&deno_runtime(), "esm-type-module", "esmTypeModule.sayHello");
    assert_eq!(message, "Hello type:module World!");
}

#[test]
fn node_resolves_an_npm_dependency() {
    let message = run_and_get_message(&node_runtime(), "npm-dependency", "npmDependency.greet");
    assert_eq!(message, "tiny-greeter says hi to native-osscode-host");
}

#[test]
fn deno_resolves_an_npm_dependency() {
    native_osscode_testkit::require!(Deno);
    let message = run_and_get_message(&deno_runtime(), "npm-dependency", "npmDependency.greet");
    assert_eq!(message, "tiny-greeter says hi to native-osscode-host");
}

#[test]
fn node_spawns_a_child_process() {
    let message = run_and_get_message(&node_runtime(), "child-process", "childProcess.run");
    assert_eq!(message, "child process output: child says hi");
}

#[test]
fn deno_spawns_a_child_process() {
    native_osscode_testkit::require!(Deno);
    let message = run_and_get_message(&deno_runtime(), "child-process", "childProcess.run");
    assert_eq!(message, "child process output: child says hi");
}

#[test]
fn node_runs_a_worker_thread() {
    let message = run_and_get_message(&node_runtime(), "worker-threads", "workerThreads.run");
    assert_eq!(message, "worker thread says hi");
}

#[test]
fn deno_runs_a_worker_thread() {
    native_osscode_testkit::require!(Deno);
    let message = run_and_get_message(&deno_runtime(), "worker-threads", "workerThreads.run");
    assert_eq!(message, "worker thread says hi");
}

#[test]
fn node_extension_registers_its_own_module_hook() {
    let message = run_and_get_message(&node_runtime(), "module-hooks", "moduleHooks.greet");
    assert_eq!(message, "Hello from a required .txt module hook!");
}

#[test]
fn deno_extension_registers_its_own_module_hook() {
    native_osscode_testkit::require!(Deno);
    let message = run_and_get_message(&deno_runtime(), "module-hooks", "moduleHooks.greet");
    assert_eq!(message, "Hello from a required .txt module hook!");
}

#[test]
fn node_loads_a_native_addon() {
    native_osscode_testkit::require!(NativeAddon);
    let message = run_and_get_message(&node_runtime(), "native-addon", "nativeAddon.greet");
    assert_eq!(message, "native addon says hi");
}

#[test]
fn deno_loads_a_native_addon() {
    native_osscode_testkit::require!(Deno, NativeAddon);
    let message = run_and_get_message(&deno_runtime(), "native-addon", "nativeAddon.greet");
    assert_eq!(message, "native addon says hi");
}
