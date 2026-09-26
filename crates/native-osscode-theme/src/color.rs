//! Colors as VS Code reads them from themes.

use std::fmt;

/// An sRGB color with alpha, 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// VS Code's `_parseHexDigit` on a UTF-16 code unit: anything that is not a
/// hex digit counts as 0.
fn digit(unit: u16) -> u8 {
    char::from_u32(u32::from(unit))
        .and_then(|c| c.to_digit(16))
        .map_or(0, |value| value as u8)
}

impl Color {
    pub const RED: Color = Color::rgba(0xff, 0, 0, 0xff);

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// VS Code's `Color.Format.CSS.parseHex`: `#rgb`, `#rgba`, `#rrggbb` or
    /// `#rrggbbaa`; `None` for anything else. (VS Code's `Color.fromHex`
    /// then falls back to red — see [`Color::from_theme`].)
    pub fn from_hex(hex: &str) -> Option<Self> {
        // JS indexes strings by UTF-16 code unit.
        let units: Vec<u16> = hex.encode_utf16().collect();
        if units.first() != Some(&u16::from(b'#')) {
            return None;
        }
        let pair = |i: usize| 16 * digit(units[i]) + digit(units[i + 1]);
        let double = |i: usize| 17 * digit(units[i]);
        match units.len() {
            7 => Some(Self::rgba(pair(1), pair(3), pair(5), 0xff)),
            9 => Some(Self::rgba(pair(1), pair(3), pair(5), pair(7))),
            4 => Some(Self::rgba(double(1), double(2), double(3), 0xff)),
            5 => Some(Self::rgba(double(1), double(2), double(3), double(4))),
            _ => None,
        }
    }

    /// A theme's color value as VS Code applies it: `Color.fromHex`, which
    /// turns anything unparseable into red.
    pub fn from_theme(value: &str) -> Self {
        Self::from_hex(value).unwrap_or(Self::RED)
    }
}

/// vscode-textmate's `isValidHexColor`: `#` then exactly 3, 4, 6 or 8 hex
/// digits. Token colors failing it are ignored rather than turned red.
pub fn is_valid_hex(hex: &str) -> bool {
    hex.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)?;
        if self.a != 0xff {
            write!(f, "{:02x}", self.a)?;
        }
        Ok(())
    }
}

impl serde::Serialize for Color {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_four_hex_forms_like_vscode() {
        assert_eq!(
            Color::from_hex("#1e1e2e"),
            Some(Color::rgba(0x1e, 0x1e, 0x2e, 0xff))
        );
        assert_eq!(
            Color::from_hex("#1E1E2E80"),
            Some(Color::rgba(0x1e, 0x1e, 0x2e, 0x80))
        );
        assert_eq!(
            Color::from_hex("#abc"),
            Some(Color::rgba(0xaa, 0xbb, 0xcc, 0xff))
        );
        assert_eq!(
            Color::from_hex("#abc8"),
            Some(Color::rgba(0xaa, 0xbb, 0xcc, 0x88))
        );
    }

    #[test]
    fn rejects_what_vscode_rejects_and_zeroes_bad_digits() {
        for invalid in ["", "1e1e2e", "#1e1e2", "#1e1e2e8", "red", "rgb(1, 2, 3)"] {
            assert_eq!(Color::from_hex(invalid), None, "{invalid:?}");
        }
        // VS Code's `_parseHexDigit` maps anything else to 0.
        assert_eq!(Color::from_hex("#zz0000"), Some(Color::rgba(0, 0, 0, 0xff)));
    }

    #[test]
    fn counts_and_reads_utf16_units_like_javascript() {
        // Three emoji are 6 UTF-16 units: a 7-unit `#rrggbb` of non-digits.
        assert_eq!(Color::from_hex("#😀😀😀"), Some(Color::rgba(0, 0, 0, 0xff)));
        assert_eq!(Color::from_hex("#😀f"), Some(Color::rgba(0, 0, 0xff, 0xff)));
        assert_eq!(Color::from_hex("#é1e2e"), None);
        assert_eq!(Color::from_hex("#éé"), None);
    }

    #[test]
    fn a_textmate_color_must_be_strictly_hex() {
        assert!(is_valid_hex("#aBc"));
        assert!(is_valid_hex("#aabbccdd"));
        assert!(!is_valid_hex("#zz0000"));
        assert!(!is_valid_hex("#12345"));
    }

    #[test]
    fn displays_as_hex() {
        assert_eq!(Color::rgba(0x1e, 0x1e, 0x2e, 0xff).to_string(), "#1e1e2e");
        assert_eq!(Color::rgba(0x1e, 0x1e, 0x2e, 0x80).to_string(), "#1e1e2e80");
    }
}
