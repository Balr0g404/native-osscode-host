//! The set of open documents and workspace folders, and the
//! `onDidOpen` / `onDidChange` / `onDidSave` / `onDidClose` events their
//! changes produce.
//!
//! Every method that changes something returns the [`DocumentEvent`]s to
//! deliver; the store sends nothing itself, so the editor decides on which
//! thread, and in what batch, extensions hear about it.
//!
//! URIs name documents as they are written — like VS Code, a symlink and its
//! target are two documents. An editor that wants them merged resolves the
//! link before calling in.

use crate::document::{utf16_len, TextDocument};
use crate::edit::{apply_edits, EditError, FileOperation, TextEdit, WorkspaceEdit};
use crate::position::Range;
use crate::uri::Uri;
use std::collections::HashMap;
use std::fmt;

/// How the filesystem compares paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathPolicy {
    pub case_sensitive: bool,
}

impl PathPolicy {
    /// Windows and macOS volumes are case-insensitive by default, Linux
    /// ones are not. A volume can differ; the editor then picks its own.
    pub const fn host() -> Self {
        Self {
            case_sensitive: !cfg!(any(windows, target_os = "macos")),
        }
    }
}

/// One edit of a `change` event, as `TextDocumentContentChangeEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentChange {
    /// The replaced range, relative to the text after the previous change
    /// of the same event; `None` replaces the whole text.
    pub range: Option<Range>,
    pub text: String,
}

/// A [`ContentChange`] once applied, with what extensions also get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedChange {
    pub range: Range,
    /// UTF-16 offset of `range.start` in the text before the change.
    pub range_offset: u32,
    /// UTF-16 length of the replaced text.
    pub range_length: u32,
    pub text: String,
}

/// What happened to a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentEvent {
    Open {
        uri: Uri,
        language_id: String,
        version: i32,
        text: String,
    },
    Change {
        uri: Uri,
        version: i32,
        changes: Vec<AppliedChange>,
    },
    Save {
        uri: Uri,
    },
    Close {
        uri: Uri,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    AlreadyOpen(Uri),
    NotOpen(Uri),
    Edit(EditError),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::AlreadyOpen(uri) => write!(f, "document is already open: {uri}"),
            StoreError::NotOpen(uri) => write!(f, "document is not open: {uri}"),
            StoreError::Edit(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<EditError> for StoreError {
    fn from(error: EditError) -> Self {
        StoreError::Edit(error)
    }
}

/// `vscode.WorkspaceFolder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFolder {
    pub uri: Uri,
    pub name: String,
    pub index: usize,
}

/// What [`DocumentStore::apply_edit`] did and what is left to the editor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppliedEdit {
    /// `Change` events for the open documents that were edited.
    pub events: Vec<DocumentEvent>,
    /// Edits for documents that are not open: the editor loads and edits
    /// those files itself.
    pub unopened: Vec<(Uri, Vec<TextEdit>)>,
    /// File operations to perform, after the edits.
    pub file_operations: Vec<FileOperation>,
}

#[derive(Debug)]
struct Entry {
    document: TextDocument,
    dirty: bool,
}

/// Open documents, in the order they were opened, and workspace folders.
#[derive(Debug)]
pub struct DocumentStore {
    policy: PathPolicy,
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
    folders: Vec<WorkspaceFolder>,
}

impl Default for DocumentStore {
    fn default() -> Self {
        Self::new(PathPolicy::host())
    }
}

impl DocumentStore {
    pub fn new(policy: PathPolicy) -> Self {
        Self {
            policy,
            entries: Vec::new(),
            index: HashMap::new(),
            folders: Vec::new(),
        }
    }

    fn key(&self, uri: &Uri) -> String {
        uri.key(self.policy.case_sensitive)
    }

    fn position(&self, uri: &Uri) -> Result<usize, StoreError> {
        self.index
            .get(&self.key(uri))
            .copied()
            .ok_or_else(|| StoreError::NotOpen(uri.clone()))
    }

