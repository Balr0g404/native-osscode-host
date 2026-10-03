//! Conversions between what extensions ask of the person and the desktop
//! (quick picks, dialogs, links), tabs and file operations, and their wire
//! form.

use native_osscode_api::workspace::{Position, Range, Uri};
use native_osscode_api::{
    Answer, Ask, DialogFilter, FileChange, FileOperationKind, QuickPickItem, Tab, TabGroup,
};
use native_osscode_protocol::{
    WireAnswer, WireAsk, WireDialogFilter, WireFileChange, WireFileOperationKind,
    WireTab, WireTabGroup,
};

fn uri(text: &str) -> Result<Uri, String> {
    Uri::parse(text).map_err(|error| format!("{text:?}: {error}"))
}

fn optional_uri(text: &Option<String>) -> Result<Option<Uri>, String> {
    text.as_deref().map(uri).transpose()
}

fn filters(wire: &[WireDialogFilter]) -> Vec<DialogFilter> {
    wire.iter()
        .map(|filter| DialogFilter {
            name: filter.name.clone(),
            extensions: filter.extensions.clone(),
        })
        .collect()
}

/// Reads a question sent by a runtime. A URI VS Code would reject fails
/// the whole question.
pub(crate) fn ask(wire: &WireAsk) -> Result<Ask, String> {
    Ok(match wire {
        WireAsk::QuickPick {
            items,
            can_pick_many,
            title,
            placeholder,
        } => Ask::QuickPick {
            items: items
                .iter()
                .map(|item| QuickPickItem {
                    label: item.label.clone(),
                    description: item.description.clone(),
                    detail: item.detail.clone(),
                    picked: item.picked,
                    separator: item.separator,
                })
                .collect(),
            can_pick_many: *can_pick_many,
            title: title.clone(),
            placeholder: placeholder.clone(),
        },
        WireAsk::OpenDialog {
            can_select_files,
            can_select_folders,
            can_select_many,
            default_uri,
            title,
            open_label,
            filters: wire_filters,
        } => Ask::OpenDialog {
            can_select_files: *can_select_files,
            can_select_folders: *can_select_folders,
            can_select_many: *can_select_many,
            default_uri: optional_uri(default_uri)?,
            title: title.clone(),
            open_label: open_label.clone(),
            filters: filters(wire_filters),
        },
        WireAsk::SaveDialog {
            default_uri,
            title,
            save_label,
            filters: wire_filters,
        } => Ask::SaveDialog {
            default_uri: optional_uri(default_uri)?,
            title: title.clone(),
            save_label: save_label.clone(),
            filters: filters(wire_filters),
        },
        WireAsk::ShowDocument {
            uri: target,
            selection,
            preserve_focus,
            preview,
        } => Ask::ShowDocument {
            uri: uri(target)?,
            selection: selection.map(|range| {
                Range::new(
                    Position::new(range.start.line, range.start.character),
                    Position::new(range.end.line, range.end.character),
                )
            }),
            preserve_focus: *preserve_focus,
            preview: *preview,
        },
        WireAsk::OpenExternal { uri: target } => Ask::OpenExternal { uri: uri(target)? },
    })
}

/// The answer in wire form. An answer of the wrong shape for the question
/// is the dismissed answer: the extension then sees "nothing chosen".
pub(crate) fn wire_answer(question: &Ask, answer: &Answer) -> WireAnswer {
    match (question, answer) {
        (Ask::QuickPick { items, .. }, Answer::Choices(indices)) => WireAnswer::Choices {
            indices: indices
                .iter()
                .copied()
                .filter(|index| items.get(*index).is_some_and(|item| !item.separator))
                .collect(),
        },
        (Ask::OpenDialog { .. } | Ask::SaveDialog { .. }, Answer::Uris(uris)) => {
            WireAnswer::Uris {
                uris: uris.iter().map(Uri::to_string).collect(),
            }
        }
        (Ask::ShowDocument { .. } | Ask::OpenExternal { .. }, Answer::Done(done)) => {
            WireAnswer::Done { done: *done }
        }
        _ => wire_dismissed(question),
    }
}

fn wire_dismissed(question: &Ask) -> WireAnswer {
    match question.dismissed() {
        Answer::Choices(indices) => WireAnswer::Choices { indices },
        Answer::Uris(uris) => WireAnswer::Uris {
            uris: uris.iter().map(Uri::to_string).collect(),
        },
        Answer::Done(done) => WireAnswer::Done { done },
    }
}

pub(crate) fn wire_file_operation(kind: FileOperationKind) -> WireFileOperationKind {
    match kind {
        FileOperationKind::Create => WireFileOperationKind::Create,
        FileOperationKind::Delete => WireFileOperationKind::Delete,
        FileOperationKind::Rename => WireFileOperationKind::Rename,
    }
}

pub(crate) fn wire_files(files: &[FileChange]) -> Vec<WireFileChange> {
    files
        .iter()
        .map(|file| WireFileChange {
            old_uri: file.old_uri.as_ref().map(Uri::to_string),
            uri: file.uri.to_string(),
        })
        .collect()
}

pub(crate) fn wire_tab_groups(groups: &[TabGroup]) -> Vec<WireTabGroup> {
    groups
        .iter()
        .map(|group| WireTabGroup {
            active: group.active,
            tabs: group.tabs.iter().map(wire_tab).collect(),
        })
        .collect()
}

fn wire_tab(tab: &Tab) -> WireTab {
    WireTab {
        label: tab.label.clone(),
        uri: tab.uri.as_ref().map(Uri::to_string),
        active: tab.active,
        dirty: tab.dirty,
        pinned: tab.pinned,
        preview: tab.preview,
    }
}

