//! The language features beyond completion, hover, definition and
//! formatting, end to end against real runtimes, using
//! fixtures/language-more: references, symbols, folding, selection ranges,
//! links, rename, signature help, on-type formatting, code lenses, inlay
//! hints, inline completions and values, linked editing, colors, semantic
//! tokens and the call and type hierarchies.

use native_osscode_api::workspace::features::{
    Color, FoldingRangeKind, HighlightKind, InlayHintKind, InlineValue, InlineValueContext,
    ParameterLabel,
};
use native_osscode_api::workspace::language::{FormattingOptions, ProviderKind};
use native_osscode_api::workspace::{Position, Range, TextEdit, Uri};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime, TestHost};
use std::time::Duration;

fn r(a: u32, b: u32, c: u32, d: u32) -> Range {
    Range::new(Position::new(a, b), Position::new(c, d))
}

fn p(line: u32, character: u32) -> Position {
    Position::new(line, character)
}

fn doc() -> Uri {
    Uri::parse("file:///work/doc.txt").unwrap()
}

/// Launches the fixture and waits for its last provider to register: the
/// ones before it were sent first.
fn launch(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "language-more").expect("launch");
    host.open_document(&doc(), "plaintext", "word one\n  12 two\nthree\n")
        .unwrap();
    assert!(host.wait_for_provider(Duration::from_secs(10), ProviderKind::TypeHierarchy, &doc()));
    host
}

fn locations(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let found = host
        .call(|h| Box::pin(h.provide_declaration(&d, p(2, 3))))
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].uri.to_string(), found[0].range),
        ("file:///work/doc.txt".to_string(), r(2, 0, 2, 0))
    );

    let found = host
        .call(|h| Box::pin(h.provide_implementation(&d, p(0, 0))))
        .unwrap();
    assert_eq!(
        (found[0].uri.to_string(), found[0].range),
        ("file:///work/other.txt".to_string(), r(1, 0, 1, 2))
    );

    // A LocationLink names its target by selection range.
    let found = host
        .call(|h| Box::pin(h.provide_type_definition(&d, p(0, 0))))
        .unwrap();
    assert_eq!(found[0].range, r(2, 1, 2, 3));

    let found = host
        .call(|h| Box::pin(h.provide_references(&d, p(0, 0), false)))
        .unwrap();
    assert_eq!(found.len(), 1);
    let found = host
        .call(|h| Box::pin(h.provide_references(&d, p(0, 0), true)))
        .unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[1].range, r(9, 0, 9, 1));

    let found = host
        .call(|h| Box::pin(h.provide_document_highlights(&d, p(0, 0))))
        .unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        (found[0].kind, found[1].kind),
        (HighlightKind::Text, HighlightKind::Write)
    );
    host.shutdown().unwrap();
}

fn symbols_folding_links(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let symbols = host
        .call(|h| Box::pin(h.provide_document_symbols(&d)))
        .unwrap();
    assert_eq!(symbols.len(), 2);
    assert_eq!(symbols[0].name, "Outer");
    assert_eq!(symbols[0].kind, 4);
    assert_eq!(symbols[0].detail.as_deref(), Some("the outer"));
    assert_eq!(symbols[0].selection_range, r(0, 6, 0, 11));
    assert_eq!(symbols[0].children.len(), 1);
    assert_eq!(symbols[0].children[0].name, "inner");
    // The flat form arrives as a childless symbol, its container as detail.
    assert_eq!(
        (
            symbols[1].name.as_str(),
            symbols[1].kind,
            symbols[1].detail.as_deref()
        ),
        ("flat", 12, Some("container"))
    );
    assert!(symbols[1].children.is_empty());
    assert_eq!(symbols[1].range, r(7, 0, 7, 4));

    let found = host
        .call(|h| Box::pin(h.provide_workspace_symbols("abc")))
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].name.as_str(), found[0].kind), ("match:abc", 11));
    assert_eq!(found[0].location.uri.to_string(), "file:///work/other.txt");

    let ranges = host
        .call(|h| Box::pin(h.provide_folding_ranges(&d)))
        .unwrap();
    assert_eq!(ranges.len(), 2, "the inverted range is dropped: {ranges:?}");
    assert_eq!(
        (ranges[0].start_line, ranges[0].end_line, ranges[0].kind),
        (0, 4, Some(FoldingRangeKind::Region))
    );
    assert_eq!(ranges[1].kind, None);

    let positions = [p(1, 2), p(2, 0)];
    let chains = host
        .call(|h| Box::pin(h.provide_selection_ranges(&d, &positions)))
        .unwrap();
    assert_eq!(
        chains,
        vec![
            vec![r(1, 2, 1, 3), r(1, 0, 1, 80)],
            vec![r(2, 0, 2, 1), r(2, 0, 2, 80)]
        ]
    );

    let links = host
        .call(|h| Box::pin(h.provide_document_links(&d)))
        .unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(
        links[0].target.as_ref().unwrap().to_string(),
        "https://example.com/a"
    );
    // The provider resolves the second one's target before the host sees it.
    assert_eq!(
        links[1].target.as_ref().unwrap().to_string(),
        "https://example.com/resolved"
    );
    host.shutdown().unwrap();
}