    fn reindex(&mut self) {
        self.index = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| (self.key(entry.document.uri()), i))
            .collect();
    }

    /// `vscode.workspace.textDocuments`.
    pub fn documents(&self) -> impl Iterator<Item = &TextDocument> {
        self.entries.iter().map(|entry| &entry.document)
    }

    pub fn get(&self, uri: &Uri) -> Option<&TextDocument> {
        let i = *self.index.get(&self.key(uri))?;
        Some(&self.entries[i].document)
    }

    pub fn is_dirty(&self, uri: &Uri) -> bool {
        self.get(uri).is_some() && self.position(uri).is_ok_and(|i| self.entries[i].dirty)
    }

    /// A document was opened in the editor.
    pub fn open(
        &mut self,
        uri: Uri,
        language_id: &str,
        text: String,
    ) -> Result<DocumentEvent, StoreError> {
        let key = self.key(&uri);
        if self.index.contains_key(&key) {
            return Err(StoreError::AlreadyOpen(uri));
        }
        let document = TextDocument::new(uri.clone(), language_id, 1, text.clone());
        self.index.insert(key, self.entries.len());
        self.entries.push(Entry {
            document,
            dirty: false,
        });
        Ok(DocumentEvent::Open {
            uri,
            language_id: language_id.to_owned(),
            version: 1,
            text,
        })
    }

    /// The text changed: `changes` apply one after the other, and the
    /// version goes up by one for the whole event.
    pub fn change(
        &mut self,
        uri: &Uri,
        changes: &[ContentChange],
    ) -> Result<DocumentEvent, StoreError> {
        let i = self.position(uri)?;
        let document = &mut self.entries[i].document;
        let mut text = document.text().to_owned();
        let mut scratch = document.clone();
        let mut applied = Vec::with_capacity(changes.len());
        for change in changes {
            let range = match change.range {
                Some(range) => scratch.validate_range(range),
                None => Range::new(
                    crate::Position::new(0, 0),
                    scratch.position_at(utf16_len(scratch.text())),
                ),
            };
            let range_offset = scratch.offset_at(range.start);
            let range_length = scratch.offset_at(range.end) - range_offset;
            text = apply_edits(&scratch, &[TextEdit::replace(range, change.text.clone())])?;
            scratch.replace_text(text.clone(), scratch.version());
            applied.push(AppliedChange {
                range,
                range_offset,
                range_length,
                text: change.text.clone(),
            });
        }
        let version = document.version() + 1;
        document.replace_text(text, version);
        self.entries[i].dirty = true;
        Ok(DocumentEvent::Change {
            uri: self.entries[i].document.uri().clone(),
            version,
            changes: applied,
        })
    }

    /// The document was written to disk.
    pub fn save(&mut self, uri: &Uri) -> Result<DocumentEvent, StoreError> {
        let i = self.position(uri)?;
        self.entries[i].dirty = false;
        Ok(DocumentEvent::Save {
            uri: self.entries[i].document.uri().clone(),
        })
    }

    /// The document was closed in the editor.
    pub fn close(&mut self, uri: &Uri) -> Result<DocumentEvent, StoreError> {
        let i = self.position(uri)?;
        let entry = self.entries.remove(i);
        self.reindex();
        Ok(DocumentEvent::Close {
            uri: entry.document.uri().clone(),
        })
    }

    /// `vscode.workspace.applyEdit`, for what the store knows: edits to
    /// open documents apply now — all or none, so a conflict in one
    /// document leaves every document as it was.
    pub fn apply_edit(&mut self, edit: &WorkspaceEdit) -> Result<AppliedEdit, StoreError> {
        let mut outcome = AppliedEdit {
            file_operations: edit.file_operations().to_vec(),
            ..AppliedEdit::default()
        };
        // Validate every document's edits before touching any.
        let mut open = Vec::new();
        for (uri, edits) in edit.entries() {
            match self.get(uri) {
                Some(document) => {
                    apply_edits(document, edits)?;
                    open.push((uri, edits));
                }
                None => outcome.unopened.push((uri.clone(), edits.clone())),
            }
        }
        // Validated: from here on nothing fails. Each edit becomes one
        // change, last position first, so that every range still means what
        // the extension wrote.
        for (uri, edits) in open {
            let document = self.get(uri).expect("checked above");
            // Insertions at one place keep their order: applied last first
            // too, each pushing the previous one right.
            let mut sorted: Vec<(usize, &TextEdit)> = edits.iter().enumerate().collect();
            sorted
                .sort_by_key(|(i, e)| std::cmp::Reverse((document.byte_range(e.range).start, *i)));
            let changes: Vec<ContentChange> = sorted
                .into_iter()
                .map(|(_, e)| ContentChange {
                    range: Some(e.range),
                    text: e.new_text.clone(),
                })
                .collect();
            outcome.events.push(self.change(uri, &changes)?);
        }
        Ok(outcome)
    }

    /// `vscode.workspace.workspaceFolders`: replaces the folders.
    pub fn set_folders(&mut self, folders: Vec<(Uri, String)>) {
        self.folders = folders
            .into_iter()
            .enumerate()
            .map(|(index, (uri, name))| WorkspaceFolder { uri, name, index })
            .collect();
    }

    pub fn folders(&self) -> &[WorkspaceFolder] {
        &self.folders
    }

    /// `vscode.workspace.getWorkspaceFolder`: the folder containing `uri`
    /// (the innermost when folders nest). Compares whole path segments, so
    /// `/work/app2` is not inside `/work/app`; case follows the policy.
    pub fn workspace_folder(&self, uri: &Uri) -> Option<&WorkspaceFolder> {
        self.folders
            .iter()
            .filter(|folder| self.contains(folder, uri))
            .max_by_key(|folder| folder.uri.path().len())
    }

    fn contains(&self, folder: &WorkspaceFolder, uri: &Uri) -> bool {
        let fold = |s: &str| {
            if self.policy.case_sensitive {
                s.to_owned()
            } else {
                s.to_lowercase()
            }
        };
        if folder.uri.scheme() != uri.scheme()
            || fold(folder.uri.authority()) != fold(uri.authority())
        {
            return false;
        }
        let root = fold(folder.uri.path());
        let root = root.trim_end_matches('/');
        let path = fold(uri.path());
        path == root
            || path
                .strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    /// `vscode.workspace.asRelativePath`: `uri` relative to its folder,
    /// with `/` separators; its full path when it is in none.
    pub fn as_relative_path(&self, uri: &Uri) -> String {
        match self.workspace_folder(uri) {
            Some(folder) => {
                let root = folder.uri.path().trim_end_matches('/');
                uri.path()[root.len().min(uri.path().len())..]
                    .trim_start_matches('/')
                    .to_owned()
            }
            None => uri.path().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Position;

    fn store() -> DocumentStore {
        DocumentStore::new(PathPolicy {
            case_sensitive: true,
        })
    }

    fn insert(line: u32, character: u32, text: &str) -> ContentChange {
        let p = Position::new(line, character);
        ContentChange {
            range: Some(Range::new(p, p)),
            text: text.to_owned(),
        }
    }

    #[test]
    fn open_change_save_close_lifecycle() {
        let mut s = store();
        let uri = Uri::file("/w/a.txt", false);
        let open = s.open(uri.clone(), "plaintext", "ab".into()).unwrap();
        assert!(matches!(open, DocumentEvent::Open { version: 1, .. }));
        assert!(matches!(
            s.open(uri.clone(), "plaintext", String::new()),
            Err(StoreError::AlreadyOpen(_))
        ));

        // Two changes in one event: the second range is relative to the
        // text after the first.
        let event = s
            .change(&uri, &[insert(0, 1, "X"), insert(0, 3, "Y")])
            .unwrap();
        let DocumentEvent::Change {
            version, changes, ..
        } = event
        else {
            panic!()
        };
        assert_eq!(version, 2);
        assert_eq!(changes[1].range_offset, 3);
        assert_eq!(s.get(&uri).unwrap().text(), "aXbY");
        assert!(s.is_dirty(&uri));

        s.save(&uri).unwrap();
        assert!(!s.is_dirty(&uri));
        s.close(&uri).unwrap();
        assert!(s.get(&uri).is_none());
        assert!(matches!(s.close(&uri), Err(StoreError::NotOpen(_))));
    }

    #[test]
    fn full_replacement_and_range_length_in_utf16() {
        let mut s = store();
        let uri = Uri::file("/a", false);
        s.open(uri.clone(), "plaintext", "a😀b".into()).unwrap();
        let r = Range::new(Position::new(0, 1), Position::new(0, 3));
        let DocumentEvent::Change { changes, .. } = s
            .change(
                &uri,
                &[ContentChange {
                    range: Some(r),
                    text: "-".into(),
                }],
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!((changes[0].range_offset, changes[0].range_length), (1, 2));
        s.change(
            &uri,
            &[ContentChange {
                range: None,
                text: "new".into(),
            }],
        )
        .unwrap();
        assert_eq!(s.get(&uri).unwrap().text(), "new");
    }

    #[test]
    fn case_policy_decides_document_identity() {
        let mut sensitive = store();
        sensitive
            .open(Uri::file("/A.txt", false), "x", String::new())
            .unwrap();
        assert!(sensitive.get(&Uri::file("/a.txt", false)).is_none());

        let mut insensitive = DocumentStore::new(PathPolicy {
            case_sensitive: false,
        });
        insensitive
            .open(Uri::file("C:\\Work\\A.txt", true), "x", String::new())
            .unwrap();
        // Same file on Windows: other drive-letter case, other name case.
        assert!(insensitive
            .get(&Uri::file("c:\\work\\a.TXT", true))
            .is_some());
    }

    #[test]
    fn closing_keeps_other_documents_reachable() {
        let mut s = store();
        let (a, b, c) = (
            Uri::file("/a", false),
            Uri::file("/b", false),
            Uri::file("/c", false),
        );
        for u in [&a, &b, &c] {
            s.open(u.clone(), "x", String::new()).unwrap();
        }
        s.close(&a).unwrap();
        assert!(s.get(&b).is_some() && s.get(&c).is_some());
        let order: Vec<_> = s.documents().map(|d| d.uri().path().to_owned()).collect();
        assert_eq!(order, ["/b", "/c"]);
    }

    #[test]
    fn apply_edit_is_all_or_nothing() {
        let mut s = store();
        let (a, b) = (Uri::file("/a", false), Uri::file("/b", false));
        s.open(a.clone(), "x", "one\ntwo".into()).unwrap();
        s.open(b.clone(), "x", "abc".into()).unwrap();
        let r = |l, c1, c2| Range::new(Position::new(l, c1), Position::new(l, c2));

        let mut bad = WorkspaceEdit::new();
        bad.replace(a.clone(), r(0, 0, 3), "1");
        bad.replace(b.clone(), r(0, 0, 2), "x");
        bad.replace(b.clone(), r(0, 1, 3), "y");
        assert!(matches!(s.apply_edit(&bad), Err(StoreError::Edit(_))));
        assert_eq!(s.get(&a).unwrap().text(), "one\ntwo");

        let closed = Uri::file("/closed", false);
        let mut good = WorkspaceEdit::new();
        good.replace(a.clone(), r(0, 0, 3), "1");
        good.replace(a.clone(), r(1, 0, 3), "2");
        good.insert(closed.clone(), Position::new(0, 0), "x");
        good.delete_file(b.clone(), false, false);
        let applied = s.apply_edit(&good).unwrap();
        assert_eq!(s.get(&a).unwrap().text(), "1\n2");
        assert_eq!(applied.events.len(), 1);
        assert_eq!(applied.unopened[0].0, closed);
        assert_eq!(applied.file_operations.len(), 1);
    }

    #[test]
    fn apply_edit_matches_apply_edits_for_insertions_at_one_place() {
        let mut s = store();
        let a = Uri::file("/a", false);
        s.open(a.clone(), "x", "ab\ncd".into()).unwrap();
        let mut edit = WorkspaceEdit::new();
        edit.insert(a.clone(), Position::new(0, 1), "1");
        edit.insert(a.clone(), Position::new(0, 1), "2");
        edit.insert(a.clone(), Position::new(1, 2), "!");
        s.apply_edit(&edit).unwrap();
        assert_eq!(s.get(&a).unwrap().text(), "a12b\ncd!");
    }

    #[test]
    fn workspace_folders_match_whole_segments() {
        let mut s = store();
        s.set_folders(vec![
            (Uri::file("/work/app", false), "app".into()),
            (Uri::file("/work/app/sub", false), "sub".into()),
        ]);
        let f = |p: &str| {
            s.workspace_folder(&Uri::file(p, false))
                .map(|f| f.name.as_str())
        };
        assert_eq!(f("/work/app/src/a.rs"), Some("app"));
        assert_eq!(f("/work/app/sub/x"), Some("sub"));
        assert_eq!(f("/work/app2/a.rs"), None);
        assert_eq!(f("/work/app"), Some("app"));
        assert_eq!(
            s.as_relative_path(&Uri::file("/work/app/src/a.rs", false)),
            "src/a.rs"
        );
        assert_eq!(
            s.as_relative_path(&Uri::file("/other/x", false)),
            "/other/x"
        );
    }

    #[test]
    fn windows_folders_ignore_drive_and_name_case() {
        let mut s = DocumentStore::new(PathPolicy {
            case_sensitive: false,
        });
        s.set_folders(vec![(
            Uri::file("C:\\Users\\Ann\\Proj", true),
            "proj".into(),
        )]);
        let uri = Uri::file("c:\\users\\ann\\proj\\Src\\a.rs", true);
        assert!(s.workspace_folder(&uri).is_some());
        let unc = Uri::file("\\\\srv\\share\\p", true);
        s.set_folders(vec![(unc, "p".into())]);
        assert!(s
            .workspace_folder(&Uri::file("\\\\SRV\\share\\p\\x", true))
            .is_some());
        assert!(s
            .workspace_folder(&Uri::file("\\\\other\\share\\p\\x", true))
            .is_none());
    }
}
