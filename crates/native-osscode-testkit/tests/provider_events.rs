//! Providers that say their answers changed, `onDidChangeDiagnostics` and
//! `TextDocumentContentProvider`, against real runtimes
//! (fixtures/provider-events).

use native_osscode_api::workspace::language::ProviderKind;
use native_osscode_api::workspace::Uri;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use serde_json::{json, Value};
use std::time::Duration;

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "provider-events").expect("launch");
    let doc = Uri::parse("file:///work/doc.txt").unwrap();
    host.open_document(&doc, "plaintext", "x").unwrap();
    assert!(host.wait_for_provider(Duration::from_secs(10), ProviderKind::FoldingRange, &doc));
    host
}

fn reports(host: &TestHost) -> Vec<Value> {
    host.editor()
        .messages()
        .into_iter()
        .map(|(_, text)| serde_json::from_str(&text).unwrap())
        .collect()
}

fn provider_changes(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    host.execute_command("events.fire").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| e.provider_changes().len() >= 4));
    // Let any duplicate arrive before counting.
    std::thread::sleep(Duration::from_millis(100));
    host.dispatch_ready();
    let mut kinds: Vec<_> = host
        .editor()
        .provider_changes()
        .into_iter()
        .map(|(kind, uri)| (format!("{kind:?}"), uri.map(|u| u.to_string())))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            ("CodeLens".to_string(), None),
            ("FoldingRange".to_string(), None),
            ("InlayHints".to_string(), None),
            ("SemanticTokens".to_string(), None),
        ],
        "two changes of the code lenses in one turn are one message"
    );

    // A disposed provider no longer says anything.
    host.execute_command("events.dispose").unwrap();
    host.execute_command("events.fire").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    host.dispatch_ready();
    let lenses = host
        .editor()
        .provider_changes()
        .iter()
        .filter(|(kind, _)| *kind == ProviderKind::CodeLens)
        .count();
    assert_eq!(lenses, 1);
    host.shutdown().unwrap();
}

fn diagnostics_events(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    host.execute_command("events.diagnostics").unwrap();
    let all = reports(&host);
    let diagnostics: Vec<_> = all.iter().filter(|r| r["kind"] == "diagnostics").collect();
    assert_eq!(diagnostics.len(), 4, "{all:?}");
    assert_eq!(diagnostics[0]["uris"], json!(["file:///work/a.txt"])); // set(a)
    assert_eq!(
        diagnostics[1]["uris"],
        json!(["file:///work/a.txt", "file:///work/b.txt"])
    ); // one batch
    assert_eq!(diagnostics[2]["uris"], json!(["file:///work/b.txt"])); // delete(b)
    assert_eq!(diagnostics[3]["uris"], json!(["file:///work/a.txt"])); // clear()
    host.shutdown().unwrap();
}

fn content_provider(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let virt = Uri::parse("virt:/doc").unwrap();

    // The editor asks for the text of a virtual document.
    let text = host
        .call(|h| Box::pin(h.provide_text_content(&virt)))
        .unwrap();
    assert_eq!(text.as_deref(), Some("content of /doc #1"));
    // No provider for the scheme.
    let other = Uri::parse("other:/x").unwrap();
    let none = host
        .call(|h| Box::pin(h.provide_text_content(&other)))
        .unwrap();
    assert_eq!(none, None);

    // The extension opens it: it becomes a text document.
    host.execute_command("events.openVirtual").unwrap();
    let all = reports(&host);
    assert_eq!(
        all[0],
        json!({"kind": "opened", "uri": "virt:/doc", "text": "content of /doc #1", "languageId": "plaintext"})
    );
    assert_eq!(
        all[1],
        json!({"kind": "read", "text": "content of /doc #1", "open": true})
    );

    // The provider says it changed: the editor is told, the document updates.
    host.execute_command("events.changeVirtual").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| {
        e.provider_changes()
            .iter()
            .any(|(kind, uri)| *kind == ProviderKind::TextContent && uri.as_ref() == Some(&virt))
    }));
    assert!(host.wait_until(Duration::from_secs(10), |e| e.messages().len() >= 3));
    let all = reports(&host);
    assert_eq!(
        all[2],
        json!({"kind": "changed", "uri": "virt:/doc", "text": "content of /doc #2", "version": 2})
    );
    host.shutdown().unwrap();
}

fn last_report(host: &mut TestHost, command: &str, arguments: Vec<Value>) -> Value {
    let before = host.editor().messages().len();
    host.execute_command_with(command, arguments)
        .expect(command);
    reports(host)[before..]
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("{command} reported nothing"))
}

/// A provider that fails when its document changes, or an event fired with
/// no document, does not take the runtime down.
fn failing_provider_does_not_kill_the_runtime(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    assert_eq!(
        last_report(&mut host, "events.failing", vec![])["kind"],
        "survived"
    );
    // Still answering requests.
    let again = last_report(&mut host, "events.twice", vec![]);
    assert_eq!(again, json!({"kind": "twice", "text": "twice"}));
    host.shutdown().unwrap();
}

fn broken_event_means_not_registered(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let before = host.editor().provider_changes().len();
    let report = last_report(&mut host, "events.registerBroken", vec![]);
    assert_eq!(
        report,
        json!({"kind": "registerBroken", "threw": true, "message": "cannot subscribe"})
    );
    // The provider was never announced: one code lens provider only (the fixture's).
    let doc = Uri::parse("file:///work/doc.txt").unwrap();
    let document = host.document_snapshot(&doc).unwrap();
    let lenses = host
        .call(|h| Box::pin(h.provide_code_lenses(&document)))
        .unwrap();
    assert!(lenses.is_empty());
    let _ = before;
    host.shutdown().unwrap();
}

/// A document the editor opens under the uri of a virtual one is the
/// editor's: the provider's changes do not touch it.
fn editors_document_wins(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let virt = Uri::parse("virt:/doc").unwrap();
    host.execute_command("events.openVirtual").unwrap();
    host.open_document(&virt, "foo", "editor text").unwrap();
    host.execute_command("events.changeVirtual").unwrap();
    assert!(host.wait_until(Duration::from_secs(10), |e| {
        e.provider_changes()
            .iter()
            .any(|(kind, _)| *kind == ProviderKind::TextContent)
    }));
    std::thread::sleep(Duration::from_millis(100));
    let report = last_report(&mut host, "events.textOf", vec![json!("virt:/doc")]);
    assert_eq!(
        report,
        json!({"kind": "textOf", "text": "editor text", "version": 1})
    );
    host.shutdown().unwrap();
}

macro_rules! both_runtimes {
    ($($name:ident),* $(,)?) => {$(
        mod $name {
            use super::*;
            #[test]
            fn node() { super::$name(&node_runtime()) }
            #[test]
            fn deno() {
                native_osscode_testkit::require!(Deno);
                super::$name(&deno_runtime())
            }
        }
    )*};
}

both_runtimes!(
    provider_changes,
    diagnostics_events,
    content_provider,
    failing_provider_does_not_kill_the_runtime,
    broken_event_means_not_registered,
    editors_document_wins,
);
