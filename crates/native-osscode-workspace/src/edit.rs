//! `vscode.TextEdit` and `vscode.WorkspaceEdit`.

use crate::document::TextDocument;
use crate::position::Range;
use crate::uri::Uri;
use std::fmt;

/// `vscode.TextEdit`: replace `range` with `new_text`. An empty range is an
/// insertion, empty text a deletion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

impl TextEdit {
    pub fn replace(range: Range, new_text: impl Into<String>) -> Self {
        Self {
            range,
            new_text: new_text.into(),
        }
    }

    pub fn insert(position: crate::Position, new_text: impl Into<String>) -> Self {
        Self::replace(Range::new(position, position), new_text)
    }

    pub fn delete(range: Range) -> Self {
        Self::replace(range, "")
    }
}

/// Why a set of edits cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// Two edits change the same text. Touching ranges are fine.
    Overlap { first: Range, second: Range },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::Overlap { first, second } => write!(
                f,
                "overlapping text edits: {}:{}-{}:{} and {}:{}-{}:{}",
                first.start.line,
                first.start.character,
                first.end.line,
                first.end.character,
                second.start.line,
                second.start.character,
                second.end.line,
                second.end.character,
            ),
        }
    }
}

impl std::error::Error for EditError {}

/// The text `document` becomes after `edits`, all of which are expressed
/// against the document as it is now (not one after the other). Ranges
/// are validated into the document first, as VS Code does; edits at the
/// same place apply in the order given.
pub fn apply_edits(document: &TextDocument, edits: &[TextEdit]) -> Result<String, EditError> {
    let mut resolved: Vec<(std::ops::Range<usize>, Range, &str)> = edits
        .iter()
        .map(|edit| {
            (
                document.byte_range(edit.range),
                document.validate_range(edit.range),
                edit.new_text.as_str(),
            )
        })
        .collect();
    // Stable: same-start insertions keep their order.
    resolved.sort_by_key(|(bytes, _, _)| (bytes.start, bytes.end));
    for pair in resolved.windows(2) {
        if pair[0].0.end > pair[1].0.start {
            return Err(EditError::Overlap {
                first: pair[0].1,
                second: pair[1].1,
            });
        }
    }
    let text = document.text();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (bytes, _, new_text) in &resolved {
        out.push_str(&text[cursor..bytes.start]);
        out.push_str(new_text);
        cursor = bytes.end;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

/// A change to the filesystem a [`WorkspaceEdit`] asks for. The editor
/// performs these; this crate never touches the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOperation {
    Create {
        uri: Uri,
        overwrite: bool,
        ignore_if_exists: bool,
        contents: Option<String>,
    },
    Delete {
        uri: Uri,
        recursive: bool,
        ignore_if_not_exists: bool,
    },
    Rename {
        old_uri: Uri,
        new_uri: Uri,
        overwrite: bool,
        ignore_if_exists: bool,
    },
}

/// `vscode.WorkspaceEdit`: text edits grouped by document, in the order
/// documents were first touched, and file operations in call order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceEdit {
    text_edits: Vec<(Uri, Vec<TextEdit>)>,
    file_operations: Vec<FileOperation>,
}

