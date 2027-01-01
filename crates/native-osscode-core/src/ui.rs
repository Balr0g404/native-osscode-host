//! Conversions between what extensions ask of the person and the desktop
//! (quick picks, dialogs, links), tabs and file operations, and their wire
//! form.

use crate::language::wire_position;
use native_osscode_api::workspace::{Position, Range, Selection, Uri};
use native_osscode_api::{
    Answer, Ask, DialogFilter, FileChange, FileOperationKind, MessageSeverity, QuickPickItem,
    SelectionChangeKind, Tab, TabGroup,
};
use native_osscode_protocol::{
    HostMessage, WireAnswer, WireAsk, WireDialogFilter, WireFileChange, WireFileOperationKind,
    WireMessageSeverity, WireSelection, WireSelectionChangeKind, WireTab, WireTabGroup,
};

/// Most cursors a message tells of: what fits in one (VS Code stops at 10,000).
const MAX_SELECTIONS: usize = 8_000;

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
        WireAsk::Select {
            uri: target,
            selections,
        } => Ask::Select {
            uri: uri(target)?,
            selections: selections
                .iter()
                .map(|selection| {
                    Selection::new(
                        Position::new(selection.anchor.line, selection.anchor.character),
                        Position::new(selection.active.line, selection.active.character),
                    )
                })
                .collect(),
        },
        WireAsk::OpenExternal { uri: target } => Ask::OpenExternal { uri: uri(target)? },
        WireAsk::InputBox {
            title,
            prompt,
            value,
            placeholder,
            password,
            validation_message,
        } => Ask::InputBox {
            title: title.clone(),
            prompt: prompt.clone(),
            value: value.clone(),
            placeholder: placeholder.clone(),
            password: *password,
            validation_message: validation_message.clone(),
        },
        WireAsk::Message {
            severity,
            message,
            detail,
            modal,
            items,
        } => Ask::Message {
            severity: match severity {
                WireMessageSeverity::Information => MessageSeverity::Information,
                WireMessageSeverity::Warning => MessageSeverity::Warning,
                WireMessageSeverity::Error => MessageSeverity::Error,
            },
            message: message.clone(),
            detail: detail.clone(),
            modal: *modal,
            items: items.clone(),
        },
        WireAsk::ClipboardRead => Ask::ClipboardRead,
        WireAsk::ClipboardWrite { text } => Ask::ClipboardWrite { text: text.clone() },
        WireAsk::SaveDocuments {
            uri: target,
            include_untitled,
        } => Ask::SaveDocuments {
            uri: optional_uri(target)?,
            include_untitled: *include_untitled,
        },
        WireAsk::SaveDocumentAs { uri: target } => Ask::SaveDocumentAs { uri: uri(target)? },
        WireAsk::UpdateWorkspaceFolders {
            start,
            delete_count,
            add,
        } => Ask::UpdateWorkspaceFolders {
            start: *start,
            delete_count: *delete_count,
            add: add
                .iter()
                .map(|folder| Ok((uri(&folder.uri)?, folder.name.clone())))
                .collect::<Result<_, String>>()?,
        },
        WireAsk::SetLanguage {
            uri: target,
            language_id,
        } => Ask::SetLanguage {
            uri: uri(target)?,
            language_id: language_id.clone(),
        },
        WireAsk::ExecuteCommand { command, arguments } => Ask::ExecuteCommand {
            command: command.clone(),
            arguments: arguments.clone(),
        },
        WireAsk::Commands => Ask::Commands,
        WireAsk::StartDebugging {
            configuration,
            folder,
            parent,
            no_debug,
        } => Ask::StartDebugging {
            configuration: configuration.clone(),
            folder: folder.as_deref().map(uri).transpose()?,
            parent: parent.clone(),
            no_debug: *no_debug,
        },
    })
}

/// The notification of an editor's cursors. Those past [`MAX_SELECTIONS`]
/// are left out.
pub(crate) fn selections_message(
    uri: &Uri,
    selections: &[Selection],
    kind: Option<SelectionChangeKind>,
) -> HostMessage {
    HostMessage::Selections {
        uri: uri.to_string(),
        selections: selections
            .iter()
            .take(MAX_SELECTIONS)
            .map(|selection| WireSelection {
                anchor: wire_position(selection.anchor),
                active: wire_position(selection.active),
            })
            .collect(),
        kind: kind.map(|kind| match kind {
            SelectionChangeKind::Keyboard => WireSelectionChangeKind::Keyboard,
            SelectionChangeKind::Mouse => WireSelectionChangeKind::Mouse,
            SelectionChangeKind::Command => WireSelectionChangeKind::Command,
        }),
    }
}

/// Most commands told: their ids fit in one message.
const MAX_COMMANDS: usize = 10_000;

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
        (Ask::Message { items, .. }, Answer::Choices(indices)) => WireAnswer::Choices {
            // At most one item, and only one that was offered.
            indices: indices
                .iter()
                .copied()
                .filter(|index| *index < items.len())
                .take(1)
                .collect(),
        },
        (
            Ask::OpenDialog { .. } | Ask::SaveDialog { .. } | Ask::SaveDocumentAs { .. },
            Answer::Uris(uris),
        ) => WireAnswer::Uris {
            uris: uris.iter().map(Uri::to_string).collect(),
        },
        (
            Ask::ShowDocument { .. }
            | Ask::Select { .. }
            | Ask::OpenExternal { .. }
            | Ask::ClipboardWrite { .. }
            | Ask::SaveDocuments { .. }
            | Ask::UpdateWorkspaceFolders { .. }
            | Ask::StartDebugging { .. }
            | Ask::SetLanguage { .. },
            Answer::Done(done),
        ) => WireAnswer::Done { done: *done },
        (
            Ask::InputBox { .. } | Ask::ClipboardRead | Ask::ExecuteCommand { .. },
            Answer::Text(text),
        ) => WireAnswer::Text { text: text.clone() },
        (Ask::Commands, Answer::Commands(commands)) => WireAnswer::Commands {
            commands: commands.iter().take(MAX_COMMANDS).cloned().collect(),
        },
        (Ask::ExecuteCommand { .. }, Answer::Failed(message)) => WireAnswer::Failed {
            message: message.clone(),
        },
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
        Answer::Text(text) => WireAnswer::Text { text },
        Answer::Commands(commands) => WireAnswer::Commands { commands },
        Answer::Failed(message) => WireAnswer::Failed { message },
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
