//! Manual runnable demo for PLAN.md §29 M0: "VS Code Hello World → Node →
//! fake vscode API → JSON Lines → Rust TestEditor".
//!
//! Run with: `cargo run -p native-osscode-testkit --bin test-editor`

use native_osscode_protocol::RuntimeMessage;
use native_osscode_testkit::TestEditor;

fn main() -> std::io::Result<()> {
    println!("native-osscode-host — M0 proof of concept (Node runtime, Linux)");

    let mut editor = TestEditor::spawn_fixture("hello-world")?;
    println!("spawned Node runtime, activating fixtures/hello-world ...");
    editor.activate()?;
    println!("registered commands: {:?}", editor.commands);

    match editor.execute_command("helloWorld.sayHello")? {
        RuntimeMessage::ShowInformationMessage { message } => {
            println!("extension -> editor: window.showInformationMessage(\"{message}\")");
        }
        other => println!("unexpected response: {other:?}"),
    }

    let status = editor.shutdown()?;
    println!("node runtime exited with status: {status}");

    Ok(())
}
