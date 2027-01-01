//! Words and language configurations (`fixtures/words`), under both runtimes.

use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};
use std::time::Duration;

const LONG: Duration = Duration::from_secs(10);

fn start(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "words").unwrap();
    host.activate().unwrap();
    host
}

fn run(host: &mut TestHost, command: &str, arguments: Value) -> Value {
    let Value::Array(arguments) = arguments else {
        panic!("a list of arguments")
    };
    host.execute_command_returning(command, arguments)
        .unwrap()
        .unwrap_or_default()
}

fn a_word_is_found_where_vs_code_finds_it(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    let mut at = |arguments: Value| run(&mut host, "words.at", arguments);
    let text = "let foo-bar = -1.5e3; // été";
    for (character, expected) in [
        (0, json!([0, "let"])),
        (3, json!([0, "let"])), // at its end, too
        (5, json!([4, "foo"])),
        (8, json!([8, "bar"])),
        (12, json!("none")),
        (16, json!([14, "-1.5e3"])),
        (26, json!([25, "été"])),
        (99, json!([25, "été"])), // brought into the line
    ] {
        assert_eq!(
            at(json!(["plaintext", text, 0, character])),
            expected,
            "{character}"
        );
    }
    // The pattern of the extension's own declaration, flags included.
    assert_eq!(
        at(json!(["dashed", "a Foo-Bar b", 0, 4])),
        json!([2, "Foo-Bar"])
    );
    // One given, with or without `g`.
    for flags in ["", "g"] {
        assert_eq!(
            at(json!([
                "plaintext",
                "x\na $foo.bar b",
                1,
                4,
                "\\$\\w+(\\.\\w+)*",
                flags
            ])),
            json!([2, "$foo.bar"])
        );
    }
    assert_eq!(
        at(json!(["plaintext", "abc", 0, 1, "\\d+", ""])),
        json!("none")
    );
    assert_eq!(
        at(json!(["plaintext", "abc", 0, 1, "\\d*", ""])),
        json!("[getWordRangeAtPosition]: ignoring custom regexp '\\d*' because it matches the empty string.")
    );
    // Meant to match an empty line, and does not loop on another.
    assert_eq!(
        at(json!(["plaintext", "abc", 0, 1, "^", "g"])),
        json!("none")
    );
    // Far in a long line, and a word longer than one step back.
    let long = format!("{} {} end", "ab ".repeat(2000), "w".repeat(200));
    assert_eq!(
        at(json!(["plaintext", long, 0, 6100])),
        json!([6001, "w".repeat(200)])
    );
}

fn a_language_configuration_reaches_the_editor(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    assert_eq!(
        run(&mut host, "words.at", json!(["dollar", "a $b", 0, 3])),
        json!([3, "b"])
    );
    run(&mut host, "words.configure", json!([]));
    assert!(host.wait_until(LONG, |editor| editor.language_configurations().len() == 1));
    let (language, configuration) = host.editor().language_configurations().remove(0);
    assert_eq!(language, "dollar");
    assert_eq!(configuration.diagnostics, Vec::<String>::new());
    assert_eq!(
        configuration.to_value(),
        json!({
            "comments": { "lineComment": "#", "blockComment": ["<!--", "-->"] },
            "brackets": [["{", "}"]],
            "wordPattern": { "pattern": "\\$?\\w+", "flags": "i" },
            "autoClosingPairs": [
                { "open": "\"", "close": "\"", "notIn": ["string"] },
                { "open": "(", "close": ")" },
            ],
            "indentationRules": {
                "increaseIndentPattern": "\\{$",
                "decreaseIndentPattern": "^\\}",
            },
            "onEnterRules": [{
                "beforeText": "^\\/\\*\\*",
                "afterText": "\\*\\/$",
                "action": { "indent": "indentOutdent", "appendText": " * " },
            }],
        })
    );
    assert_eq!(
        run(&mut host, "words.at", json!(["dollar", "a $b", 0, 3])),
        json!([2, "$b"])
    );
    assert_eq!(
        run(&mut host, "words.endless", json!([])),
        json!("Invalid language configuration: wordPattern '/\\w*/' is not allowed to match the empty string.")
    );
    run(&mut host, "words.forget", json!([]));
    assert!(host.wait_until(LONG, |editor| editor.language_configurations().is_empty()));
}

macro_rules! both_runtimes {
    ($($name:ident),* $(,)?) => {
        mod node {
            use super::*;
            $(#[test] fn $name() { super::$name(&node_runtime()); })*
        }
        mod deno {
            use super::*;
            $(#[test] fn $name() { require!(Deno); super::$name(&deno_runtime()); })*
        }
    };
}

both_runtimes!(
    a_word_is_found_where_vs_code_finds_it,
    a_language_configuration_reaches_the_editor,
);
