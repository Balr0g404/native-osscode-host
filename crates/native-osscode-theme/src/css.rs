//! What CSS makes of the strings VS Code writes into style sheets from
//! icon themes (`css.stringValue` in `cssValue.ts`), so the editor gets the
//! text the browser would draw: `"\\E001"` in a theme is U+E001.

/// The text of `css.stringValue(raw)` (`'…'` with `'` written `\000027`)
/// as a CSS parser reads it (CSS Syntax 3, §4.3.5 and §4.3.7), or `None`
/// when the parser would reject the declaration: a raw newline inside the
/// string, or a trailing backslash escaping the closing quote.
pub(crate) fn string_value(raw: &str) -> Option<String> {
    let quoted = raw.replace('\'', "\\000027");
    let chars: Vec<char> = quoted.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' | '\r' | '\u{c}' => return None,
            '\\' => {
                let Some(&next) = chars.get(i + 1) else {
                    // `\'`: the closing quote is escaped.
                    return None;
                };
                if matches!(next, '\n' | '\u{c}') {
                    i += 2;
                } else if next == '\r' {
                    i += if chars.get(i + 2) == Some(&'\n') {
                        3
                    } else {
                        2
                    };
                } else if next.is_ascii_hexdigit() {
                    let start = i + 1;
                    let mut end = start;
                    while end < chars.len() && end - start < 6 && chars[end].is_ascii_hexdigit() {
                        end += 1;
                    }
                    let digits: String = chars[start..end].iter().collect();
                    let value = u32::from_str_radix(&digits, 16).expect("hex digits");
                    let decoded = match value {
                        0 => '\u{fffd}',
                        _ => char::from_u32(value).unwrap_or('\u{fffd}'),
                    };
                    out.push(decoded);
                    i = end;
                    // One whitespace after the digits belongs to the escape.
                    match chars.get(i) {
                        Some('\r') if chars.get(i + 1) == Some(&'\n') => i += 2,
                        Some(' ' | '\t' | '\n' | '\r' | '\u{c}') => i += 1,
                        _ => {}
                    }
                } else {
                    out.push(next);
                    i += 2;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Some(out)
}

/// `css.sizeValue`: drops what is not `[\w.%+-]`.
pub(crate) fn size_value(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '%' | '+' | '-'))
        .collect()
}

/// `css.identValue`: drops what is not `[_\-a-z0-9]` (any case).
pub(crate) fn ident_value(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_escapes_as_css_does() {
        assert_eq!(string_value("\\E001").as_deref(), Some("\u{e001}"));
        assert_eq!(string_value("\\e001 x").as_deref(), Some("\u{e001}x"));
        assert_eq!(string_value("\\1F600").as_deref(), Some("😀"));
        // At most six digits; the rest is text.
        assert_eq!(string_value("\\0000411").as_deref(), Some("A1"));
        assert_eq!(string_value("\\0").as_deref(), Some("\u{fffd}"));
        assert_eq!(string_value("\\D800").as_deref(), Some("\u{fffd}"));
        assert_eq!(string_value("\\110000").as_deref(), Some("\u{fffd}"));
        assert_eq!(string_value("\\g\\\\").as_deref(), Some("g\\"));
        assert_eq!(string_value("a\\\nb").as_deref(), Some("ab"));
        assert_eq!(string_value("plain").as_deref(), Some("plain"));
    }

    #[test]
    fn a_quote_survives_string_value() {
        assert_eq!(string_value("it's").as_deref(), Some("it's"));
    }

    #[test]
    fn what_breaks_the_declaration_is_none() {
        assert_eq!(string_value("a\nb"), None);
        assert_eq!(string_value("ends\\"), None);
    }

    #[test]
    fn sanitizers_match_css_value() {
        assert_eq!(size_value("150%"), "150%");
        assert_eq!(size_value("12px; color: red"), "12pxcolorred");
        assert_eq!(ident_value("Bold!"), "Bold");
        assert_eq!(ident_value("semi-bold_2"), "semi-bold_2");
    }
}
