//! Providers that misbehave, and several providers for one feature, against
//! real runtimes (fixtures/language-hostile). What an extension returns is
//! whatever its code builds: the host must still get a usable answer, never
//! a request that hangs until its timeout.

use native_osscode_api::workspace::language::ProviderKind;
use native_osscode_api::workspace::{Position, Range, Uri};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use std::time::Duration;

fn p(line: u32, character: u32) -> Position {
    Position::new(line, character)
}

fn doc() -> Uri {
    Uri::parse("file:///work/doc.txt").unwrap()
}

fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "language-hostile").expect("launch");
    // An answer the host cannot read would otherwise wait 30 s.
    host.set_request_timeout(Duration::from_secs(5));
    host.open_document(&doc(), "plaintext", "a\nb\nc\nd\n")
        .unwrap();
    assert!(host.wait_for_provider(Duration::from_secs(10), ProviderKind::TypeHierarchy, &doc()));
    host
}

fn invalid_numbers_are_made_valid(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    // -1 and NaN become 0, 2**32 saturates, the rest is kept.
    let folding = host
        .call(|h| Box::pin(h.provide_folding_ranges(&d)))
        .expect("answered");
    assert_eq!(
        folding
            .iter()
            .map(|f| (f.start_line, f.end_line))
            .collect::<Vec<_>>(),
        [(0, 2), (1, u32::MAX), (2, 5)]
    );

    let colors = host
        .call(|h| Box::pin(h.provide_document_colors(&d)))
        .expect("answered");
    assert_eq!(colors.len(), 3);
    assert_eq!(
        (
            colors[0].color.red,
            colors[0].color.green,
            colors[0].color.blue
        ),
        (0.0, 1.0, 0.0)
    );

    let tokens = host
        .call(|h| Box::pin(h.provide_semantic_tokens(&d)))
        .expect("answered")
        .expect("tokens");
    assert_eq!(tokens.data, [0, 0, 1, 0, u32::MAX]);

    // A symbol whose kind is undefined is still a symbol; a 101-level tree
    // is cut instead of making the whole answer unreadable.
    let symbols = host
        .call(|h| Box::pin(h.provide_document_symbols(&d)))
        .expect("answered");
    assert_eq!(symbols.len(), 2);
    assert_eq!(symbols[0].kind, 0);
    let mut depth = 0;
    let mut at = &symbols[1];
    while let Some(child) = at.children.first() {
        depth += 1;
        at = child;
    }
    assert!((30..=45).contains(&depth), "depth {depth}");
    host.shutdown().unwrap();
}

fn first_provider_with_something(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let help = host
        .call(|h| Box::pin(h.provide_signature_help(&d, p(0, 0), Some("("), false)))
        .unwrap()
        .expect("the second provider's help");
    assert_eq!(help.signatures[0].label, "second()");

    let edit = host
        .call(|h| Box::pin(h.provide_rename(&d, p(0, 0), "x")))
        .unwrap()
        .expect("an edit");
    assert_eq!(edit.get(&doc())[0].new_text, "second");

    let linked = host
        .call(|h| Box::pin(h.provide_linked_editing_ranges(&d, p(0, 0))))
        .unwrap();
    assert_eq!(linked.expect("ranges").ranges.len(), 1);

    // Per position: the first provider has no chain for line 1, the second does.
    let positions = [p(0, 0), p(1, 0)];
    let chains = host
        .call(|h| Box::pin(h.provide_selection_ranges(&d, &positions)))
        .unwrap();
    assert_eq!(chains.len(), 2);
    assert!(!chains[0].is_empty() && !chains[1].is_empty(), "{chains:?}");
    host.shutdown().unwrap();
}

fn legend_and_presentations_follow_their_provider(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let whole = host
        .call(|h| Box::pin(h.provide_semantic_tokens(&d)))
        .unwrap()
        .unwrap();
    assert_eq!(whole.legend.token_types, ["keyword"]);
    let ranged = host
        .call(|h| Box::pin(h.provide_semantic_tokens_range(&d, Range::new(p(0, 0), p(1, 0)))))
        .unwrap()
        .unwrap();
    assert_eq!(ranged.legend.token_types, ["comment", "string"]);

    // The blue color came from the second provider: its presentation is 'B'.
    let colors = host
        .call(|h| Box::pin(h.provide_document_colors(&d)))
        .unwrap();
    let blue = colors
        .iter()
        .find(|c| c.color.blue == 1.0)
        .expect("the blue color");
    let first = colors
        .iter()
        .find(|c| c.color.green == 1.0)
        .expect("the green color");
    let presentations = host
        .call(|h| Box::pin(h.provide_color_presentations(&d, blue)))
        .unwrap();
    assert_eq!(presentations[0].label, "B");
    let presentations = host
        .call(|h| Box::pin(h.provide_color_presentations(&d, first)))
        .unwrap();
    assert_eq!(presentations[0].label, "A");
    host.shutdown().unwrap();
}

fn lenses_and_values_survive_bad_input(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    // The resolve step throws and a BigInt cannot be sent: the lenses stay,
    // only what could not be built is missing.
    let lenses = host.call(|h| Box::pin(h.provide_code_lenses(&d))).unwrap();
    assert_eq!(lenses.len(), 3);
    assert!(lenses[0].command.is_none());
    assert!(lenses[1].command.is_none(), "arguments with a BigInt");
    assert_eq!(lenses[2].command.as_ref().unwrap().command, "ok");

    use native_osscode_api::workspace::features::{InlineValue, InlineValueContext};
    let context = InlineValueContext {
        frame_id: 1,
        stopped_location: Range::new(p(0, 0), p(0, 1)),
    };
    let values = host
        .call(|h| Box::pin(h.provide_inline_values(&d, Range::new(p(0, 0), p(3, 0)), context)))
        .unwrap();
    assert!(
        matches!(
            values[0],
            InlineValue::VariableLookup {
                variable_name: None,
                ..
            }
        ),
        "{values:?}"
    );
    assert!(matches!(
        values[1],
        InlineValue::EvaluatableExpression { .. }
    ));

    // `new InlineCompletionItem(undefined)` has no text to insert.
    let items = host
        .call(|h| Box::pin(h.provide_inline_completions(&d, p(0, 0), false)))
        .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| i.insert_text.as_str())
            .collect::<Vec<_>>(),
        ["fine"]
    );
    host.shutdown().unwrap();
}

fn hierarchy_items_keep_their_data(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    // 1500 items: an answer carries at most 500, and the first ones are not
    // forgotten before the host can use them.
    let items = host
        .call(|h| Box::pin(h.prepare_call_hierarchy(&d, p(0, 0))))
        .unwrap();
    assert_eq!(items.len(), 500);
    for index in [0, 250, 499] {
        let incoming = host
            .call(|h| Box::pin(h.incoming_calls(&items[index])))
            .unwrap();
        assert_eq!(incoming[0].from.name, format!("caller:secret{index}"));
    }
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
    invalid_numbers_are_made_valid,
    first_provider_with_something,
    legend_and_presentations_follow_their_provider,
    lenses_and_values_survive_bad_input,
    hierarchy_items_keep_their_data,
);