fn rename_signature_formatting(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    assert!(host.call(|h| Box::pin(async move { h.supports_prepare_rename(&d) })));
    let d = host.document_snapshot(&doc()).unwrap();
    let found = host
        .call(|h| Box::pin(h.prepare_rename(&d, p(0, 1))))
        .unwrap()
        .expect("renamable");
    assert_eq!(
        (found.range, found.placeholder.as_deref()),
        (r(0, 0, 0, 3), Some("word"))
    );
    assert_eq!(
        host.call(|h| Box::pin(h.prepare_rename(&d, p(1, 0))))
            .unwrap(),
        None
    );

    let edit = host
        .call(|h| Box::pin(h.provide_rename(&d, p(0, 1), "term")))
        .unwrap()
        .expect("an edit");
    assert_eq!(edit.get(&doc()), [TextEdit::replace(r(0, 0, 0, 3), "term")]);

    let (trigger, retrigger) =
        host.call(|h| Box::pin(async move { h.signature_help_triggers(&d) }));
    assert_eq!(
        (trigger, retrigger),
        (vec!["(".to_string()], vec![",".to_string()])
    );
    let d = host.document_snapshot(&doc()).unwrap();
    let help = host
        .call(|h| Box::pin(h.provide_signature_help(&d, p(0, 2), Some(","), true)))
        .unwrap()
        .expect("help");
    assert_eq!(
        (
            help.signatures.len(),
            help.active_signature,
            help.active_parameter
        ),
        (1, 0, 1)
    );
    assert_eq!(help.signatures[0].label, "f(a, b)");
    assert_eq!(
        help.signatures[0].documentation.as_ref().unwrap().value,
        "**f** does things"
    );
    assert_eq!(
        help.signatures[0].parameters[0].label,
        ParameterLabel::Text("a".into())
    );
    assert_eq!(
        help.signatures[0].parameters[1].label,
        ParameterLabel::Offsets(5, 6)
    );

    let triggers = host.call(|h| Box::pin(async move { h.on_type_formatting_triggers(&d) }));
    assert_eq!(triggers, vec![";".to_string(), "}".to_string()]);
    let d = host.document_snapshot(&doc()).unwrap();
    let edits = host
        .call(|h| {
            Box::pin(h.provide_on_type_formatting(&d, p(1, 4), ";", FormattingOptions::default()))
        })
        .unwrap()
        .expect("edits");
    assert_eq!(edits, [TextEdit::insert(p(1, 4), "<;>")]);
    host.shutdown().unwrap();
}

fn lenses_hints_values(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let lenses = host.call(|h| Box::pin(h.provide_code_lenses(&d))).unwrap();
    assert_eq!(lenses.len(), 2);
    let run = lenses[0].command.as_ref().unwrap();
    assert_eq!(
        (run.command.as_str(), run.title.as_str()),
        ("lens.run", "Run")
    );
    assert_eq!(
        run.arguments,
        [serde_json::json!(1), serde_json::json!("a")]
    );
    // The second lens had no command: the provider resolved it.
    assert_eq!(lenses[1].command.as_ref().unwrap().command, "lens.resolved");

    let hints = host
        .call(|h| Box::pin(h.provide_inlay_hints(&d, r(1, 0, 2, 0))))
        .unwrap();
    assert_eq!(hints.len(), 1);
    assert_eq!(
        (hints[0].position, hints[0].label.as_str(), hints[0].kind),
        (p(1, 4), ": number", Some(InlayHintKind::Type))
    );
    assert!(hints[0].padding_left && !hints[0].padding_right);
    assert_eq!(hints[0].tooltip.as_ref().unwrap().value, "a number");
    assert_eq!(hints[0].text_edits, [TextEdit::insert(p(1, 4), ": number")]);

    let items = host
        .call(|h| Box::pin(h.provide_inline_completions(&d, p(0, 4), true)))
        .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        (items[0].insert_text.as_str(), items[0].range),
        ("suggested1", Some(r(0, 0, 0, 4)))
    );
    assert_eq!(items[1].insert_text, "snip$1");

    let context = InlineValueContext {
        frame_id: 7,
        stopped_location: r(1, 0, 1, 1),
    };
    let values = host
        .call(|h| Box::pin(h.provide_inline_values(&d, r(0, 0, 3, 0), context)))
        .unwrap();
    assert_eq!(
        values,
        [
            InlineValue::Text {
                range: r(0, 0, 0, 1),
                text: "frame 7".into()
            },
            InlineValue::VariableLookup {
                range: r(1, 0, 1, 1),
                variable_name: Some("x".into()),
                case_sensitive: false
            },
            InlineValue::EvaluatableExpression {
                range: r(2, 0, 2, 1),
                expression: Some("a + b".into())
            },
        ]
    );

    let linked = host
        .call(|h| Box::pin(h.provide_linked_editing_ranges(&d, p(0, 0))))
        .unwrap()
        .expect("ranges");
    assert_eq!(linked.ranges, [r(0, 1, 0, 4), r(0, 8, 0, 11)]);
    assert_eq!(linked.word_pattern.as_deref(), Some("[a-z]+"));
    host.shutdown().unwrap();
}

