//! The `vscode` API beyond documents and language features, end to end
//! against real runtimes, using fixtures/api-surface: files and watchers,
//! `openTextDocument` from disk, tasks, terminals, `l10n`, `authentication`,
//! and the accepted subsystems (tree views, webviews, SCM, tests...).

use native_osscode_api::workspace::Uri;
use native_osscode_api::{Answer, Ask, MessageSeverity};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use serde_json::{json, Value};

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "api-surface").expect("launch");
    host.activate().expect("activate");
    host
}

fn run(host: &mut TestHost, command: &str) -> Value {
    host.execute_command_returning(command, vec![])
        .unwrap_or_else(|error| panic!("{command}: {error}"))
        .unwrap_or_else(|| panic!("{command} returned nothing"))
}

fn l10n(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    assert_eq!(
        run(&mut host, "apiSurface.l10n"),
        json!([
            "Hello Ada, you are 36",
            "Named record",
            "Object form",
            "Unknown {7} stays",
            true
        ])
    );
}

fn workspace_trust(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let trust = |host: &mut TestHost| run(host, "apiSurface.trust");
    // Trusted until the editor says otherwise.
    assert_eq!(trust(&mut host), json!({ "trusted": true, "grants": 0 }));
    host.set_workspace_trusted(false).unwrap();
    assert_eq!(trust(&mut host), json!({ "trusted": false, "grants": 0 }));
    host.set_workspace_trusted(true).unwrap();
    assert_eq!(trust(&mut host), json!({ "trusted": true, "grants": 1 }));
    // Withdrawing trust takes a restart, as in VS Code.
    host.set_workspace_trusted(false).unwrap();
    assert_eq!(trust(&mut host), json!({ "trusted": true, "grants": 1 }));
}

fn authentication(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.authentication");
    assert_eq!(result["noProvider"], Value::Null);
    assert_eq!(
        result["insisting"],
        "No authentication provider 'nobody' is currently registered."
    );
    assert_eq!(
        result["silent"],
        Value::Null,
        "no session until one is created"
    );
    assert_eq!(result["created"], "s1");
    assert_eq!(result["again"], "s1", "the session is reused");
    assert_eq!(result["accounts"], json!(["Ada"]));
    assert_eq!(result["notified"], 1);
    assert_eq!(
        result["duplicate"],
        "An authentication provider with id 'fixture' is already registered."
    );
    assert_eq!(result["afterDispose"], Value::Null);
}

fn files(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.files");
    assert_eq!(result["read"], "const vscode");
    // The default exclude is `files.exclude`: `.git` goes, `node_modules` stays.
    assert_eq!(
        result["allTs"],
        json!(["a.ts", "node_modules/dep/f.ts", "src/c.ts", "src/deep/d.ts"])
    );
    assert_eq!(
        result["noExclude"],
        json!([
            ".git/g.ts",
            "a.ts",
            "node_modules/dep/f.ts",
            "src/c.ts",
            "src/deep/d.ts"
        ])
    );
    assert_eq!(
        result["excludeNodeModules"],
        json!([".git/g.ts", "a.ts", "src/c.ts", "src/deep/d.ts"]),
        "an exclude pattern replaces the default one"
    );
    assert_eq!(
        result["braces"],
        json!(["src/c.ts", "src/deep/d.ts", "src/deep/e.md"])
    );
    assert_eq!(
        result["name"],
        json!(["src/deep/d.ts"]),
        "a bare name matches at any depth"
    );
    assert_eq!(result["limited"], 2);
    assert_eq!(result["encoded"], json!([104, 195, 169]));
    assert_eq!(result["decoded"], "hé");
}

fn watch(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.watch");
    assert_eq!(
        result["created"],
        json!(["one.txt", "sub/two.txt"]),
        "{result}"
    );
    assert_eq!(result["changed"], true, "{result}");
    assert_eq!(result["deleted"], json!(["one.txt"]), "{result}");
    assert_eq!(
        result["ignoredLog"], false,
        "only the pattern's files: {result}"
    );
}

fn open(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.open");
    assert_eq!(result["languageId"], "python");
    assert_eq!(result["lineCount"], 3);
    assert_eq!(result["same"], true);
    assert_eq!(result["listed"], true);
    assert_eq!(result["untitled"], json!([true, "markdown", "# hi"]));
    assert_eq!(
        result["opened"],
        json!(["file", "untitled"]),
        "opened once each"
    );
    assert!(
        result["blob.bin"]
            .as_str()
            .unwrap()
            .ends_with("it is a binary file"),
        "{result}"
    );
    assert!(
        result["missing.txt"]
            .as_str()
            .unwrap()
            .ends_with("file not found"),
        "{result}"
    );
}

