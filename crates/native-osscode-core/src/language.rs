//! `vscode.languages` in the host (M11): the registry of providers an
//! extension registered, and the conversions between their wire answers
//! and editor-side types.

use native_osscode_api::languages::DocumentFilter;
use native_osscode_api::workspace::language::{
    CodeAction, Command, CompletionItem, Diagnostic, DiagnosticSeverity, DiagnosticTag, Hover,
    Location, MarkupContent, ProviderKind,
};
use native_osscode_api::workspace::{Position, Range, TextDocument, TextEdit, Uri};
use native_osscode_protocol::{
    WireCodeAction, WireCompletionItem, WireDiagnostic, WireHover, WireLocation, WireMarkup,
    WirePosition, WireProviderKind, WireRange, WireSelector, WireTextEdit,
};
use std::sync::{Mutex, MutexGuard};

struct Provider {
    id: u64,
    kind: ProviderKind,
    selector: Vec<DocumentFilter>,
    trigger_characters: Vec<String>,
}

/// The providers the extension has registered and not yet disposed.
#[derive(Default)]
pub(crate) struct Providers(Mutex<Vec<Provider>>);

impl Providers {
    fn list(&self) -> MutexGuard<'_, Vec<Provider>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn register(
        &self,
        id: u64,
        kind: WireProviderKind,
        selector: &[WireSelector],
        trigger_characters: Vec<String>,
    ) {
        let kind = match kind {
            WireProviderKind::Completion => ProviderKind::Completion,
            WireProviderKind::Hover => ProviderKind::Hover,
            WireProviderKind::Definition => ProviderKind::Definition,
            WireProviderKind::Formatting => ProviderKind::Formatting,
            WireProviderKind::RangeFormatting => ProviderKind::RangeFormatting,
            WireProviderKind::CodeActions => ProviderKind::CodeActions,
        };
        let selector = selector
            .iter()
            .map(|filter| DocumentFilter {
                language: filter.language.clone(),
                scheme: filter.scheme.clone(),
                pattern: filter.pattern.clone(),
            })
            .collect();
        let mut providers = self.list();
        providers.retain(|provider| provider.id != id);
        providers.push(Provider {
            id,
            kind,
            selector,
            trigger_characters,
        });
    }

    pub(crate) fn unregister(&self, id: u64) {
        self.list().retain(|provider| provider.id != id);
    }

    /// Ids of the providers of `kind` selecting `document`, in
    /// registration order.
    pub(crate) fn matching(&self, kind: ProviderKind, document: &TextDocument) -> Vec<u64> {
        let uri = document.uri();
        self.list()
            .iter()
            .filter(|provider| {
                provider.kind == kind
                    && native_osscode_api::languages::selector_matches(
                        &provider.selector,
                        document.language_id(),
                        uri.scheme(),
                        uri.path(),
                    )
            })
            .map(|provider| provider.id)
            .collect()
    }

    /// Characters that should trigger completion in `document`.
    pub(crate) fn trigger_characters(&self, document: &TextDocument) -> Vec<String> {
        let uri = document.uri();
        let mut characters: Vec<String> = self
            .list()
            .iter()
            .filter(|provider| {
                provider.kind == ProviderKind::Completion
                    && native_osscode_api::languages::selector_matches(
                        &provider.selector,
                        document.language_id(),
                        uri.scheme(),
                        uri.path(),
                    )
            })
            .flat_map(|provider| provider.trigger_characters.clone())
            .collect();
        characters.sort();
        characters.dedup();
        characters
    }
}

pub(crate) fn wire_position(position: Position) -> WirePosition {
    WirePosition {
        line: position.line,
        character: position.character,
    }
}

pub(crate) fn wire_range(range: Range) -> WireRange {
    WireRange {
        start: wire_position(range.start),
        end: wire_position(range.end),
    }
}

fn range(wire: WireRange) -> Range {
    Range::new(
        Position::new(wire.start.line, wire.start.character),
        Position::new(wire.end.line, wire.end.character),
    )
}

pub(crate) fn diagnostic(wire: &WireDiagnostic) -> Diagnostic {
    Diagnostic {
        range: range(wire.range),
        message: wire.message.clone(),
        // An unknown number is read as the default, an error: better shown
        // too loudly than lost.
        severity: DiagnosticSeverity::from_number(wire.severity).unwrap_or_default(),
        source: wire.source.clone(),
        code: wire.code.clone(),
        tags: wire
            .tags
            .iter()
            .filter_map(|tag| DiagnosticTag::from_number(*tag))
            .collect(),
    }
}

fn markup(wire: &WireMarkup) -> MarkupContent {
    MarkupContent {
        value: wire.value.clone(),
        markdown: wire.markdown,
    }
}

pub(crate) fn text_edit(wire: &WireTextEdit) -> TextEdit {
    TextEdit::replace(range(wire.range), wire.new_text.clone())
}

pub(crate) fn completion_item(wire: &WireCompletionItem) -> CompletionItem {
    CompletionItem {
        label: wire.label.clone(),
        kind: wire.kind,
        detail: wire.detail.clone(),
        documentation: wire.documentation.as_ref().map(markup),
        insert_text: wire.insert_text.clone(),
        filter_text: wire.filter_text.clone(),
        sort_text: wire.sort_text.clone(),
        text_edit: wire.text_edit.as_ref().map(text_edit),
    }
}

pub(crate) fn hover(wire: &WireHover) -> Hover {
    Hover {
        contents: wire.contents.iter().map(markup).collect(),
        range: wire.range.map(range),
    }
}

/// A location whose URI VS Code would reject is dropped: one bad entry
/// must not hide the others.
pub(crate) fn location(wire: &WireLocation) -> Option<Location> {
    Some(Location {
        uri: Uri::parse(&wire.uri).ok()?,
        range: range(wire.range),
    })
}

/// A code action whose edit names a URI VS Code would reject is dropped.
pub(crate) fn code_action(wire: &WireCodeAction) -> Option<CodeAction> {
    let edit = match &wire.edit {
        Some(edit) => Some(crate::workspace::workspace_edit(edit).ok()?),
        None => None,
    };
    Some(CodeAction {
        title: wire.title.clone(),
        kind: wire.kind.clone(),
        edit,
        command: wire.command.as_ref().map(|command| Command {
            command: command.command.clone(),
            title: command.title.clone(),
            arguments: command.arguments.clone(),
        }),
        is_preferred: wire.is_preferred,
    })
}
