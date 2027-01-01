//! Conversions between the workspace model and its wire form (M10).

use native_osscode_api::workspace::store::{AppliedChange, WorkspaceFolder};
use native_osscode_api::workspace::{DocumentEvent, Position, Range, TextEdit, Uri, WorkspaceEdit};
use native_osscode_protocol::{
    HostMessage, WireChange, WireDocumentEdits, WireFileOperation, WireFolder, WirePosition,
    WireRange, WireTextEdit, WireWorkspaceEdit,
};

fn wire_position(position: Position) -> WirePosition {
    WirePosition {
        line: position.line,
        character: position.character,
    }
}

fn wire_range(range: Range) -> WireRange {
    WireRange {
        start: wire_position(range.start),
        end: wire_position(range.end),
    }
}

fn position(wire: WirePosition) -> Position {
    Position::new(wire.line, wire.character)
}

fn range(wire: WireRange) -> Range {
    Range::new(position(wire.start), position(wire.end))
}

fn wire_change(change: &AppliedChange) -> WireChange {
    WireChange {
        range: wire_range(change.range),
        range_offset: change.range_offset,
        range_length: change.range_length,
        text: change.text.clone(),
    }
}

/// The message telling the runtime about `event`.
pub fn document_event_message(event: &DocumentEvent) -> HostMessage {
    match event {
        DocumentEvent::Open {
            uri,
            language_id,
            version,
            text,
        } => HostMessage::DocumentOpened {
            uri: uri.to_string(),
            language_id: language_id.clone(),
            version: *version,
            text: text.clone(),
        },
        DocumentEvent::Change {
            uri,
            version,
            changes,
        } => HostMessage::DocumentChanged {
            uri: uri.to_string(),
            version: *version,
            changes: changes.iter().map(wire_change).collect(),
        },
        DocumentEvent::Save { uri } => HostMessage::DocumentSaved {
            uri: uri.to_string(),
        },
        DocumentEvent::Close { uri } => HostMessage::DocumentClosed {
            uri: uri.to_string(),
        },
    }
}

/// The message telling the runtime the workspace folders.
pub fn folders_message(folders: &[WorkspaceFolder]) -> HostMessage {
    HostMessage::WorkspaceFolders {
        folders: folders
            .iter()
            .map(|folder| WireFolder {
                uri: folder.uri.to_string(),
                name: folder.name.clone(),
                index: folder.index,
            })
            .collect(),
    }
}

/// Reads an edit sent by a runtime. Anything malformed (a URI VS Code
/// would reject) fails the whole edit: it is applied entirely or not at
/// all.
pub fn workspace_edit(wire: &WireWorkspaceEdit) -> Result<WorkspaceEdit, String> {
    let uri = |text: &str| Uri::parse(text).map_err(|error| format!("{text:?}: {error}"));
    let mut edit = WorkspaceEdit::new();
    for WireDocumentEdits { uri: target, edits } in &wire.text_edits {
        let target = uri(target)?;
        for WireTextEdit { range: r, new_text } in edits {
            edit.add(
                target.clone(),
                TextEdit::replace(range(*r), new_text.clone()),
            );
        }
    }
    for operation in &wire.file_operations {
        match operation {
            WireFileOperation::Create {
                uri: target,
                overwrite,
                ignore_if_exists,
                contents,
            } => match contents {
                Some(contents) => edit.create_file_with(
                    uri(target)?,
                    contents.clone(),
                    *overwrite,
                    *ignore_if_exists,
                ),
                None => edit.create_file(uri(target)?, *overwrite, *ignore_if_exists),
            },
            WireFileOperation::Delete {
                uri: target,
                recursive,
                ignore_if_not_exists,
            } => edit.delete_file(uri(target)?, *recursive, *ignore_if_not_exists),
            WireFileOperation::Rename {
                old_uri,
                new_uri,
                overwrite,
                ignore_if_exists,
            } => edit.rename_file(uri(old_uri)?, uri(new_uri)?, *overwrite, *ignore_if_exists),
        }
    }
    Ok(edit)
}
