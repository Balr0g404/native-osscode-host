//! M11 (docs/PLAN.md §29): `vscode.languages` end to end against real runtimes,
//! using fixtures/language-features: diagnostics pushed to the editor, and
//! completion, hover, definition and formatting providers the editor asks.

use native_osscode_api::workspace::language::{
    DiagnosticSeverity, DiagnosticTag, FormattingOptions,
};
use native_osscode_api::workspace::{apply_edits, Position, Range, TextDocument, Uri};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "language-features").expect("launch");
    host.activate().expect("activate");
    host
}

fn diagnostics(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let a = Uri::file("/w/a.txt", false);
    let b = Uri::file("/w/b.txt", false);
    host.open_document(&a, "plaintext", "fine\nTODO: fix 😀 TODO\n")
        .unwrap();
    host.open_document(&b, "plaintext", "nothing here").unwrap();

    host.execute_command("languageFeatures.lint").unwrap();
    let reported = host.editor().diagnostics();
    // b.txt has none: an empty set is not listed.
    assert_eq!(reported.len(), 1);
    let (collection, uri, found) = &reported[0];
    assert_eq!((collection.as_str(), uri), ("todo", &a));
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].message, "TODO left in the text");
    assert_eq!(found[0].severity, DiagnosticSeverity::Warning);
    assert_eq!(found[0].source.as_deref(), Some("todo-lint"));
    assert_eq!(found[0].code.as_deref(), Some("42"));
    assert_eq!(found[0].tags, [DiagnosticTag::Unnecessary]);
    assert_eq!(
        found[0].range,
        Range::new(Position::new(1, 0), Position::new(1, 4))
    );
    // Columns are UTF-16: the second TODO is after the emoji (two units) and the space.
    assert_eq!(found[1].range.start, Position::new(1, 13));

    // `delete(uri)` removes one document; `clear()` removes all.
    host.execute_command("languageFeatures.deleteFirst")
        .unwrap();
    assert!(host.editor().diagnostics().is_empty());
    host.execute_command("languageFeatures.lint").unwrap();
    assert_eq!(host.editor().diagnostics().len(), 1);
    host.execute_command("languageFeatures.clear").unwrap();
    assert!(host.editor().diagnostics().is_empty());

    host.shutdown().expect("shutdown");
}

fn completion(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let uri = Uri::file("/w/a.txt", false);
    host.open_document(&uri, "plaintext", "x.").unwrap();

    let list = host
        .provide_completion(&uri, Position::new(0, 2), Some("."))
        .expect("completion");
    // Both working providers answer, the throwing one is skipped.
    let labels: Vec<_> = list.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["alpha", "beta", "gamma"]);
    assert!(list.is_incomplete, "one provider said so");

    let alpha = &list.items[0];
    assert_eq!(alpha.kind, Some(13)); // CompletionItemKind.Keyword
    assert_eq!(alpha.detail.as_deref(), Some("kind 1:."));
    assert_eq!(alpha.insert_text.as_deref(), Some("alpha($1)"));
    let documentation = alpha.documentation.as_ref().unwrap();
    assert_eq!(
        (documentation.value.as_str(), documentation.markdown),
        ("*first*", true)
    );
    let edit = alpha.text_edit.as_ref().unwrap();
    assert_eq!(edit.new_text, "alpha($1)");
    assert_eq!(edit.range.start, Position::new(0, 1));
    let resolved = host.resolve_completion(alpha).expect("resolve");
    assert_eq!(resolved.documentation.as_ref().unwrap().value, "*resolved*");
    assert_eq!(resolved.additional_text_edits.len(), 1);
    assert_eq!(resolved.additional_text_edits[0].new_text, "import alpha\n");
    assert_eq!(
        resolved.text_edit, alpha.text_edit,
        "the first answer's edit is kept"
    );
    assert!(resolved.insert_text_is_snippet);
    assert!(alpha.resolve.is_some() && list.items[2].resolve.is_none());
    let beta = &list.items[1];
    let gamma = &list.items[2];
    assert_eq!(
        &host.resolve_completion(gamma).unwrap(),
        gamma,
        "nothing to resolve"
    );
    let beta_resolved = host.resolve_completion(beta).unwrap();
    assert_eq!(
        beta_resolved.label, beta.label,
        "a provider that adds nothing"
    );
    assert!(beta_resolved.additional_text_edits.is_empty());
    assert_eq!(beta.detail.as_deref(), Some(" (label detail)"));
    assert_eq!(beta.sort_text.as_deref(), Some("b"));

    let invoked = host
        .provide_completion(&uri, Position::new(0, 2), None)
        .unwrap();
    assert_eq!(invoked.items[0].detail.as_deref(), Some("kind 0:"));

    assert_eq!(
        host.host()
            .completion_trigger_characters(&host_document(&host, &uri)),
        [".", ":"]
    );

    // A document no provider selects gets nothing, without asking anyone
    // but the `*` provider.
    let other = Uri::file("/w/a.rs", false);
    host.open_document(&other, "rust", "fn").unwrap();
    let list = host
        .provide_completion(&other, Position::new(0, 2), None)
        .unwrap();
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].label, "gamma");

    host.shutdown().expect("shutdown");
}

