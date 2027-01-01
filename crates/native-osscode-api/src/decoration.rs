//! Text editor decorations (`window.createTextEditorDecorationType`,
//! `TextEditor.setDecorations`): what extensions draw over the text.
//!
//! VS Code turns a decoration's options into a style sheet, so most are CSS
//! values. Colors are read here; the other values are handed over as the
//! extension wrote them (`"1px solid red"`, `"0 0 0 3em"`), for the editor to
//! make what it can of. Extensions also write CSS past a `;` to style VS
//! Code's own elements: that part is left out.

use native_osscode_theme::color::Color;
use native_osscode_workspace::language::MarkupContent;
use native_osscode_workspace::{Range, Uri};

/// A color: its value, or the id of one of the theme's
/// (`editorError.foreground`), for the editor to look up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecorationColor {
    Value(Color),
    Theme(String),
}

/// What is drawn before or after a decorated range, in the line but not in
/// the document: a text, or an icon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecorationAttachment {
    /// One line of text, to show as it is.
    pub content_text: Option<String>,
    pub content_icon: Option<Uri>,
    pub color: Option<DecorationColor>,
    pub background_color: Option<DecorationColor>,
    pub border_color: Option<DecorationColor>,
    pub border: Option<String>,
    pub font_style: Option<String>,
    pub font_weight: Option<String>,
    pub text_decoration: Option<String>,
    pub margin: Option<String>,
    pub width: Option<String>,
    pub height: Option<String>,
}

/// How decorated text looks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecorationAppearance {
    pub color: Option<DecorationColor>,
    pub background_color: Option<DecorationColor>,
    pub border_color: Option<DecorationColor>,
    pub outline_color: Option<DecorationColor>,
    pub overview_ruler_color: Option<DecorationColor>,
    pub opacity: Option<String>,
    pub border: Option<String>,
    pub border_radius: Option<String>,
    pub border_spacing: Option<String>,
    pub border_style: Option<String>,
    pub border_width: Option<String>,
    pub outline: Option<String>,
    pub outline_style: Option<String>,
    pub outline_width: Option<String>,
    pub font_style: Option<String>,
    pub font_weight: Option<String>,
    pub text_decoration: Option<String>,
    pub letter_spacing: Option<String>,
    pub cursor: Option<String>,
    /// Shown in the margin of the range's first line.
    pub gutter_icon: Option<Uri>,
    pub gutter_icon_size: Option<String>,
    pub before: Option<DecorationAttachment>,
    pub after: Option<DecorationAttachment>,
}

/// `DecorationRangeBehavior`: whether a range grows when the person types at
/// its start and at its end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DecorationRangeBehavior {
    /// Grows at both.
    #[default]
    OpenOpen,
    ClosedClosed,
    /// Grows at its start only.
    OpenClosed,
    /// Grows at its end only.
    ClosedOpen,
}

/// `OverviewRulerLane`: where in the scroll bar the range is marked, in its
/// `overview_ruler_color`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverviewRulerLane {
    Left,
    #[default]
    Center,
    Right,
    Full,
}

/// A `TextEditorDecorationType`'s options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecorationStyle {
    /// The background and the border span the whole line.
    pub whole_line: bool,
    pub range_behavior: DecorationRangeBehavior,
    pub overview_ruler_lane: OverviewRulerLane,
    pub appearance: DecorationAppearance,
    /// What light and dark themes have instead: what is set here wins over
    /// `appearance`, value by value (within `before` and `after` too).
    pub light: Option<DecorationAppearance>,
    pub dark: Option<DecorationAppearance>,
}

/// What one range draws before and after itself. What is set wins over what
/// the range's type says, value by value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecorationAttachments {
    pub before: Option<DecorationAttachment>,
    pub after: Option<DecorationAttachment>,
}

/// A decorated range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoration {
    /// Within the document, as the extension last saw it.
    pub range: Range,
    /// Shown when the person points at the range.
    pub hover: Vec<MarkupContent>,
    pub attachments: DecorationAttachments,
    /// Over `attachments`, in a light theme and in a dark one.
    pub light: Option<DecorationAttachments>,
    pub dark: Option<DecorationAttachments>,
}

/// What extensions draw over the text. `key` names a decoration type among
/// those of its extension.
///
/// The editor moves the ranges along with the text as the person types (the
/// extension sends new ones when it is done computing them), and forgets a
/// document's decorations when it closes it.
pub trait DecorationHost {
    /// `window.createTextEditorDecorationType`.
    fn create_decoration_type(&self, key: &str, style: &DecorationStyle);
    /// `TextEditorDecorationType.dispose`: nothing has this type any more.
    fn remove_decoration_type(&self, key: &str);
    /// `TextEditor.setDecorations`: the ranges of `uri` that have type `key`
    /// are exactly `decorations` (possibly none).
    fn set_decorations(&self, key: &str, uri: &Uri, decorations: &[Decoration]);
}

/// A [`DecorationHost`] that draws nothing: the default.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDecorations;

impl DecorationHost for NoDecorations {
    fn create_decoration_type(&self, _: &str, _: &DecorationStyle) {}
    fn remove_decoration_type(&self, _: &str) {}
    fn set_decorations(&self, _: &str, _: &Uri, _: &[Decoration]) {}
}
