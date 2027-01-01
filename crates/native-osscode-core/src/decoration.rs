//! Reads the decorations a runtime sends. Nothing here fails: a value that
//! makes no sense is left out, as a browser leaves out a declaration it
//! cannot read.

use native_osscode_api::decoration::{
    Decoration, DecorationAppearance, DecorationAttachment, DecorationAttachments, DecorationColor,
    DecorationRangeBehavior, DecorationStyle, OverviewRulerLane,
};
use native_osscode_api::theme::color::Color;
use native_osscode_api::workspace::Uri;
use native_osscode_protocol::{
    WireDecoration, WireDecorationAppearance, WireDecorationAttachment, WireDecorationAttachments,
    WireDecorationColor, WireDecorationStyle,
};

use crate::language;

/// Longest CSS value, and longest id of a theme color.
const MAX_VALUE: usize = 256;
/// Longest text of an attachment: it is drawn within a line.
const MAX_CONTENT_TEXT: usize = 4 * 1024;
/// Longest URI of an icon; `data:` ones hold the icon.
const MAX_ICON: usize = 64 * 1024;

pub(crate) fn color(wire: &Option<WireDecorationColor>) -> Option<DecorationColor> {
    match wire.as_ref()? {
        WireDecorationColor::Css(text) if text.len() <= MAX_VALUE => {
            Color::from_css(declared(text)).map(DecorationColor::Value)
        }
        WireDecorationColor::Theme(id) if !id.is_empty() && id.len() <= MAX_VALUE => {
            Some(DecorationColor::Theme(id.clone()))
        }
        _ => None,
    }
}

/// The value itself: what follows a `;` is further CSS for VS Code's own
/// elements (`none; position: absolute`).
fn declared(value: &str) -> &str {
    value.split(';').next().unwrap_or_default().trim()
}

fn css(wire: &Option<String>) -> Option<String> {
    let value = declared(wire.as_ref()?);
    (!value.is_empty() && value.len() <= MAX_VALUE).then(|| value.to_string())
}

fn icon(wire: &Option<String>) -> Option<Uri> {
    let text = wire.as_ref().filter(|text| text.len() <= MAX_ICON)?;
    Uri::parse(text).ok()
}

fn content_text(wire: &Option<String>) -> Option<String> {
    let line = wire.as_ref()?.lines().next()?;
    let end = (0..=line.len().min(MAX_CONTENT_TEXT))
        .rev()
        .find(|at| line.is_char_boundary(*at))?;
    Some(line[..end].to_string())
}

fn attachment(wire: &WireDecorationAttachment) -> DecorationAttachment {
    DecorationAttachment {
        content_text: content_text(&wire.content_text),
        content_icon: icon(&wire.content_icon),
        color: color(&wire.color),
        background_color: color(&wire.background_color),
        border_color: color(&wire.border_color),
        border: css(&wire.border),
        font_style: css(&wire.font_style),
        font_weight: css(&wire.font_weight),
        text_decoration: css(&wire.text_decoration),
        margin: css(&wire.margin),
        width: css(&wire.width),
        height: css(&wire.height),
    }
}

fn attachments(wire: &WireDecorationAttachments) -> DecorationAttachments {
    DecorationAttachments {
        before: wire.before.as_ref().map(attachment),
        after: wire.after.as_ref().map(attachment),
    }
}

fn appearance(wire: &WireDecorationAppearance) -> DecorationAppearance {
    DecorationAppearance {
        color: color(&wire.color),
        background_color: color(&wire.background_color),
        border_color: color(&wire.border_color),
        outline_color: color(&wire.outline_color),
        overview_ruler_color: color(&wire.overview_ruler_color),
        opacity: css(&wire.opacity),
        border: css(&wire.border),
        border_radius: css(&wire.border_radius),
        border_spacing: css(&wire.border_spacing),
        border_style: css(&wire.border_style),
        border_width: css(&wire.border_width),
        outline: css(&wire.outline),
        outline_style: css(&wire.outline_style),
        outline_width: css(&wire.outline_width),
        font_style: css(&wire.font_style),
        font_weight: css(&wire.font_weight),
        text_decoration: css(&wire.text_decoration),
        letter_spacing: css(&wire.letter_spacing),
        cursor: css(&wire.cursor),
        gutter_icon: icon(&wire.gutter_icon),
        gutter_icon_size: css(&wire.gutter_icon_size),
        before: wire.before.as_ref().map(attachment),
        after: wire.after.as_ref().map(attachment),
    }
}

pub(crate) fn style(wire: &WireDecorationStyle) -> DecorationStyle {
    DecorationStyle {
        whole_line: wire.whole_line,
        range_behavior: match wire.range_behavior {
            1 => DecorationRangeBehavior::ClosedClosed,
            2 => DecorationRangeBehavior::OpenClosed,
            3 => DecorationRangeBehavior::ClosedOpen,
            _ => DecorationRangeBehavior::OpenOpen,
        },
        overview_ruler_lane: match wire.overview_ruler_lane {
            Some(1) => OverviewRulerLane::Left,
            Some(4) => OverviewRulerLane::Right,
            Some(7) => OverviewRulerLane::Full,
            _ => OverviewRulerLane::Center,
        },
        appearance: appearance(&wire.appearance),
        light: wire.light.as_ref().map(appearance),
        dark: wire.dark.as_ref().map(appearance),
    }
}

pub(crate) fn decoration(wire: &WireDecoration) -> Decoration {
    Decoration {
        range: language::range(wire.range),
        hover: wire.hover.iter().map(language::markup).collect(),
        attachments: attachments(&wire.attachments),
        light: wire.light.as_ref().map(attachments),
        dark: wire.dark.as_ref().map(attachments),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_makes_no_sense_is_left_out() {
        let wire: WireDecorationStyle = serde_json::from_value(serde_json::json!({
            "range_behavior": 9,
            "overview_ruler_lane": 3,
            "color": { "css": "var(--mine)" },
            "background_color": { "css": "red; background: url(https://example.com)" },
            "border_color": { "theme": "" },
            "text_decoration": "none; position: absolute",
            "cursor": " ; ",
            "border": "x".repeat(MAX_VALUE + 1),
            "gutter_icon": "data:,".to_string() + &"x".repeat(MAX_ICON),
            "after": { "content_text": "é".repeat(MAX_CONTENT_TEXT) + "\nsecond" },
        }))
        .unwrap();
        let read = style(&wire);
        assert_eq!(read.range_behavior, DecorationRangeBehavior::OpenOpen);
        assert_eq!(read.overview_ruler_lane, OverviewRulerLane::Center);
        let after = read.appearance.after.clone().unwrap();
        assert_eq!(after.content_text, Some("é".repeat(MAX_CONTENT_TEXT / 2)));
        assert_eq!(
            read.appearance,
            DecorationAppearance {
                background_color: Some(DecorationColor::Value(Color::RED)),
                text_decoration: Some("none".into()),
                after: Some(after),
                ..DecorationAppearance::default()
            }
        );
    }
}
