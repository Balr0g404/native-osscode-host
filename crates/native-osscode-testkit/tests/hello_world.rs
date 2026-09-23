use native_osscode_protocol::RuntimeMessage;
use native_osscode_testkit::TestEditor;

/// End-to-end M0 scenario (PLAN.md §29): a real Hello World VS Code
/// extension, run under the Node mini-host, driven by the Rust TestEditor
/// over the JSON Lines protocol.
#[test]
fn hello_world_extension_shows_information_message() {
    let mut editor = TestEditor::spawn_fixture("hello-world").expect("spawn node runtime");

    editor.activate().expect("activate extension");
    assert_eq!(
        editor.commands,
        vec!["helloWorld.sayHello".to_string()],
        "extension should have registered exactly one command"
    );

    let response = editor
        .execute_command("helloWorld.sayHello")
        .expect("execute command");
    assert_eq!(
        response,
        RuntimeMessage::ShowInformationMessage {
            message: "Hello World!".to_string()
        }
    );

    let status = editor.shutdown().expect("shutdown runtime");
    assert!(status.success(), "node runtime should exit cleanly");
}
