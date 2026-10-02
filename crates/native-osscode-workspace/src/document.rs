//! `vscode.TextDocument`: the text of one file, indexed by line and
//! UTF-16 column the way extensions see it.

use crate::position::{Position, Range};
use crate::uri::Uri;

/// `vscode.EndOfLine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndOfLine {
    Lf,
    CrLf,
}

/// `vscode.TextLine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLine {
    pub line_number: u32,
    /// The line without its line break.
    pub text: String,
    pub range: Range,
    pub range_including_line_break: Range,
    /// Column of the first character that is not whitespace, or the line's
    /// length when there is none.
    pub first_non_whitespace_character_index: u32,
    pub is_empty_or_whitespace: bool,
}

/// An open document. The text is the editor's current buffer, not the
/// file on disk.
#[derive(Debug, Clone)]
pub struct TextDocument {
    uri: Uri,
    language_id: String,
    version: i32,
    text: String,
    /// Byte offset of the start of each line; always starts with 0.
    line_starts: Vec<usize>,
}

/// Byte length of the line break starting at `bytes[i]`, if any: `\r\n`,
/// `\n` or a lone `\r` — the three VS Code splits lines on.
fn line_break_at(bytes: &[u8], i: usize) -> usize {
    match bytes[i] {
        b'\n' => 1,
        b'\r' if bytes.get(i + 1) == Some(&b'\n') => 2,
        b'\r' => 1,
        _ => 0,
    }
}

fn compute_line_starts(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut starts = vec![0];
    let mut i = 0;
    while i < bytes.len() {
        let length = line_break_at(bytes, i);
        if length == 0 {
            i += 1;
        } else {
            i += length;
            starts.push(i);
        }
    }
    starts
}

impl TextDocument {
    pub fn new(uri: Uri, language_id: impl Into<String>, version: i32, text: String) -> Self {
        let line_starts = compute_line_starts(&text);
        Self {
            uri,
            language_id: language_id.into(),
            version,
            text,
            line_starts,
        }
    }

    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    pub fn language_id(&self) -> &str {
        &self.language_id
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    /// The whole text, line breaks as the file has them.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> u32 {
        self.line_starts.len() as u32
    }

    /// `document.eol`: `\r\n` when the first line break is one.
    pub fn eol(&self) -> EndOfLine {
        match self.text.find(['\r', '\n']) {
            Some(i) if self.text[i..].starts_with("\r\n") => EndOfLine::CrLf,
            _ => EndOfLine::Lf,
        }
    }

    pub(crate) fn replace_text(&mut self, text: String, version: i32) {
        self.line_starts = compute_line_starts(&text);
        self.text = text;
        self.version = version;
    }

    /// Byte range of a line without its break.
    fn line_bounds(&self, line: usize) -> (usize, usize) {
        let start = self.line_starts[line];
        let end = match self.line_starts.get(line + 1) {
            Some(&next) => {
                let bytes = self.text.as_bytes();
                // Step back over the break that ends this line.
                if next >= 2 && bytes[next - 2] == b'\r' && bytes[next - 1] == b'\n' {
                    next - 2
                } else {
                    next - 1
                }
            }
            None => self.text.len(),
        };
        (start, end)
    }

    /// `document.lineAt(line)`; `None` past the last line.
    pub fn line_at(&self, line: u32) -> Option<TextLine> {
        let index = line as usize;
        if index >= self.line_starts.len() {
            return None;
        }
        let (start, end) = self.line_bounds(index);
        let text = self.text[start..end].to_owned();
        let length = utf16_len(&text);
        let first = text
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| c.len_utf16() as u32)
            .sum::<u32>();
        let including_end = if index + 1 < self.line_starts.len() {
            Position::new(line + 1, 0)
        } else {
            Position::new(line, length)
        };
        Some(TextLine {
            line_number: line,
            range: Range::new(Position::new(line, 0), Position::new(line, length)),
            range_including_line_break: Range::new(Position::new(line, 0), including_end),
            first_non_whitespace_character_index: first,
            is_empty_or_whitespace: first == length,
            text,
        })
    }

    /// `document.validatePosition`: clamps into the document, and never
    /// lands inside a surrogate pair (it moves back to the pair's start).
    pub fn validate_position(&self, position: Position) -> Position {
        let last = self.line_starts.len() - 1;
        if position.line as usize > last {
            let (start, end) = self.line_bounds(last);
            return Position::new(last as u32, utf16_len(&self.text[start..end]));
        }
        let (start, end) = self.line_bounds(position.line as usize);
        let (_, utf16) = byte_in_line(&self.text[start..end], position.character);
        Position::new(position.line, utf16)
    }

    /// `document.validateRange`.
    pub fn validate_range(&self, range: Range) -> Range {
        Range::new(
            self.validate_position(range.start),
            self.validate_position(range.end),
        )
    }

    /// Byte offset in [`TextDocument::text`] of a (validated) position.
    pub fn byte_offset(&self, position: Position) -> usize {
        let position = self.validate_position(position);
        let (start, end) = self.line_bounds(position.line as usize);
        start + byte_in_line(&self.text[start..end], position.character).0
    }

    pub(crate) fn byte_range(&self, range: Range) -> std::ops::Range<usize> {
        let range = self.validate_range(range);
        self.byte_offset(range.start)..self.byte_offset(range.end)
    }

    /// `document.getText(range)`; the whole text for `None`.
    pub fn get_text(&self, range: Option<Range>) -> &str {
        match range {
            Some(range) => &self.text[self.byte_range(range)],
            None => &self.text,
        }
    }

    /// `document.offsetAt`: UTF-16 offset from the start of the text.
    pub fn offset_at(&self, position: Position) -> u32 {
        let byte = self.byte_offset(position);
        utf16_len(&self.text[..byte])
    }

    /// `document.positionAt`: clamped into the document.
    pub fn position_at(&self, offset: u32) -> Position {
        let mut remaining = offset;
        let mut byte = 0;
        for c in self.text.chars() {
            let width = c.len_utf16() as u32;
            if remaining < width {
                break;
            }
            remaining -= width;
            byte += c.len_utf8();
        }
        let line = self.line_starts.partition_point(|&start| start <= byte) - 1;
        let (start, end) = self.line_bounds(line);
        let column = utf16_len(&self.text[start..byte.min(end)]);
        Position::new(line as u32, column)
    }
}

