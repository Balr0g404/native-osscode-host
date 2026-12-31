use native_osscode_api::MessageSeverity;
use native_osscode_core::HostError;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime};

/// Same end-to-end scenario as `hello_world.rs` (docs/PLAN.md §29, M3), run under
/// the Deno runtime instead of Node — proof the fixture and the wire
/// protocol are runtime-agnostic.
#[test]
fn hello_world_extension_shows_information_message() {
    native_osscode_testkit::require!(Deno);
    let mut host =
        launch_fixture_with_runtime(&deno_runtime(), "hello-world").expect("launch deno runtime");
    assert!(host.pid().is_some(), "deno runs as a local process");

    host.activate().expect("activate extension");
    assert_eq!(
        host.editor().commands(),
        vec!["helloWorld.sayHello".to_string()],
        "extension should have registered exactly one command"
    );

    host.execute_command("helloWorld.sayHello")
        .expect("execute command");
    assert_eq!(
        host.editor().messages(),
        vec![(MessageSeverity::Information, "Hello World!".to_string())]
    );

    let (status, _editor) = host.shutdown().expect("shutdown runtime");
    let status = status.expect("local runtime has an exit status");
    assert!(
        status.success(),
        "deno runtime should exit cleanly: {status}"
    );
}

#[test]
fn unknown_command_is_reported_as_runtime_error() {
    native_osscode_testkit::require!(Deno);
    let mut host =
        launch_fixture_with_runtime(&deno_runtime(), "hello-world").expect("launch deno runtime");
    host.activate().expect("activate extension");

    match host.execute_command("helloWorld.doesNotExist") {
        Err(HostError::Runtime(message)) => {
            assert!(message.contains("helloWorld.doesNotExist"), "{message}")
        }
        other => panic!("expected a runtime error, got {other:?}"),
    }

    // The runtime survives a failed command.
    host.execute_command("helloWorld.sayHello")
        .expect("execute command after error");
    let (status, _editor) = host.shutdown().expect("shutdown runtime");
    assert!(status.expect("exit status").success());
}

#[test]
fn dropping_the_host_does_not_leak_the_runtime() {
    native_osscode_testkit::require!(Deno);
    let host =
        launch_fixture_with_runtime(&deno_runtime(), "hello-world").expect("launch deno runtime");
    let pid = host.pid().expect("local process");
    drop(host);
    #[cfg(target_os = "linux")]
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "deno runtime {pid} still running after drop"
    );
    let _ = pid;
}
