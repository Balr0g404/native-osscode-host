//! CSS colors (CSS Color 4), for the places where VS Code puts what an
//! extension wrote straight into a style sheet: a decoration's `color` is
//! `red` or `rgba(255, 0, 0, 0.3)` as often as it is `#ff0000`.

use crate::color::{is_valid_hex, Color};

impl Color {
    /// The color `text` stands for in a style sheet: hexadecimal, a name,
    /// `transparent`, `rgb()`, `rgba()`, `hsl()` or `hsla()`, in the syntax
    /// with commas or the one without. `None` for what a browser would
    /// ignore, and for what only it can know (`var()`, `inherit`, a color
    /// space beyond sRGB).
    pub fn from_css(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        if text.starts_with('#') {
            return is_valid_hex(&text).then(|| Self::from_hex(&text)).flatten();
        }
        if text == "transparent" {
            return Some(Self::rgba(0, 0, 0, 0));
        }
        if let Ok(at) = NAMES.binary_search_by_key(&text.as_str(), |(name, _)| name) {
            let [_, r, g, b] = NAMES[at].1.to_be_bytes();
            return Some(Self::rgba(r, g, b, 0xff));
        }
        let (name, rest) = text.split_once('(')?;
        let arguments: Vec<&str> = rest
            .strip_suffix(')')?
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | '/'))
            .filter(|argument| !argument.is_empty())
            .collect();
        let (first, second, third, alpha) = match arguments[..] {
            [first, second, third] => (first, second, third, "1"),
            [first, second, third, alpha] => (first, second, third, alpha),
            _ => return None,
        };
        let alpha = byte(number(alpha, 1.0)? * 255.0);
        let [r, g, b] = match name {
            "rgb" | "rgba" => [first, second, third].map(|channel| number(channel, 255.0)),
            "hsl" | "hsla" => hsl(
                hue(first)?,
                // `50` stands for `50%` in the syntax without commas.
                number(second.trim_end_matches('%'), 1.0)? / 100.0,
                number(third.trim_end_matches('%'), 1.0)? / 100.0,
            )
            .map(|channel| Some(channel * 255.0)),
            _ => return None,
        };
        Some(Self::rgba(byte(r?), byte(g?), byte(b?), alpha))
    }
}

/// A number, or a percentage of `whole`.
fn number(text: &str, whole: f64) -> Option<f64> {
    let (digits, percentage) = match text.strip_suffix('%') {
        Some(digits) => (digits, true),
        None => (text, false),
    };
    // Rust also reads `inf` and `nan`.
    let value: f64 = digits
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())?;
    // Multiplied first: 50% of 255 is 127.5, not a little less.
    Some(if percentage {
        value * whole / 100.0
    } else {
        value
    })
}

fn byte(value: f64) -> u8 {
    value.clamp(0.0, 255.0).round() as u8
}

/// An angle, in degrees.
fn hue(text: &str) -> Option<f64> {
    for (unit, degrees) in [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 180.0 / std::f64::consts::PI),
        ("turn", 360.0),
    ] {
        if let Some(digits) = text.strip_suffix(unit) {
            return number(digits, 1.0).map(|value| value * degrees);
        }
    }
    number(text, 1.0)
}

/// CSS Color 4, §7.1: each channel from 0 to 1.
fn hsl(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let (saturation, lightness) = (saturation.clamp(0.0, 1.0), lightness.clamp(0.0, 1.0));
    let amplitude = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|n| {
        let k = (n + hue.rem_euclid(360.0) / 30.0) % 12.0;
        lightness - amplitude * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

/// The named colors, sorted.
#[rustfmt::skip]
const NAMES: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_extensions_write() {
        for (text, color) in [
            ("#FF0000", "#ff0000"),
            (" #abc8 ", "#aabbcc88"),
            ("red", "#ff0000"),
            ("RebeccaPurple", "#663399"),
            ("transparent", "#00000000"),
            ("rgb(1, 2, 3)", "#010203"),
            ("rgba(255,255,64,0.07)", "#ffff4012"),
            ("rgba(100%, 0%, 50%, 50%)", "#ff008080"),
            ("rgb(1 2 3 / 50%)", "#01020380"),
            ("rgba(300, -5, 0, 7)", "#ff0000"),
            ("hsl(120, 100%, 25%)", "#008000"),
            ("hsla(0.5turn, 100%, 50%, 0.5)", "#00ffff80"),
            ("hsl(-120deg 100 50)", "#0000ff"),
        ] {
            let read = Color::from_css(text).map(|color| color.to_string());
            assert_eq!(read.as_deref(), Some(color), "{text:?}");
        }
    }

    #[test]
    fn refuses_what_a_browser_would_ignore_or_alone_can_know() {
        for text in [
            "",
            "#12345",
            "#zz0000",
            "reddish",
            "var(--vscode-editor-foreground)",
            "inherit",
            "rgb(1, 2)",
            "rgb(1, 2, 3, 4, 5)",
            "rgb(nan, inf, 3)",
            "rgb(1, 2, 3",
            "red; background: url(https://example.com)",
        ] {
            assert_eq!(Color::from_css(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_names_are_sorted() {
        assert!(NAMES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(NAMES.len(), 148);
    }
}