fn provider_commands_ask_the_registered_providers(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.providers");
    assert_eq!(result["hovers"], json!([["says hello"]]), "{result}");
    assert_eq!(result["definitions"], json!([[0, 5]]), "{result}");
    assert_eq!(result["completions"], json!(["alpha", "beta"]), "{result}");
    assert_eq!(result["symbols"], json!(["world"]), "{result}");
    assert_eq!(result["edits"], json!(["HELLO"]), "{result}");
    assert_eq!(result["none"], json!([]), "{result}");
    assert_eq!(result["references"], 2, "{result}");
    assert_eq!(result["renamed"], 1, "{result}");
    assert_eq!(
        result["actions"],
        json!(["fix it", "refactor it"]),
        "{result}"
    );
}

fn ending_a_task_ends_what_it_started(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.group");
    assert_eq!(result["aliveBefore"], true, "{result}");
    assert_eq!(result["goneAfter"], true, "{result}");
}

fn tasks(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.task");
    assert_eq!(
        result["log"],
        json!([
            "start shell",
            "process shell exit 0",
            "end shell",
            "start failing",
            "process failing exit 3",
            "end failing",
            "start process",
            "process process exit 0",
            "end process",
            "start missing",
            "process missing exit undefined",
            "end missing"
        ]),
        "{result}"
    );
    assert_eq!(result["fetched"], json!(["provided"]));
    assert_eq!(result["none"], 0);
    assert_eq!(result["running"], 0);
    let outputs = host.editor().outputs();
    let text = |channel: &str| {
        outputs
            .iter()
            .filter(|(name, _)| name == channel)
            .map(|(_, text)| text.as_str())
            .collect::<String>()
    };
    // cmd.exe's echo prints the quotes it was given.
    let echoed = if cfg!(windows) {
        "\"it works\" \"quote'd\"\r\n"
    } else {
        "it works quote'd\n"
    };
    assert_eq!(text("Task - shell"), echoed, "arguments are quoted");
    assert_eq!(text("Task - process").trim_end(), "from node");
}

fn terminals(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.terminal");
    assert_eq!(
        result["events"],
        json!(["open fixture", "close fixture", "open pty", "close pty"]),
        "{result}"
    );
    assert_eq!(result["closed"], 0);
    assert_eq!(result["ptyClosed"], 0);
    assert_eq!(result["remaining"], 0);
    let outputs = host.editor().outputs();
    let text = |channel: &str| {
        outputs
            .iter()
            .filter(|(name, _)| name == channel)
            .map(|(_, text)| text.as_str())
            .collect::<String>()
    };
    let shown = text("Terminal: fixture");
    if cfg!(windows) {
        // cmd.exe also shows its banner and prompt, as in a terminal.
        assert!(shown.contains("from-terminal\r\n"), "{shown:?}");
    } else {
        assert_eq!(shown, "from-terminal\n");
    }
    assert_eq!(text("Terminal: pty"), "pty says hi\r\n");
}

fn accepted(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.accepted");
    assert_eq!(result["treeSelection"], 0);
    assert_eq!(result["webviewHtml"], "<p>x</p>");
    assert_eq!(
        result["posted"], true,
        "kept for the document until it is there"
    );
    assert_eq!(result["scm"], json!(["git2", "changes", ""]));
    assert_eq!(result["tests"], json!([1, 1, "i", true]));
    assert_eq!(result["decoration"], "string");
    assert_eq!(result["participants"], json!(["p"]));
    assert_eq!(result["debug"], json!([true, 0, false]));
    assert_eq!(result["lm"], json!([0, 0]));
    assert_eq!(result["window"], json!([true, 0, 0]));
    assert_eq!(result["env"], json!([3, false, true, false]));
    assert_eq!(result["notebookError"], "notebooks are not supported");
}

fn classes(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.classes");
    assert_eq!(result["shell"], json!(["ls", ["-l"], "/tmp", null]));
    assert_eq!(result["line"], json!(["ls -l", null]));
    assert_eq!(result["proc"], json!(["node", ["-v"]]));
    assert_eq!(result["task"], json!(["n", "s", 1, true, ["$tsc"]]));
    assert_eq!(result["groups"], json!(["build", "Test"]));
    assert_eq!(result["item"], json!(["label", 1, "/a/b", null]));
    assert_eq!(
        result["error"],
        json!([true, "FileNotFound", "FileNotFound (FileSystemError)", "/x"])
    );
    assert_eq!(result["message"], json!(["e", "a"]));
    // `base` is the fsPath, written the OS's way, as in VS Code.
    let base = if cfg!(windows) { "\\base" } else { "/base" };
    assert_eq!(result["relative"], json!([base, "/base"]));
}

fn commands(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let result = run(&mut host, "apiSurface.commands");
    assert_eq!(result["listed"], true);
}

