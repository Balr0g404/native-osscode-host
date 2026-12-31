//! The language features beyond completion, hover, definition and
//! formatting (M13): references, symbols, folding, selection ranges, links,
//! rename, signature help, on-type formatting, code lenses, inlay hints,
//! inline completions and values, linked editing, colors, semantic tokens
//! and the call and type hierarchies. Every one is a [`HostMessage::Provide`]
//! answered by a [`RuntimeMessage::Provided`]; the conversions below read
//! the answers, which come from an extension and are not trusted: an entry
//! with a URI VS Code would reject is dropped, never the whole answer.

use crate::language::Asking;
use crate::language::{self, range};
use crate::workspace;
use crate::{ExtensionHost, HostError, ProviderAnswers};
use native_osscode_api::workspace::features::{
    CodeLens, Color, ColorInformation, ColorPresentation, DocumentHighlight, DocumentLink,
    DocumentSymbol, FoldingRange, FoldingRangeKind, HierarchyItem, HighlightKind, IncomingCall,
    InlayHint, InlayHintKind, InlineCompletion, InlineValue, InlineValueContext,
    LinkedEditingRanges, OutgoingCall, ParameterInformation, ParameterLabel, PrepareRename,
    SemanticTokens, SemanticTokensLegend, SignatureHelp, SignatureInformation, WorkspaceSymbol,
};
use native_osscode_api::workspace::language::{Command, FormattingOptions, Location, ProviderKind};
use native_osscode_api::workspace::{Position, Range, TextDocument, TextEdit, Uri, WorkspaceEdit};
use native_osscode_protocol::{
    HostMessage, RuntimeMessage, WireColor, WireCommand, WireDocumentSymbol, WireFeatureRequest,
    WireFeatureResult, WireHierarchyItem, WireSignature,
};

fn command(wire: &WireCommand) -> Command {
    Command {
        command: wire.command.clone(),
        title: wire.title.clone(),
        arguments: wire.arguments.clone(),
    }
}

fn symbol(wire: &WireDocumentSymbol) -> DocumentSymbol {
    DocumentSymbol {
        name: wire.name.clone(),
        detail: wire.detail.clone(),
        kind: wire.kind,
        tags: wire.tags.clone(),
        range: range(wire.range),
        selection_range: range(wire.selection_range),
        children: wire.children.iter().map(symbol).collect(),
    }
}

fn signature(wire: &WireSignature) -> SignatureInformation {
    SignatureInformation {
        label: wire.label.clone(),
        documentation: wire.documentation.as_ref().map(language::markup),
        parameters: wire
            .parameters
            .iter()
            .map(|parameter| ParameterInformation {
                label: match &parameter.label {
                    native_osscode_protocol::WireParameterLabel::Text(text) => {
                        ParameterLabel::Text(text.clone())
                    }
                    native_osscode_protocol::WireParameterLabel::Offsets([start, end]) => {
                        ParameterLabel::Offsets(*start, *end)
                    }
                },
                documentation: parameter.documentation.as_ref().map(language::markup),
            })
            .collect(),
        active_parameter: wire.active_parameter,
    }
}

fn hierarchy_item(provider_id: u64, wire: &WireHierarchyItem) -> Option<HierarchyItem> {
    Some(HierarchyItem {
        provider_id,
        handle: wire.handle,
        name: wire.name.clone(),
        kind: wire.kind,
        tags: wire.tags.clone(),
        detail: wire.detail.clone(),
        uri: Uri::parse(&wire.uri).ok()?,
        range: range(wire.range),
        selection_range: range(wire.selection_range),
    })
}

fn wire_hierarchy_item(item: &HierarchyItem) -> WireHierarchyItem {
    WireHierarchyItem {
        handle: item.handle,
        name: item.name.clone(),
        kind: item.kind,
        tags: item.tags.clone(),
        detail: item.detail.clone(),
        uri: item.uri.to_string(),
        range: language::wire_range(item.range),
        selection_range: language::wire_range(item.selection_range),
    }
}

