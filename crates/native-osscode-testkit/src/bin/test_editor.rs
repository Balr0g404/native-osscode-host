//! Manual runnable demo for PLAN.md §29: "VS Code Hello World → Node →
//! fake vscode API → JSON Lines → Rust TestEditor", going through the M2
//! abstractions (Platform, ExtensionRuntime, Transport, EditorHost).
//!
//! Run with: `cargo run -p native-osscode-testkit --bin test-editor`

use native_osscode_core::HostError;
use native_osscode_platform::Os;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{launch_fixture, node_runtime};

fn main() -> Result<(), HostError> {
    let runtime = node_runtime();
    let os = Os::current();
    println!(
        "native-osscode-host — {} runtime on {os:?} ({:?})",
        runtime.kind(),
        runtime.capabilities().platform_support(os)
    );

    let mut host = launch_fixture("hello-world")?;
    println!(
        "spawned runtime (pid {:?}), activating fixtures/hello-world ...",
        host.session().pid()
    );
    host.activate()?;
    println!("registered commands: {:?}", host.editor().commands());

    host.execute_command("helloWorld.sayHello")?;
    for (severity, message) in host.editor().messages() {
        println!("extension -> editor: {severity:?} message \"{message}\"");
    }

    let (status, _editor) = host.shutdown()?;
    match status {
        Some(status) => println!("runtime exited with status: {status}"),
        None => println!("runtime closed"),
    }
    Ok(())
}
