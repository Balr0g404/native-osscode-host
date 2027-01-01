//! Text editor decorations end to end on Node and Deno, with
//! fixtures/decorations: the types an extension creates, and the ranges it
//! gives them in a document.

use native_osscode_api::decoration::{
    Decoration, DecorationColor, DecorationRangeBehavior, DecorationStyle, OverviewRulerLane,
};
use native_osscode_api::theme::color::Color;
use native_osscode_api::workspace::{Position, Range, Uri};
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::json;
use std::time::Duration;

const TEXT: &str = "one TODO\ntwo\nTODO three";

fn range(line: u32, start: u32, end: u32) -> Range {
    Range::new(Position::new(line, start), Position::new(line, end))
}

/// The fixture, with a document in its active editor.
fn start(runtime: &dyn ExtensionRuntime) -> (TestHost, Uri) {
    let mut host = launch_fixture_with_runtime(runtime, "decorations").expect("launch");
    host.activate().expect("activate");
    let uri = Uri::file("/w/a.txt", false);
    host.open_document(&uri, "plaintext", TEXT).unwrap();
    host.set_active_document(Some(&uri)).unwrap();
    (host, uri)
}

fn run(host: &mut TestHost, command: &str) {
    host.execute_command(&format!("decorations.{command}"))
        .expect(command);
}

/// The decorated ranges, those of the TODOs and those of the lines.
fn decorated(host: &TestHost, uri: &Uri) -> [Vec<(DecorationStyle, Decoration)>; 2] {
    let (lines, todos) = host
        .editor()
        .decorations(uri)
        .into_iter()
        .partition(|(style, _)| style.whole_line);
    [todos, lines]
}

fn check_decorating(runtime: &dyn ExtensionRuntime) {
    let (mut host, uri) = start(runtime);
    // By the change of active editor alone.
    assert!(host.wait_until(Duration::from_secs(10), |editor| {
        editor.decorations(&uri).len() == 4
    }));
    let [todos, lines] = decorated(&host, &uri);

    let ranges: Vec<Range> = todos.iter().map(|(_, each)| each.range).collect();
    assert_eq!(ranges, [range(0, 4, 8), range(2, 0, 4)]);
    let style = &todos[0].0;
    assert_eq!(style.range_behavior, DecorationRangeBehavior::ClosedClosed);
    assert_eq!(style.overview_ruler_lane, OverviewRulerLane::Right);
    let look = &style.appearance;
    let value = |color| Some(DecorationColor::Value(color));
    assert_eq!(look.background_color, value(Color::rgba(0xff, 0, 0, 0x80)));
    assert_eq!(
        look.color,
        Some(DecorationColor::Theme("editorWarning.foreground".into()))
    );
    assert_eq!(look.font_weight.as_deref(), Some("700"));
    assert_eq!(look.text_decoration.as_deref(), Some("underline"));
    let icon = look.gutter_icon.as_ref().unwrap();
    assert!(
        icon.scheme() == "file" && icon.path().ends_with("/decorations/todo.svg"),
        "{icon}"
    );
    let light = style.light.as_ref().unwrap();
    assert_eq!(
        light.background_color,
        value(Color::rgba(0xff, 0xee, 0xee, 0xff))
    );
    let before = style.dark.as_ref().unwrap().before.as_ref().unwrap();
    assert_eq!(before.content_text.as_deref(), Some(">"));
    assert_eq!(before.margin.as_deref(), Some("0 1ch 0 0"));

    // "To the end of the line" stops there.
    assert_eq!(lines[1].1.range, range(2, 0, 10));
    let line = &lines[0].1;
    assert_eq!(line.range, range(0, 0, 8));
    let hover: Vec<&str> = line.hover.iter().map(|each| each.value.as_str()).collect();
    assert_eq!(hover, ["**to do**", "by hand"]);
    let after = line.attachments.after.as_ref().unwrap();
    assert_eq!(after.content_text.as_deref(), Some("first"));
    assert_eq!(after.color, value(Color::rgba(0x80, 0x80, 0x80, 0xff)));
    let dark = line.dark.as_ref().unwrap().after.as_ref().unwrap();
    assert_eq!(dark.color, value(Color::rgba(0xee, 0xee, 0xee, 0xff)));

    run(&mut host, "clear");
    assert_eq!(host.editor().decorations(&uri), []);
    run(&mut host, "decorate");
    assert_eq!(host.editor().decorations(&uri).len(), 4);
    run(&mut host, "dispose");
    assert_eq!(host.editor().decoration_types(), []);
    assert_eq!(host.editor().decorations(&uri), []);
    assert_eq!(host.editor().messages(), []);
}

fn check_limits(runtime: &dyn ExtensionRuntime) {
    let (mut host, uri) = start(runtime);
    // Two megabytes: what a message holds gets through, and nothing breaks.
    run(&mut host, "flood");
    let [todos, _] = decorated(&host, &uri);
    assert!((100..1000).contains(&todos.len()), "{}", todos.len());

    host.close_document(&uri).unwrap();
    run(&mut host, "stale");
    assert_eq!(host.editor().decorations(&uri), []);
    assert_eq!(host.editor().messages(), []);
}

fn check_editor(runtime: &dyn ExtensionRuntime) {
    let (mut host, _) = start(runtime);
    host.set_configuration(json!({ "editor.tabSize": 2 }))
        .unwrap();
    let said = host
        .execute_command_returning("decorations.editor", Vec::new())
        .unwrap()
        .unwrap();
    assert_eq!(
        said,
        json!({
            "tabSize": [2, 8],
            "insertSpaces": true,
            "visible": [0, 2, 10],
            "shown": ["/w/a.txt"],
        })
    );
}

#[test]
fn an_extension_decorates_the_active_editor_on_node() {
    check_decorating(&node_runtime());
}

#[test]
fn an_extension_decorates_the_active_editor_on_deno() {
    require!(Deno);
    check_decorating(&deno_runtime());
}

#[test]
fn too_many_decorations_are_cut_and_a_closed_editor_has_none_on_node() {
    check_limits(&node_runtime());
}

#[test]
fn too_many_decorations_are_cut_and_a_closed_editor_has_none_on_deno() {
    require!(Deno);
    check_limits(&deno_runtime());
}

#[test]
fn an_editor_says_its_options_and_visible_ranges_on_node() {
    check_editor(&node_runtime());
}

#[test]
fn an_editor_says_its_options_and_visible_ranges_on_deno() {
    require!(Deno);
    check_editor(&deno_runtime());
}