fn prompts(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let editor = host.editor();
    // In the order the fixture asks. A question beyond them is dismissed.
    for answer in [
        Answer::Choices(vec![1]),                         // 'choose': No
        Answer::Choices(vec![0]),                         // modal: Ok
        Answer::Text(Some("ab".into())),                  // too short...
        Answer::Text(Some("abc".into())),                 // ...asked again
        Answer::Text(None),                               // dismissed input
        Answer::Text(Some("clip".into())),                // clipboard read
        Answer::Done(true),                               // clipboard write
        Answer::Text(None),                               // clipboard unavailable
        Answer::Done(true),                               // saveAll
        Answer::Done(false),                              // save: refused
        Answer::Uris(vec![Uri::file("/w/b.txt", false)]), // saveAs
        Answer::Done(true),                               // updateWorkspaceFolders
        Answer::Text(Some("typed".into())),               // createInputBox
        Answer::Done(true),                               // setTextDocumentLanguage
        Answer::Done(false),                              // ...refused
    ] {
        editor.queue_answer(answer);
    }
    let result = run(&mut host, "apiSurface.prompts");
    assert_eq!(result["plain"], Value::Null);
    assert_eq!(result["warning"], "No");
    assert_eq!(result["modal"], json!({ "title": "Ok" }));
    assert_eq!(result["input"], "abc");
    assert_eq!(result["validated"], json!(["ab", "abc"]));
    assert_eq!(result["dismissedInput"], Value::Null);
    assert_eq!(result["clipboardRead"], "clip");
    assert_eq!(
        result["clipboardUnavailable"],
        "the clipboard is not available"
    );
    assert_eq!(result["saveAll"], true);
    assert_eq!(result["save"], "undefined");
    assert_eq!(result["saveAs"], "/w/b.txt");
    assert_eq!(
        result["folders"],
        json!([true, false, false]),
        "invalid changes are not even asked"
    );
    assert_eq!(result["inputBox"], json!(["typed"]));
    assert_eq!(result["language"], "markdown");
    assert_eq!(result["languageRefused"], true);

    let asks = host.editor().asks();
    assert!(
        matches!(&asks[0], Ask::Message { severity: MessageSeverity::Warning, items, modal: false, .. } if items == &["Yes", "No"]),
        "{:?}",
        asks[0]
    );
    assert!(
        matches!(&asks[1], Ask::Message { severity: MessageSeverity::Error, modal: true, detail: Some(detail), .. } if detail == "because"),
        "{:?}",
        asks[1]
    );
    assert!(
        matches!(&asks[3], Ask::InputBox { validation_message: Some(why), value: Some(value), .. } if why == "too short" && value == "ab"),
        "the second round says why: {:?}",
        asks[3]
    );
    assert!(
        matches!(&asks[11], Ask::UpdateWorkspaceFolders { start: 0, add, .. } if add.len() == 1)
    );
}

fn what_an_extension_prints_does_not_break_the_protocol(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    assert_eq!(run(&mut host, "apiSurface.noise"), "fine");
    // A second round trip after the noise: the channel still works.
    assert_eq!(run(&mut host, "apiSurface.noise"), "fine");
    let errors: Vec<_> = host
        .editor()
        .messages()
        .into_iter()
        .filter(|(severity, _)| *severity == MessageSeverity::Error)
        .collect();
    assert!(errors.is_empty(), "unreadable messages: {errors:?}");
}

fn the_editors_own_commands_are_asked_of_the_editor(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let editor = host.editor();
    editor.queue_answer(Answer::Text(Some("42".into()))); // workbench.action.files.save
    editor.queue_answer(Answer::Text(None)); // not.a.command
    editor.queue_answer(Answer::Done(true)); // vscode.open
    let result = run(&mut host, "apiSurface.builtins");
    assert_eq!(result["setContext"], Value::Null, "it returns nothing");
    assert_eq!(result["editorCommand"], 42);
    assert_eq!(result["unknown"], "command 'not.a.command' not found");
    assert_eq!(
        result["own"], "fine",
        "its own commands never reach the editor"
    );
    let asks = host.editor().asks();
    assert!(
        matches!(&asks[0], Ask::ExecuteCommand { command, arguments } if command == "workbench.action.files.save" && arguments == &[json!({"a": 1})]),
        "{:?}",
        asks[0]
    );
    assert!(
        matches!(&asks[2], Ask::ShowDocument { .. }),
        "{:?}",
        asks[2]
    );
    assert_eq!(asks.len(), 3, "setContext asked nothing: {asks:?}");
}

/// Everything the host declares as supported must exist in the runtime.
fn declared_apis_exist(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let declared: Vec<&str> = native_osscode_runtime::SHIM_APIS.to_vec();
    let missing = host
        .execute_command_returning("apiSurface.missing", vec![json!(declared)])
        .unwrap()
        .unwrap();
    assert_eq!(missing, json!([]), "declared as supported but absent");
}

macro_rules! both_runtimes {
    ($($name:ident),*) => {
        mod node {
            use super::*;
            $(#[test] fn $name() { super::$name(&node_runtime()); })*
        }
        mod deno {
            use super::*;
            $(#[test] fn $name() { native_osscode_testkit::require!(Deno); super::$name(&deno_runtime()); })*
        }
    };
}

both_runtimes!(
    l10n,
    workspace_trust,
    authentication,
    files,
    watch,
    open,
    tasks,
    ending_a_task_ends_what_it_started,
    provider_commands_ask_the_registered_providers,
    terminals,
    accepted,
    classes,
    commands,
    prompts,
    what_an_extension_prints_does_not_break_the_protocol,
    the_editors_own_commands_are_asked_of_the_editor,
    declared_apis_exist
);
