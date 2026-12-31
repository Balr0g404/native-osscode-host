//! `vscode.languages` in the host (M11): the registry of providers an
//! extension registered, and the conversions between their wire answers
//! and editor-side types.

use crate::HostError;
use native_osscode_api::languages::DocumentFilter;
use native_osscode_api::workspace::language::{
    CodeAction, Command, CompletionItem, Diagnostic, DiagnosticSeverity, DiagnosticTag, Hover,
    Location, MarkupContent, ProviderKind,
};
use native_osscode_api::workspace::{Position, Range, TextDocument, TextEdit, Uri};
use native_osscode_protocol::{
    WireCodeAction, WireCompletionItem, WireDiagnostic, WireHover, WireLocation, WireMarkup,
    WirePosition, WireProviderKind, WireProviderOptions, WireRange, WireSelector, WireTextEdit,
};
use std::sync::{Mutex, MutexGuard};

struct Provider {
    id: u64,
    kind: ProviderKind,
    selector: Vec<DocumentFilter>,
    trigger_characters: Vec<String>,
    options: WireProviderOptions,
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
        options: WireProviderOptions,
    ) {
        let kind = provider_kind(kind);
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
            options,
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

    /// Ids of every provider of `kind`, in registration order, whatever the
    /// document (workspace symbols have none).
    pub(crate) fn all(&self, kind: ProviderKind) -> Vec<u64> {
        self.list()
            .iter()
            .filter(|provider| provider.kind == kind)
            .map(|provider| provider.id)
            .collect()
    }

    /// The semantic tokens legend provider `id` registered with.
    pub(crate) fn legend_of(&self, id: u64) -> Option<native_osscode_protocol::WireSemanticLegend> {
        self.list()
            .iter()
            .find(|provider| provider.id == id)
            .and_then(|provider| provider.options.legend.clone())
    }

    /// What provider `id` offers, if it is registered.
    pub(crate) fn kind_of(&self, id: u64) -> Option<ProviderKind> {
        self.list()
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.kind)
    }

    /// Ids of the providers of `kind` whose selector admits a document of
    /// `uri`'s scheme (virtual documents have no language yet).
    pub(crate) fn matching_scheme(&self, kind: ProviderKind, uri: &Uri) -> Vec<u64> {
        self.list()
            .iter()
            .filter(|provider| {
                provider.kind == kind
                    && native_osscode_api::languages::selector_matches(
                        &provider.selector,
                        "",
                        uri.scheme(),
                        uri.path(),
                    )
            })
            .map(|provider| provider.id)
            .collect()
    }

    /// Whether provider `id` is registered and offers `kind`.
    pub(crate) fn is(&self, id: u64, kind: ProviderKind) -> bool {
        self.list()
            .iter()
            .any(|provider| provider.id == id && provider.kind == kind)
    }

    /// What the providers of `kind` selecting `document` declared:
    /// `(trigger_characters, options)` of each, in registration order.
    pub(crate) fn declared(
        &self,
        kind: ProviderKind,
        document: &TextDocument,
    ) -> Vec<(Vec<String>, WireProviderOptions)> {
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
            .map(|provider| {
                (
                    provider.trigger_characters.clone(),
                    provider.options.clone(),
                )
            })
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

/// Most providers one request asks beyond those registered when it began:
/// past it, an extension that keeps replacing its providers gets no answer
/// rather than an endless request.
pub(crate) const MAX_REPLACEMENTS: usize = 8;

/// The providers one request asks, one after the other. An extension may
/// dispose a provider and register another while the request is on its way
/// (Prettier does when the active editor changes): the runtime then no
/// longer knows the one asked. VS Code answers nothing in that case
/// (`_withAdapter` in extHostLanguageFeatures.ts); here the registry is read
/// again at each step, so that the replacement is asked instead and a
/// document formatted at that moment still is.
pub(crate) struct Asking<'a, F> {
    providers: &'a Providers,
    candidates: F,
    asked: Vec<u64>,
    limit: usize,
}