fn wire_color(color: Color) -> WireColor {
    WireColor {
        red: color.red,
        green: color.green,
        blue: color.blue,
        alpha: color.alpha,
    }
}

fn color(wire: &WireColor) -> Color {
    Color {
        red: wire.red,
        green: wire.green,
        blue: wire.blue,
        alpha: wire.alpha,
    }
}

/// An answer that says "nothing here": the next provider is asked.
fn is_nothing(result: &WireFeatureResult) -> bool {
    match result {
        WireFeatureResult::PrepareRename { rename } => rename.is_none(),
        WireFeatureResult::Rename { edit } => edit.is_none(),
        WireFeatureResult::SignatureHelp { help } => {
            help.as_ref().is_none_or(|help| help.signatures.is_empty())
        }
        WireFeatureResult::LinkedEditingRanges { ranges } => {
            ranges.as_ref().is_none_or(|found| found.ranges.is_empty())
        }
        WireFeatureResult::SemanticTokens { tokens } => tokens.is_none(),
        WireFeatureResult::ColorPresentations { presentations } => presentations.is_empty(),
        _ => false,
    }
}

impl ExtensionHost {
    /// Asks provider `provider_id` for one feature.
    async fn feature(
        &self,
        provider_id: u64,
        uri: Option<String>,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<WireFeatureResult, HostError> {
        match self
            .request_message(waiting_for, |id| HostMessage::Provide {
                id,
                provider_id,
                uri,
                request,
            })
            .await?
        {
            RuntimeMessage::Provided { result, .. } => Ok(result),
            _ => Err(HostError::Runtime(format!(
                "unexpected answer to {waiting_for}"
            ))),
        }
    }

    /// Asks every provider of `kind` that selects `document` (all of them
    /// when `document` is `None`), handing each answer to `collect`. A
    /// provider that fails is skipped; the call fails only when every
    /// provider did.
    async fn feature_all(
        &self,
        kind: ProviderKind,
        document: Option<&TextDocument>,
        request: WireFeatureRequest,
        waiting_for: &'static str,
        mut collect: impl FnMut(u64, WireFeatureResult),
    ) -> Result<(), HostError> {
        let uri = document.map(|document| document.uri().to_string());
        let mut asking = Asking::new(&self.shared.providers, |providers| match document {
            Some(document) => providers.matching(kind, document),
            None => providers.all(kind),
        });
        let mut outcome = ProviderAnswers::new();
        while let Some(provider_id) = asking.next() {
            let reply = self
                .feature(provider_id, uri.clone(), request.clone(), waiting_for)
                .await;
            if matches!(&reply, Err(error) if asking.is_gone(provider_id, error)) {
                continue;
            }
            outcome.record(
                reply.map(|result| RuntimeMessage::Provided {
                    id: crate::RequestId(0),
                    result,
                }),
                |reply| {
                    if let RuntimeMessage::Provided { result, .. } = reply {
                        collect(provider_id, result);
                    }
                },
            );
        }
        outcome.finish(())
    }

    /// The first provider of `kind` for `document` that answers with
    /// something, as VS Code does for features that do not combine: a
    /// provider that answers nothing (or fails) is passed over. When none
    /// has anything, the first empty answer, or `None` when none answered.
    async fn feature_first(
        &self,
        kind: ProviderKind,
        document: &TextDocument,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<Option<(u64, WireFeatureResult)>, HostError> {
        let uri = document.uri().to_string();
        let mut first_error = None;
        let mut first_empty = None;
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching(kind, document)
        });
        while let Some(provider_id) = asking.next() {
            match self
                .feature(provider_id, Some(uri.clone()), request.clone(), waiting_for)
                .await
            {
                Ok(result) if is_nothing(&result) => {
                    first_empty.get_or_insert((provider_id, result));
                }
                Ok(result) => return Ok(Some((provider_id, result))),
                Err(error) if asking.is_gone(provider_id, &error) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        match (first_empty, first_error) {
            (Some(empty), _) => Ok(Some(empty)),
            (None, Some(error)) => Err(error),
            (None, None) => Ok(None),
        }
    }

    async fn locations(
        &self,
        kind: ProviderKind,
        document: &TextDocument,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<Vec<Location>, HostError> {
        let mut found = Vec::new();
        self.feature_all(kind, Some(document), request, waiting_for, |_, result| {
            if let WireFeatureResult::Locations { locations } = result {
                found.extend(locations.iter().filter_map(language::location));
            }
        })
        .await?;
        Ok(found)
    }

    /// `DeclarationProvider`s.
    pub async fn provide_declaration(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<Location>, HostError> {
        let position = language::wire_position(position);
        self.locations(
            ProviderKind::Declaration,
            document,
            WireFeatureRequest::Declaration { position },
            "declaration",
        )
        .await
    }

    /// `ImplementationProvider`s.
    pub async fn provide_implementation(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<Location>, HostError> {
        let position = language::wire_position(position);
        self.locations(
            ProviderKind::Implementation,
            document,
            WireFeatureRequest::Implementation { position },
            "implementation",
        )
        .await
    }

    /// `TypeDefinitionProvider`s.
    pub async fn provide_type_definition(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<Location>, HostError> {
        let position = language::wire_position(position);
        self.locations(
            ProviderKind::TypeDefinition,
            document,
            WireFeatureRequest::TypeDefinition { position },
            "type definition",
        )
        .await
    }

    /// `ReferenceProvider`s.
    pub async fn provide_references(
        &self,
        document: &TextDocument,
        position: Position,
        include_declaration: bool,
    ) -> Result<Vec<Location>, HostError> {
        let position = language::wire_position(position);
        self.locations(
            ProviderKind::References,
            document,
            WireFeatureRequest::References {
                position,
                include_declaration,
            },
            "references",
        )
        .await
    }

    /// `DocumentHighlightProvider`s.
    pub async fn provide_document_highlights(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<DocumentHighlight>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::DocumentHighlight,
            Some(document),
            WireFeatureRequest::DocumentHighlights {
                position: language::wire_position(position),
            },
            "document highlights",
            |_, result| {
                if let WireFeatureResult::DocumentHighlights { highlights } = result {
                    found.extend(highlights.iter().map(|highlight| DocumentHighlight {
                        range: range(highlight.range),
                        kind: HighlightKind::from_number(highlight.kind),
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `DocumentSymbolProvider`s: every provider's symbols.
    pub async fn provide_document_symbols(
        &self,
        document: &TextDocument,
    ) -> Result<Vec<DocumentSymbol>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::DocumentSymbol,
            Some(document),
            WireFeatureRequest::DocumentSymbols,
            "document symbols",
            |_, result| {
                if let WireFeatureResult::DocumentSymbols { symbols } = result {
                    found.extend(symbols.iter().map(symbol));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `WorkspaceSymbolProvider`s: asks all of them for `query`.
    pub async fn provide_workspace_symbols(
        &self,
        query: &str,
    ) -> Result<Vec<WorkspaceSymbol>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::WorkspaceSymbol,
            None,
            WireFeatureRequest::WorkspaceSymbols {
                query: query.to_owned(),
            },
            "workspace symbols",
            |_, result| {
                if let WireFeatureResult::WorkspaceSymbols { symbols } = result {
                    found.extend(symbols.iter().filter_map(|symbol| {
                        Some(WorkspaceSymbol {
                            name: symbol.name.clone(),
                            kind: symbol.kind,
                            tags: symbol.tags.clone(),
                            container_name: symbol.container_name.clone(),
                            location: language::location(&symbol.location)?,
                        })
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `FoldingRangeProvider`s. An inverted range is dropped.
    pub async fn provide_folding_ranges(
        &self,
        document: &TextDocument,
    ) -> Result<Vec<FoldingRange>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::FoldingRange,
            Some(document),
            WireFeatureRequest::FoldingRanges,
            "folding ranges",
            |_, result| {
                if let WireFeatureResult::FoldingRanges { ranges } = result {
                    found.extend(ranges.iter().filter(|r| r.start <= r.end).map(|r| {
                        FoldingRange {
                            start_line: r.start,
                            end_line: r.end,
                            kind: match r.kind {
                                Some(1) => Some(FoldingRangeKind::Comment),
                                Some(2) => Some(FoldingRangeKind::Imports),
                                Some(3) => Some(FoldingRangeKind::Region),
                                _ => None,
                            },
                        }
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `SelectionRangeProvider`s: for each position, the ranges around it,
    /// innermost first — from the first provider that has some for it.
    pub async fn provide_selection_ranges(
        &self,
        document: &TextDocument,
        positions: &[Position],
    ) -> Result<Vec<Vec<Range>>, HostError> {
        let request = WireFeatureRequest::SelectionRanges {
            positions: positions
                .iter()
                .copied()
                .map(language::wire_position)
                .collect(),
        };
        let mut chains: Vec<Vec<Range>> = vec![Vec::new(); positions.len()];
        self.feature_all(
            ProviderKind::SelectionRange,
            Some(document),
            request,
            "selection ranges",
            |_, result| {
                if let WireFeatureResult::SelectionRanges { chains: found } = result {
                    for (chain, found) in chains.iter_mut().zip(found) {
                        if chain.is_empty() {
                            *chain = found.into_iter().map(range).collect();
                        }
                    }
                }
            },
        )
        .await?;
        Ok(chains)
    }

    /// `DocumentLinkProvider`s. A link target VS Code would reject is left
    /// out of its link.
    pub async fn provide_document_links(
        &self,
        document: &TextDocument,
    ) -> Result<Vec<DocumentLink>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::DocumentLink,
            Some(document),
            WireFeatureRequest::DocumentLinks,
            "document links",
            |_, result| {
                if let WireFeatureResult::DocumentLinks { links } = result {
                    found.extend(links.iter().map(|link| DocumentLink {
                        range: range(link.range),
                        target: link.target.as_deref().and_then(|t| Uri::parse(t).ok()),
                        tooltip: link.tooltip.clone(),
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// Whether a rename provider for `document` can say what is renamable
    /// (`prepareRename`): ask [`ExtensionHost::prepare_rename`] only then.
    pub fn supports_prepare_rename(&self, document: &TextDocument) -> bool {
        self.shared
            .providers
            .declared(ProviderKind::Rename, document)
            .iter()
            .any(|(_, options)| options.prepare_rename)
    }

    /// `RenameProvider.prepareRename`: what is renamable at `position`, or
    /// `None` when nothing is (or no provider can say).
    pub async fn prepare_rename(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Option<PrepareRename>, HostError> {
        let request = WireFeatureRequest::PrepareRename {
            position: language::wire_position(position),
        };
        Ok(
            match self
                .feature_first(ProviderKind::Rename, document, request, "prepare rename")
                .await?
            {
                Some((
                    _,
                    WireFeatureResult::PrepareRename {
                        rename: Some(rename),
                    },
                )) => Some(PrepareRename {
                    range: range(rename.range),
                    placeholder: rename.placeholder,
                }),
                _ => None,
            },
        )
    }

    /// `RenameProvider.provideRenameEdits`: the edits renaming the symbol at
    /// `position` to `new_name`, or `None` when the provider declined.
    pub async fn provide_rename(
        &self,
        document: &TextDocument,
        position: Position,
        new_name: &str,
    ) -> Result<Option<WorkspaceEdit>, HostError> {
        let request = WireFeatureRequest::Rename {
            position: language::wire_position(position),
            new_name: new_name.to_owned(),
        };
        match self
            .feature_first(ProviderKind::Rename, document, request, "rename")
            .await?
        {
            Some((_, WireFeatureResult::Rename { edit: Some(edit) })) => {
                workspace::workspace_edit(&edit)
                    .map(Some)
                    .map_err(|error| HostError::Runtime(format!("invalid rename edit: {error}")))
            }
            _ => Ok(None),
        }
    }

    /// The characters that trigger signature help in `document`, and those
    /// that re-trigger it while it is shown.
    pub fn signature_help_triggers(&self, document: &TextDocument) -> (Vec<String>, Vec<String>) {
        let (mut trigger, mut retrigger) = (Vec::new(), Vec::new());
        for (triggers, options) in self
            .shared
            .providers
            .declared(ProviderKind::SignatureHelp, document)
        {
            trigger.extend(triggers);
            retrigger.extend(options.retrigger_characters);
        }
        trigger.sort();
        trigger.dedup();
        retrigger.sort();
        retrigger.dedup();
        (trigger, retrigger)
    }

    /// `SignatureHelpProvider`: the first provider that has help to give.
    pub async fn provide_signature_help(
        &self,
        document: &TextDocument,
        position: Position,
        trigger_character: Option<&str>,
        is_retrigger: bool,
    ) -> Result<Option<SignatureHelp>, HostError> {
        let request = WireFeatureRequest::SignatureHelp {
            position: language::wire_position(position),
            trigger_character: trigger_character.map(str::to_owned),
            is_retrigger,
        };
        Ok(
            match self
                .feature_first(
                    ProviderKind::SignatureHelp,
                    document,
                    request,
                    "signature help",
                )
                .await?
            {
                Some((_, WireFeatureResult::SignatureHelp { help: Some(help) })) => {
                    Some(SignatureHelp {
                        signatures: help.signatures.iter().map(signature).collect(),
                        active_signature: help.active_signature,
                        active_parameter: help.active_parameter,
                    })
                }
                _ => None,
            },
        )
    }

    /// The characters that trigger on-type formatting in `document`.
    pub fn on_type_formatting_triggers(&self, document: &TextDocument) -> Vec<String> {
        let mut characters: Vec<String> = self
            .shared
            .providers
            .declared(ProviderKind::OnTypeFormatting, document)
            .into_iter()
            .flat_map(|(triggers, options)| {
                triggers.into_iter().chain(options.more_trigger_characters)
            })
            .collect();
        characters.sort();
        characters.dedup();
        characters
    }

    /// `OnTypeFormattingEditProvider`: the edits after `character` was
    /// typed at `position`; `None` when no provider is registered.
    pub async fn provide_on_type_formatting(
        &self,
        document: &TextDocument,
        position: Position,
        character: &str,
        options: FormattingOptions,
    ) -> Result<Option<Vec<TextEdit>>, HostError> {
        let request = WireFeatureRequest::OnTypeFormatting {
            position: language::wire_position(position),
            character: character.to_owned(),
            tab_size: options.tab_size,
            insert_spaces: options.insert_spaces,
        };
        Ok(
            match self
                .feature_first(
                    ProviderKind::OnTypeFormatting,
                    document,
                    request,
                    "on-type formatting",
                )
                .await?
            {
                Some((_, WireFeatureResult::Edits { edits })) => {
                    Some(edits.iter().map(language::text_edit).collect())
                }
                _ => None,
            },
        )
    }

    /// `CodeLensProvider`s.
    pub async fn provide_code_lenses(
        &self,
        document: &TextDocument,
    ) -> Result<Vec<CodeLens>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::CodeLens,
            Some(document),
            WireFeatureRequest::CodeLenses,
            "code lenses",
            |_, result| {
                if let WireFeatureResult::CodeLenses { lenses } = result {
                    found.extend(lenses.iter().map(|lens| CodeLens {
                        range: range(lens.range),
                        command: lens.command.as_ref().map(command),
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `InlayHintsProvider`s.
    pub async fn provide_inlay_hints(
        &self,
        document: &TextDocument,
        within: Range,
    ) -> Result<Vec<InlayHint>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::InlayHints,
            Some(document),
            WireFeatureRequest::InlayHints {
                range: language::wire_range(within),
            },
            "inlay hints",
            |_, result| {
                if let WireFeatureResult::InlayHints { hints } = result {
                    found.extend(hints.iter().map(|hint| InlayHint {
                        position: Position::new(hint.position.line, hint.position.character),
                        label: hint.label.clone(),
                        kind: match hint.kind {
                            Some(1) => Some(InlayHintKind::Type),
                            Some(2) => Some(InlayHintKind::Parameter),
                            _ => None,
                        },
                        tooltip: hint.tooltip.as_ref().map(language::markup),
                        padding_left: hint.padding_left,
                        padding_right: hint.padding_right,
                        text_edits: hint.text_edits.iter().map(language::text_edit).collect(),
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `InlineCompletionItemProvider`s. `automatic` is whether typing, not
    /// the person, asked.
    pub async fn provide_inline_completions(
        &self,
        document: &TextDocument,
        position: Position,
        automatic: bool,
    ) -> Result<Vec<InlineCompletion>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::InlineCompletion,
            Some(document),
            WireFeatureRequest::InlineCompletions {
                position: language::wire_position(position),
                automatic,
            },
            "inline completions",
            |_, result| {
                if let WireFeatureResult::InlineCompletions { items } = result {
                    found.extend(items.iter().map(|item| InlineCompletion {
                        insert_text: item.insert_text.clone(),
                        range: item.range.map(range),
                        filter_text: item.filter_text.clone(),
                        command: item.command.as_ref().map(command),
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `InlineValuesProvider`s, for a debugger stopped at
    /// `context.stopped_location`.
    pub async fn provide_inline_values(
        &self,
        document: &TextDocument,
        within: Range,
        context: InlineValueContext,
    ) -> Result<Vec<InlineValue>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::InlineValues,
            Some(document),
            WireFeatureRequest::InlineValues {
                range: language::wire_range(within),
                frame_id: context.frame_id,
                stopped_location: language::wire_range(context.stopped_location),
            },
            "inline values",
            |_, result| {
                if let WireFeatureResult::InlineValues { values } = result {
                    found.extend(values.into_iter().map(|value| match value {
                        native_osscode_protocol::WireInlineValue::Text { range: r, text } => {
                            InlineValue::Text {
                                range: range(r),
                                text,
                            }
                        }
                        native_osscode_protocol::WireInlineValue::VariableLookup {
                            range: r,
                            variable_name,
                            case_sensitive,
                        } => InlineValue::VariableLookup {
                            range: range(r),
                            variable_name,
                            case_sensitive,
                        },
                        native_osscode_protocol::WireInlineValue::EvaluatableExpression {
                            range: r,
                            expression,
                        } => InlineValue::EvaluatableExpression {
                            range: range(r),
                            expression,
                        },
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `LinkedEditingRangeProvider`: the first provider that has ranges.
    pub async fn provide_linked_editing_ranges(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Option<LinkedEditingRanges>, HostError> {
        let request = WireFeatureRequest::LinkedEditingRanges {
            position: language::wire_position(position),
        };
        Ok(
            match self
                .feature_first(
                    ProviderKind::LinkedEditingRange,
                    document,
                    request,
                    "linked editing ranges",
                )
                .await?
            {
                Some((
                    _,
                    WireFeatureResult::LinkedEditingRanges {
                        ranges: Some(found),
                    },
                )) => Some(LinkedEditingRanges {
                    ranges: found.ranges.iter().copied().map(range).collect(),
                    word_pattern: found.word_pattern,
                }),
                _ => None,
            },
        )
    }

    /// `DocumentColorProvider.provideDocumentColors`.
    pub async fn provide_document_colors(
        &self,
        document: &TextDocument,
    ) -> Result<Vec<ColorInformation>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            ProviderKind::Color,
            Some(document),
            WireFeatureRequest::DocumentColors,
            "document colors",
            |provider_id, result| {
                if let WireFeatureResult::DocumentColors { colors } = result {
                    found.extend(colors.iter().map(|information| ColorInformation {
                        provider_id,
                        range: range(information.range),
                        color: color(&information.color),
                    }));
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `DocumentColorProvider.provideColorPresentations`: ways to write
    /// `information`'s color, asked of the provider that found it.
    pub async fn provide_color_presentations(
        &self,
        document: &TextDocument,
        information: &ColorInformation,
    ) -> Result<Vec<ColorPresentation>, HostError> {
        if !self
            .shared
            .providers
            .is(information.provider_id, ProviderKind::Color)
        {
            return Err(HostError::Runtime(
                "the provider of this color is no longer registered".to_string(),
            ));
        }
        let request = WireFeatureRequest::ColorPresentations {
            color: wire_color(information.color),
            range: language::wire_range(information.range),
        };
        Ok(
            match self
                .feature(
                    information.provider_id,
                    Some(document.uri().to_string()),
                    request,
                    "color presentations",
                )
                .await?
            {
                WireFeatureResult::ColorPresentations { presentations } => presentations
                    .iter()
                    .map(|presentation| ColorPresentation {
                        label: presentation.label.clone(),
                        text_edit: presentation.text_edit.as_ref().map(language::text_edit),
                        additional_text_edits: presentation
                            .additional_text_edits
                            .iter()
                            .map(language::text_edit)
                            .collect(),
                    })
                    .collect(),
                _ => Vec::new(),
            },
        )
    }

    async fn tokens(
        &self,
        kind: ProviderKind,
        document: &TextDocument,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<Option<SemanticTokens>, HostError> {
        Ok(
            match self
                .feature_first(kind, document, request, waiting_for)
                .await?
            {
                Some((
                    provider_id,
                    WireFeatureResult::SemanticTokens {
                        tokens: Some(tokens),
                    },
                )) => {
                    Some(SemanticTokens {
                        result_id: tokens.result_id,
                        data: tokens.data,
                        // Each provider numbers token types its own way.
                        legend: self
                            .shared
                            .providers
                            .legend_of(provider_id)
                            .map(|legend| SemanticTokensLegend {
                                token_types: legend.token_types,
                                token_modifiers: legend.token_modifiers,
                            })
                            .unwrap_or_default(),
                    })
                }
                _ => None,
            },
        )
    }

    /// `DocumentSemanticTokensProvider`: the tokens of the whole document.
    pub async fn provide_semantic_tokens(
        &self,
        document: &TextDocument,
    ) -> Result<Option<SemanticTokens>, HostError> {
        self.tokens(
            ProviderKind::SemanticTokens,
            document,
            WireFeatureRequest::SemanticTokens,
            "semantic tokens",
        )
        .await
    }

    /// `DocumentRangeSemanticTokensProvider`: the tokens within `within`.
    pub async fn provide_semantic_tokens_range(
        &self,
        document: &TextDocument,
        within: Range,
    ) -> Result<Option<SemanticTokens>, HostError> {
        self.tokens(
            ProviderKind::SemanticTokensRange,
            document,
            WireFeatureRequest::SemanticTokensRange {
                range: language::wire_range(within),
            },
            "semantic tokens",
        )
        .await
    }

    async fn items(
        &self,
        kind: ProviderKind,
        document: &TextDocument,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<Vec<HierarchyItem>, HostError> {
        let mut found = Vec::new();
        self.feature_all(
            kind,
            Some(document),
            request,
            waiting_for,
            |provider_id, result| {
                if let WireFeatureResult::HierarchyItems { items } = result {
                    found.extend(
                        items
                            .iter()
                            .filter_map(|item| hierarchy_item(provider_id, item)),
                    );
                }
            },
        )
        .await?;
        Ok(found)
    }

    /// `CallHierarchyProvider.prepareCallHierarchy`: the items at `position`.
    pub async fn prepare_call_hierarchy(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<HierarchyItem>, HostError> {
        self.items(
            ProviderKind::CallHierarchy,
            document,
            WireFeatureRequest::PrepareCallHierarchy {
                position: language::wire_position(position),
            },
            "call hierarchy",
        )
        .await
    }

    /// `TypeHierarchyProvider.prepareTypeHierarchy`: the items at `position`.
    pub async fn prepare_type_hierarchy(
        &self,
        document: &TextDocument,
        position: Position,
    ) -> Result<Vec<HierarchyItem>, HostError> {
        self.items(
            ProviderKind::TypeHierarchy,
            document,
            WireFeatureRequest::PrepareTypeHierarchy {
                position: language::wire_position(position),
            },
            "type hierarchy",
        )
        .await
    }

    /// Asks the provider that made `item` (it must still be registered, as
    /// a `kind` provider) a follow-up question about it.
    async fn about_item(
        &self,
        kind: ProviderKind,
        item: &HierarchyItem,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<WireFeatureResult, HostError> {
        if !self.shared.providers.is(item.provider_id, kind) {
            return Err(HostError::Runtime(format!(
                "the provider of {:?} is no longer registered",
                item.name
            )));
        }
        self.feature(item.provider_id, None, request, waiting_for)
            .await
    }

    /// `CallHierarchyProvider.provideCallHierarchyIncomingCalls`.
    pub async fn incoming_calls(
        &self,
        item: &HierarchyItem,
    ) -> Result<Vec<IncomingCall>, HostError> {
        let request = WireFeatureRequest::IncomingCalls {
            item: wire_hierarchy_item(item),
        };
        Ok(
            match self
                .about_item(ProviderKind::CallHierarchy, item, request, "incoming calls")
                .await?
            {
                WireFeatureResult::IncomingCalls { calls } => calls
                    .iter()
                    .filter_map(|call| {
                        Some(IncomingCall {
                            from: hierarchy_item(item.provider_id, &call.from)?,
                            from_ranges: call.from_ranges.iter().copied().map(range).collect(),
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            },
        )
    }

    /// `CallHierarchyProvider.provideCallHierarchyOutgoingCalls`.
    pub async fn outgoing_calls(
        &self,
        item: &HierarchyItem,
    ) -> Result<Vec<OutgoingCall>, HostError> {
        let request = WireFeatureRequest::OutgoingCalls {
            item: wire_hierarchy_item(item),
        };
        Ok(
            match self
                .about_item(ProviderKind::CallHierarchy, item, request, "outgoing calls")
                .await?
            {
                WireFeatureResult::OutgoingCalls { calls } => calls
                    .iter()
                    .filter_map(|call| {
                        Some(OutgoingCall {
                            to: hierarchy_item(item.provider_id, &call.to)?,
                            from_ranges: call.from_ranges.iter().copied().map(range).collect(),
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            },
        )
    }

    async fn related(
        &self,
        item: &HierarchyItem,
        request: WireFeatureRequest,
        waiting_for: &'static str,
    ) -> Result<Vec<HierarchyItem>, HostError> {
        Ok(
            match self
                .about_item(ProviderKind::TypeHierarchy, item, request, waiting_for)
                .await?
            {
                WireFeatureResult::HierarchyItems { items } => items
                    .iter()
                    .filter_map(|found| hierarchy_item(item.provider_id, found))
                    .collect(),
                _ => Vec::new(),
            },
        )
    }

    /// `TypeHierarchyProvider.provideTypeHierarchySupertypes`.
    pub async fn supertypes(&self, item: &HierarchyItem) -> Result<Vec<HierarchyItem>, HostError> {
        let request = WireFeatureRequest::Supertypes {
            item: wire_hierarchy_item(item),
        };
        self.related(item, request, "supertypes").await
    }

    /// `TypeHierarchyProvider.provideTypeHierarchySubtypes`.
    pub async fn subtypes(&self, item: &HierarchyItem) -> Result<Vec<HierarchyItem>, HostError> {
        let request = WireFeatureRequest::Subtypes {
            item: wire_hierarchy_item(item),
        };
        self.related(item, request, "subtypes").await
    }

    /// `TextDocumentContentProvider`: the text of the virtual document
    /// `uri`, from the first provider registered for its scheme that has
    /// some. `None` when no provider is registered for the scheme.
    pub async fn provide_text_content(&self, uri: &Uri) -> Result<Option<String>, HostError> {
        let mut first_error = None;
        let mut asking = Asking::new(&self.shared.providers, |providers| {
            providers.matching_scheme(ProviderKind::TextContent, uri)
        });
        while let Some(provider_id) = asking.next() {
            match self
                .feature(
                    provider_id,
                    Some(uri.to_string()),
                    WireFeatureRequest::TextContent,
                    "document content",
                )
                .await
            {
                Ok(WireFeatureResult::TextContent { text: Some(text) }) => return Ok(Some(text)),
                Ok(_) => {}
                Err(error) if asking.is_gone(provider_id, &error) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(None),
        }
    }
}