pub(crate) fn utf16_len(text: &str) -> u32 {
    text.chars().map(|c| c.len_utf16() as u32).sum()
}

/// Byte offset and UTF-16 column of `character` within one line's text,
/// clamped to the line's end and rounded down off a surrogate pair's
/// middle.
fn byte_in_line(line: &str, character: u32) -> (usize, u32) {
    let (mut byte, mut utf16) = (0, 0);
    for c in line.chars() {
        let width = c.len_utf16() as u32;
        if utf16 + width > character {
            break;
        }
        utf16 += width;
        byte += c.len_utf8();
    }
    (byte, utf16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> TextDocument {
        TextDocument::new(Uri::file("/a.txt", false), "plaintext", 1, text.to_owned())
    }

    #[test]
    fn splits_lines_on_lf_crlf_and_cr() {
        let d = doc("a\nb\r\nc\rd");
        assert_eq!(d.line_count(), 4);
        let lines: Vec<_> = (0..4).map(|n| d.line_at(n).unwrap().text).collect();
        assert_eq!(lines, ["a", "b", "c", "d"]);
        assert!(d.line_at(4).is_none());
        assert_eq!(d.eol(), EndOfLine::Lf);
        assert_eq!(doc("a\r\nb").eol(), EndOfLine::CrLf);
    }

    #[test]
    fn trailing_newline_makes_an_empty_last_line() {
        let d = doc("a\n");
        assert_eq!(d.line_count(), 2);
        assert!(d.line_at(1).unwrap().is_empty_or_whitespace);
        assert_eq!(doc("").line_count(), 1);
    }

    #[test]
    fn columns_count_utf16_units() {
        // 😀 is one char, two UTF-16 units, four UTF-8 bytes.
        let d = doc("a😀b\nxé");
        let line = d.line_at(0).unwrap();
        assert_eq!(line.range.end, Position::new(0, 4));
        assert_eq!(
            d.get_text(Some(Range::new(Position::new(0, 1), Position::new(0, 3)))),
            "😀"
        );
        assert_eq!(d.offset_at(Position::new(1, 1)), 6);
        assert_eq!(d.position_at(6), Position::new(1, 1));
        assert_eq!(d.position_at(2), Position::new(0, 1)); // inside the pair: rounds down
    }

    #[test]
    fn validate_clamps_and_avoids_surrogate_middles() {
        let d = doc("a😀\nb");
        assert_eq!(
            d.validate_position(Position::new(0, 2)),
            Position::new(0, 1)
        );
        assert_eq!(
            d.validate_position(Position::new(0, 99)),
            Position::new(0, 3)
        );
        assert_eq!(
            d.validate_position(Position::new(9, 9)),
            Position::new(1, 1)
        );
        assert_eq!(d.offset_at(Position::new(0, 99)), 3);
    }

    #[test]
    fn crlf_positions_exclude_the_break() {
        let d = doc("ab\r\ncd");
        assert_eq!(
            d.validate_position(Position::new(0, 5)),
            Position::new(0, 2)
        );
        assert_eq!(d.offset_at(Position::new(1, 0)), 4);
        assert_eq!(d.position_at(3), Position::new(0, 2)); // between \r and \n
        let l = d.line_at(0).unwrap();
        assert_eq!(l.range_including_line_break.end, Position::new(1, 0));
    }

    #[test]
    fn first_non_whitespace_and_blank_lines() {
        let d = doc("  \tx\n   ");
        assert_eq!(
            d.line_at(0).unwrap().first_non_whitespace_character_index,
            3
        );
        assert!(d.line_at(1).unwrap().is_empty_or_whitespace);
    }
}
