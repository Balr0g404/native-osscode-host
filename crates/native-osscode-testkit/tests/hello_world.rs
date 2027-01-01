use native_osscode_api::MessageSeverity;
use native_osscode_core::{ExtensionHost, HostError};
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::Permissions;
use native_osscode_testkit::{launch_fixture, node_runtime, TestHost};
use std::path::Path;

/// End-to-end scenario (docs/PLAN.md §29): a real Hello World VS Code extension,
/// run under the Node runtime, driven through `ExtensionHost` into the Rust
/// `TestEditor` over the JSON Lines transport.
#[test]
fn hello_world_extension_shows_information_message() {
    let mut host = launch_fixture("hello-world").expect("launch node runtime");
    assert!(host.pid().is_some(), "node runs as a local process");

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
        "node runtime should exit cleanly: {status}"
    );
}

#[test]
fn unknown_command_is_reported_as_runtime_error() {
    let mut host = launch_fixture("hello-world").expect("launch node runtime");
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
    let host = launch_fixture("hello-world").expect("launch node runtime");
    let pid = host.pid().expect("local process");
    drop(host);
    // Drop kills and reaps the child; if it did not, the test process would
    // still own a live `node` here. Reaching this point without hanging is
    // the assertion on every OS; on Linux we can also check /proc.
    #[cfg(target_os = "linux")]
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "node runtime {pid} still running after drop"
    );
    let _ = pid;
}

/// Tests run in the folder of their crate.
#[test]
fn an_extension_folder_can_be_relative() {
    for (runtime, limited) in [
        (node_runtime(), false),
        (
            node_runtime().with_permissions(Permissions {
                network: true,
                ..Permissions::default()
            }),
            true,
        ),
    ] {
        let directory = Path::new("../../fixtures/hello-world");
        let (host, notifications) =
            ExtensionHost::launch(&runtime, &NativePlatform, directory).expect("launch");
        let mut host = TestHost::new(host, notifications);
        host.activate()
            .unwrap_or_else(|error| panic!("limited: {limited}: {error}"));
        host.shutdown().expect("shutdown");
    }
}