impl WorkspaceEdit {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.text_edits.is_empty() && self.file_operations.is_empty()
    }

    /// Number of documents with text edits.
    pub fn size(&self) -> usize {
        self.text_edits.len()
    }

    pub fn add(&mut self, uri: Uri, edit: TextEdit) {
        match self.text_edits.iter_mut().find(|(u, _)| *u == uri) {
            Some((_, edits)) => edits.push(edit),
            None => self.text_edits.push((uri, vec![edit])),
        }
    }

    pub fn replace(&mut self, uri: Uri, range: Range, new_text: impl Into<String>) {
        self.add(uri, TextEdit::replace(range, new_text));
    }

    pub fn insert(&mut self, uri: Uri, position: crate::Position, new_text: impl Into<String>) {
        self.add(uri, TextEdit::insert(position, new_text));
    }

    pub fn delete(&mut self, uri: Uri, range: Range) {
        self.add(uri, TextEdit::delete(range));
    }

    pub fn create_file(&mut self, uri: Uri, overwrite: bool, ignore_if_exists: bool) {
        self.file_operations.push(FileOperation::Create {
            uri,
            overwrite,
            ignore_if_exists,
            contents: None,
        });
    }

    /// A new file with `contents` in it.
    pub fn create_file_with(
        &mut self,
        uri: Uri,
        contents: impl Into<String>,
        overwrite: bool,
        ignore_if_exists: bool,
    ) {
        self.file_operations.push(FileOperation::Create {
            uri,
            overwrite,
            ignore_if_exists,
            contents: Some(contents.into()),
        });
    }

    pub fn delete_file(&mut self, uri: Uri, recursive: bool, ignore_if_not_exists: bool) {
        self.file_operations.push(FileOperation::Delete {
            uri,
            recursive,
            ignore_if_not_exists,
        });
    }

    pub fn rename_file(
        &mut self,
        old_uri: Uri,
        new_uri: Uri,
        overwrite: bool,
        ignore_if_exists: bool,
    ) {
        self.file_operations.push(FileOperation::Rename {
            old_uri,
            new_uri,
            overwrite,
            ignore_if_exists,
        });
    }

    /// `edit.entries()`: documents and their edits.
    pub fn entries(&self) -> &[(Uri, Vec<TextEdit>)] {
        &self.text_edits
    }

    pub fn file_operations(&self) -> &[FileOperation] {
        &self.file_operations
    }

    pub fn has(&self, uri: &Uri) -> bool {
        self.text_edits.iter().any(|(u, _)| u == uri)
    }

    pub fn get(&self, uri: &Uri) -> &[TextEdit] {
        self.text_edits
            .iter()
            .find(|(u, _)| u == uri)
            .map_or(&[], |(_, edits)| edits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Position;

    fn doc(text: &str) -> TextDocument {
        TextDocument::new(Uri::file("/a.txt", false), "plaintext", 1, text.to_owned())
    }

    fn r(a: (u32, u32), b: (u32, u32)) -> Range {
        Range::new(Position::new(a.0, a.1), Position::new(b.0, b.1))
    }

    #[test]
    fn edits_are_relative_to_the_original_text() {
        let d = doc("hello world\nsecond");
        let out = apply_edits(
            &d,
            &[
                TextEdit::replace(r((1, 0), (1, 6)), "2nd"),
                TextEdit::replace(r((0, 0), (0, 5)), "HELLO"),
                TextEdit::insert(Position::new(0, 11), "!"),
            ],
        )
        .unwrap();
        assert_eq!(out, "HELLO world!\n2nd");
    }

    #[test]
    fn overlap_is_an_error_but_touching_is_not() {
        let d = doc("abcdef");
        assert!(matches!(
            apply_edits(
                &d,
                &[
                    TextEdit::replace(r((0, 0), (0, 3)), "x"),
                    TextEdit::replace(r((0, 2), (0, 4)), "y")
                ]
            ),
            Err(EditError::Overlap { .. })
        ));
        let out = apply_edits(
            &d,
            &[
                TextEdit::replace(r((0, 0), (0, 3)), "x"),
                TextEdit::replace(r((0, 3), (0, 6)), "y"),
            ],
        )
        .unwrap();
        assert_eq!(out, "xy");
    }

    #[test]
    fn insertions_at_one_place_keep_their_order() {
        let d = doc("ab");
        let at = Position::new(0, 1);
        let out = apply_edits(&d, &[TextEdit::insert(at, "1"), TextEdit::insert(at, "2")]).unwrap();
        assert_eq!(out, "a12b");
    }

    #[test]
    fn out_of_range_edits_are_clamped_and_unicode_is_respected() {
        let d = doc("a😀b");
        let out = apply_edits(
            &d,
            &[
                TextEdit::replace(r((0, 1), (0, 3)), "-"),
                TextEdit::insert(Position::new(5, 5), "!"),
            ],
        )
        .unwrap();
        assert_eq!(out, "a-b!");
    }

    #[test]
    fn workspace_edit_groups_by_document() {
        let (a, b) = (Uri::file("/a", false), Uri::file("/b", false));
        let mut edit = WorkspaceEdit::new();
        edit.insert(a.clone(), Position::new(0, 0), "x");
        edit.delete(b.clone(), r((0, 0), (0, 1)));
        edit.insert(a.clone(), Position::new(1, 0), "y");
        edit.rename_file(a.clone(), b.clone(), false, false);
        assert_eq!(edit.size(), 2);
        assert_eq!(edit.get(&a).len(), 2);
        assert_eq!(edit.entries()[0].0, a);
        assert_eq!(edit.file_operations().len(), 1);
        assert!(!edit.is_empty());
    }
}