fn command_results(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let answer = host
        .execute_command_returning("languageFeatures.answer", vec![serde_json::json!("x")])
        .unwrap();
    assert_eq!(
        answer,
        Some(serde_json::json!({ "answer": 42, "list": [1, 2], "extra": "x" })),
        "functions are dropped, data is kept"
    );
    let nothing = host
        .execute_command_returning("languageFeatures.nothing", vec![])
        .unwrap();
    assert_eq!(nothing, None);
}

#[test]
fn node_command_results() {
    command_results(&node_runtime());
}

#[test]
fn deno_command_results() {
    native_osscode_testkit::require!(Deno);
    command_results(&deno_runtime());
}

fn host_document(host: &TestHost, uri: &Uri) -> TextDocument {
    host.editor().document(uri).expect("open")
}

fn hover_and_definition(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let uri = Uri::file("/w/notes.txt", false);
    host.open_document(&uri, "plaintext", "one\ntwo\nthree\nfour")
        .unwrap();

    let hovers = host.provide_hover(&uri, Position::new(1, 1)).unwrap();
    assert_eq!(hovers.len(), 1);
    let hover = &hovers[0];
    assert_eq!(hover.contents.len(), 2);
    assert_eq!(hover.contents[0].value, "\n```text\nword\n```\n");
    assert!(hover.contents.iter().all(|c| c.markdown));
    assert_eq!(hover.contents[1].value, "plain **markdown**");
    assert_eq!(
        hover.range,
        Some(Range::new(Position::new(1, 1), Position::new(1, 2)))
    );

    let locations = host.provide_definition(&uri, Position::new(0, 0)).unwrap();
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0].uri, uri);
    assert_eq!(locations[1].uri, Uri::file("/elsewhere/other.txt", false));
    assert_eq!(locations[1].range.start, Position::new(2, 1)); // the selection range

    // A non-.txt document gets no hover; disposing the provider stops it
    // for .txt documents too.
    let rust = Uri::file("/w/a.rs", false);
    host.open_document(&rust, "rust", "fn").unwrap();
    assert!(host
        .provide_hover(&rust, Position::new(0, 0))
        .unwrap()
        .is_empty());
    host.execute_command("languageFeatures.disposeHover")
        .unwrap();
    assert!(host
        .provide_hover(&uri, Position::new(1, 1))
        .unwrap()
        .is_empty());

    host.shutdown().expect("shutdown");
}

fn formatting(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let uri = Uri::file("/w/a.txt", false);
    host.open_document(&uri, "plaintext", "hello\nworld")
        .unwrap();

    let edits = host
        .provide_formatting(
            &uri,
            FormattingOptions {
                tab_size: 2,
                insert_spaces: true,
            },
        )
        .unwrap()
        .expect("a formatter is registered");
    let document = host_document(&host, &uri);
    assert_eq!(apply_edits(&document, &edits).unwrap(), "  HELLO\nWORLD");
    let edits = host
        .provide_formatting(
            &uri,
            FormattingOptions {
                tab_size: 8,
                insert_spaces: false,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(apply_edits(&document, &edits).unwrap(), "\tHELLO\nWORLD");

    // No formatter for this language.
    let rust = Uri::file("/w/a.rs", false);
    host.open_document(&rust, "rust", "fn").unwrap();
    assert_eq!(
        host.provide_formatting(&rust, FormattingOptions::default())
            .unwrap(),
        None
    );

    host.shutdown().expect("shutdown");
}

#[test]
fn node_diagnostics() {
    diagnostics(&node_runtime());
}

#[test]
fn deno_diagnostics() {
    native_osscode_testkit::require!(Deno);
    diagnostics(&deno_runtime());
}

#[test]
fn node_completion() {
    completion(&node_runtime());
}

#[test]
fn deno_completion() {
    native_osscode_testkit::require!(Deno);
    completion(&deno_runtime());
}

#[test]
fn node_hover_and_definition() {
    hover_and_definition(&node_runtime());
}

#[test]
fn deno_hover_and_definition() {
    native_osscode_testkit::require!(Deno);
    hover_and_definition(&deno_runtime());
}

#[test]
fn node_formatting() {
    formatting(&node_runtime());
}

#[test]
fn deno_formatting() {
    native_osscode_testkit::require!(Deno);
    formatting(&deno_runtime());
}