fn colors_and_tokens(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let colors = host
        .call(|h| Box::pin(h.provide_document_colors(&d)))
        .unwrap();
    assert_eq!(colors.len(), 1);
    assert_eq!(
        colors[0].color,
        Color {
            red: 1.0,
            green: 0.0,
            blue: 0.5,
            alpha: 1.0
        }
    );
    let presentations = host
        .call(|h| Box::pin(h.provide_color_presentations(&d, &colors[0])))
        .unwrap();
    assert_eq!(presentations[0].label, "rgb(255, 0, 128)");
    assert_eq!(
        presentations[0].text_edit,
        Some(TextEdit::replace(r(0, 0, 0, 7), "rgb(255, 0, 128)"))
    );

    // Pushed out of order: the builder sorted and delta-encoded them.
    let tokens = host
        .call(|h| Box::pin(h.provide_semantic_tokens(&d)))
        .unwrap()
        .expect("tokens");
    assert_eq!(tokens.result_id.as_deref(), Some("r1"));
    assert_eq!(tokens.data, [0, 0, 3, 0, 0, 1, 2, 3, 1, 1]);
    // The legend is the answering provider's own.
    assert_eq!(tokens.legend.token_types, ["word", "number"]);
    assert_eq!(tokens.legend.token_modifiers, ["bold"]);
    let decoded = tokens.decode();
    assert_eq!(
        (
            decoded[1].line,
            decoded[1].start,
            decoded[1].length,
            decoded[1].token_type,
            decoded[1].modifiers
        ),
        (1, 2, 3, 1, 1)
    );
    let ranged = host
        .call(|h| Box::pin(h.provide_semantic_tokens_range(&d, r(3, 0, 4, 0))))
        .unwrap()
        .expect("tokens");
    assert_eq!(ranged.data, [3, 1, 2, 1, 0]);
    host.shutdown().unwrap();
}

fn hierarchies(runtime: &dyn ExtensionRuntime) {
    let mut host = launch(runtime);
    let d = host.document_snapshot(&doc()).unwrap();

    let items = host
        .call(|h| Box::pin(h.prepare_call_hierarchy(&d, p(0, 1))))
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        (
            items[0].name.as_str(),
            items[0].kind,
            items[0].detail.as_deref()
        ),
        ("main", 11, Some("file"))
    );
    let incoming = host
        .call(|h| Box::pin(h.incoming_calls(&items[0])))
        .unwrap();
    assert_eq!(incoming[0].from.name, "caller of main");
    assert_eq!(incoming[0].from_ranges, [r(0, 1, 0, 2)]);
    // The follow-up goes to the provider that made the item, with its own object.
    let outgoing = host
        .call(|h| Box::pin(h.outgoing_calls(&incoming[0].from)))
        .unwrap();
    assert_eq!(outgoing[0].to.name, "callee of caller of main");

    let types = host
        .call(|h| Box::pin(h.prepare_type_hierarchy(&d, p(0, 7))))
        .unwrap();
    assert_eq!(types[0].name, "Dog");
    let supers = host.call(|h| Box::pin(h.supertypes(&types[0]))).unwrap();
    assert_eq!(supers[0].name, "Animal (super of Dog)");
    let subs = host.call(|h| Box::pin(h.subtypes(&types[0]))).unwrap();
    assert_eq!(subs[0].name, "Puppy (sub of Dog)");

    // An item whose provider is gone cannot be followed up.
    let mut stale = types[0].clone();
    stale.provider_id += 1000;
    assert!(host.call(|h| Box::pin(h.supertypes(&stale))).is_err());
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
    locations,
    symbols_folding_links,
    rename_signature_formatting,
    lenses_hints_values,
    colors_and_tokens,
    hierarchies,
);