impl<'a, F: Fn(&Providers) -> Vec<u64>> Asking<'a, F> {
    /// `candidates` lists the providers the request is for.
    pub(crate) fn new(providers: &'a Providers, candidates: F) -> Self {
        let limit = candidates(providers).len() + MAX_REPLACEMENTS;
        Self {
            providers,
            candidates,
            asked: Vec::new(),
            limit,
        }
    }

    /// The next provider to ask: the first registered one not asked yet.
    pub(crate) fn next(&mut self) -> Option<u64> {
        if self.asked.len() >= self.limit {
            return None;
        }
        let id = (self.candidates)(self.providers)
            .into_iter()
            .find(|id| !self.asked.contains(id))?;
        self.asked.push(id);
        Some(id)
    }

    /// Whether `error` only says that provider `id` was disposed before the
    /// request reached it. The runtime's messages are handled in order: when
    /// its error is known, so is the provider's removal.
    pub(crate) fn is_gone(&self, id: u64, error: &HostError) -> bool {
        matches!(error, HostError::Runtime(_)) && self.providers.kind_of(id).is_none()
    }
}

fn provider_kind(kind: WireProviderKind) -> ProviderKind {
    match kind {
        WireProviderKind::Completion => ProviderKind::Completion,
        WireProviderKind::Hover => ProviderKind::Hover,
        WireProviderKind::Definition => ProviderKind::Definition,
        WireProviderKind::Formatting => ProviderKind::Formatting,
        WireProviderKind::RangeFormatting => ProviderKind::RangeFormatting,
        WireProviderKind::CodeActions => ProviderKind::CodeActions,
        WireProviderKind::Declaration => ProviderKind::Declaration,
        WireProviderKind::Implementation => ProviderKind::Implementation,
        WireProviderKind::TypeDefinition => ProviderKind::TypeDefinition,
        WireProviderKind::References => ProviderKind::References,
        WireProviderKind::DocumentHighlight => ProviderKind::DocumentHighlight,
        WireProviderKind::DocumentSymbol => ProviderKind::DocumentSymbol,
        WireProviderKind::WorkspaceSymbol => ProviderKind::WorkspaceSymbol,
        WireProviderKind::FoldingRange => ProviderKind::FoldingRange,
        WireProviderKind::SelectionRange => ProviderKind::SelectionRange,
        WireProviderKind::DocumentLink => ProviderKind::DocumentLink,
        WireProviderKind::Rename => ProviderKind::Rename,
        WireProviderKind::SignatureHelp => ProviderKind::SignatureHelp,
        WireProviderKind::OnTypeFormatting => ProviderKind::OnTypeFormatting,
        WireProviderKind::CodeLens => ProviderKind::CodeLens,
        WireProviderKind::InlayHints => ProviderKind::InlayHints,
        WireProviderKind::InlineCompletion => ProviderKind::InlineCompletion,
        WireProviderKind::InlineValues => ProviderKind::InlineValues,
        WireProviderKind::LinkedEditingRange => ProviderKind::LinkedEditingRange,
        WireProviderKind::Color => ProviderKind::Color,
        WireProviderKind::SemanticTokens => ProviderKind::SemanticTokens,
        WireProviderKind::SemanticTokensRange => ProviderKind::SemanticTokensRange,
        WireProviderKind::CallHierarchy => ProviderKind::CallHierarchy,
        WireProviderKind::TypeHierarchy => ProviderKind::TypeHierarchy,
        WireProviderKind::TextContent => ProviderKind::TextContent,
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

pub(crate) fn range(wire: WireRange) -> Range {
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

pub(crate) fn markup(wire: &WireMarkup) -> MarkupContent {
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
        insert_text_is_snippet: wire.insert_snippet,
        filter_text: wire.filter_text.clone(),
        sort_text: wire.sort_text.clone(),
        text_edit: wire.text_edit.as_ref().map(text_edit),
        additional_text_edits: wire.additional_edits.iter().map(text_edit).collect(),
        resolve: None,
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
