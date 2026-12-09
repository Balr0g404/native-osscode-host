'use strict';

// The `vscode.languages.register*Provider` calls beyond completion, hover,
// definition, formatting and code actions (M13), and the answers to the
// host's `provide` requests for them. One table entry per feature: the
// provider's method, how the request becomes its arguments, how its result
// becomes the wire form.
//
// Providers belong to the extension, and what they return is whatever their
// code builds: a result is read defensively (a missing field is absent on
// the wire, never a crash), but not validated beyond what the wire needs.

const { Position, Range, Uri, TextEdit } = require('./workspace.cjs').classes;

// Most lenses / links the host resolves one by one before answering.
const MAX_RESOLVED = 500;
// Hierarchy items kept so that the host can ask for their calls or types:
// the oldest are forgotten first.
const MAX_HANDLES = 2048;
// Most hierarchy items one answer may carry: more than an editor shows, and
// few enough that an answer never evicts its own items.
const MAX_ITEMS = 500;
// Symbol trees deeper than this are cut: an extension's cyclic tree must
// not hang the host.
const MAX_SYMBOL_DEPTH = 64;
// Symbol trees nest two JSON levels per symbol (object, children array) and
// the host's JSON reader stops at 128: stay well under it.
const MAX_SYMBOL_TREE_DEPTH = 40;

// Numbers that cross the wire as unsigned integers or finite floats. An
// extension can build any value (`new FoldingRange(-1, 2)`, NaN, a Float64
// in an array of tokens); one that Rust cannot read would fail the whole
// answer, so every number is made valid here.
const uint = (value, max = 0xffffffff) =>
  Number.isFinite(value) && value >= 0 ? Math.min(Math.trunc(value), max) : 0;
const u8 = (value) => uint(value, 255);
const unit = (value) => (Number.isFinite(value) ? Math.min(Math.max(value, 0), 1) : 0);
const tagList = (tags) => (tags ? [...tags].map(u8) : []);

const toPosition = (p) => new Position(p.line, p.character);
const toRange = (r) => new Range(r.start.line, r.start.character, r.end.line, r.end.character);

module.exports = function createFeatures({ register, providerFor, documentFor, helpers }) {
  const {
    rangeToWire,
    markupToWire,
    workspaceEditToWire,
    locationsToWire,
    NEVER_CANCELLED,
    classes,
  } = helpers;
  const handles = new Map(); // handle -> { providerId, item }
  let nextHandle = 1;

  const arrayOf = (value) =>
    value === undefined || value === null ? [] : Array.isArray(value) ? value : [value];
  const markup = (value) =>
    value === undefined || value === null
      ? undefined
      : typeof value === 'string'
        ? { value, markdown: false }
        : markupToWire(value);
  const textEditToWire = (edit) => ({ range: rangeToWire(edit.range), new_text: edit.newText });

  // A command whose arguments cannot be turned into JSON is left out: the
  // entry stays, as in VS Code, only the command is lost.
  function commandToWire(command) {
    try {
      if (!command || typeof command.command !== 'string') {
        return undefined;
      }
      const wire = { command: command.command, title: String(command.title || '') };
      if (command.arguments && command.arguments.length) {
        wire.arguments = JSON.parse(JSON.stringify(command.arguments));
      }
      return wire;
    } catch {
      return undefined;
    }
  }

  // The provider's own resolve step; a throwing one leaves the item as it was.
  async function resolved(provider, method, item) {
    try {
      return (await provider[method](item, NEVER_CANCELLED)) || item;
    } catch {
      return item;
    }
  }

  // ---------------------------------------------------------------- symbols

  function symbolToWire(symbol, depth = 0) {
    // A flat `SymbolInformation` has a location instead of ranges.
    const flat = symbol.location !== undefined;
    const range = flat ? symbol.location.range : symbol.range;
    const wire = {
      name: String(symbol.name),
      kind: u8(symbol.kind),
      range: rangeToWire(range),
      selection_range: rangeToWire(flat ? range : symbol.selectionRange || range),
    };
    const detail = flat ? symbol.containerName : symbol.detail;
    if (detail) wire.detail = String(detail);
    if (symbol.tags && symbol.tags.length) wire.tags = tagList(symbol.tags);
    if (!flat && depth < MAX_SYMBOL_TREE_DEPTH && symbol.children && symbol.children.length) {
      wire.children = symbol.children.map((child) => symbolToWire(child, depth + 1));
    }
    return wire;
  }

  async function workspaceSymbolToWire(provider, symbol, mayResolve) {
    let resolved = symbol;
    // A `WorkspaceSymbol` may give only a uri; the provider resolves the range.
    if (
      mayResolve &&
      resolved.location &&
      !resolved.location.range &&
      typeof provider.resolveWorkspaceSymbol === 'function'
    ) {
      resolved = (await provider.resolveWorkspaceSymbol(resolved, NEVER_CANCELLED)) || resolved;
    }
    const location = resolved.location;
    const range = location.range || new Range(0, 0, 0, 0);
    const wire = {
      name: String(resolved.name),
      kind: u8(resolved.kind),
      location: { uri: location.uri.toString(), range: rangeToWire(range) },
    };
    if (resolved.tags && resolved.tags.length) wire.tags = tagList(resolved.tags);
    if (resolved.containerName) wire.container_name = String(resolved.containerName);
    return wire;
  }

  // -------------------------------------------------------------- hierarchy

  function remember(providerId, item) {
    const handle = nextHandle++;
    handles.set(handle, { providerId, item });
    if (handles.size > MAX_HANDLES) {
      handles.delete(handles.keys().next().value);
    }
    return handle;
  }

  function itemToWire(providerId, item) {
    const wire = {
      handle: remember(providerId, item),
      name: String(item.name),
      kind: u8(item.kind),
      uri: item.uri.toString(),
      range: rangeToWire(item.range),
      selection_range: rangeToWire(item.selectionRange || item.range),
    };
    if (item.tags && item.tags.length) wire.tags = tagList(item.tags);
    if (item.detail) wire.detail = String(item.detail);
    return wire;
  }

  // The provider's own object when it is still remembered, otherwise one
  // rebuilt from the wire (providers only read its fields).
  function itemFromWire(providerId, wire, Class) {
    const known = handles.get(wire.handle);
    if (known && known.providerId === providerId) {
      return known.item;
    }
    const item = new Class(
      wire.kind,
      wire.name,
      wire.detail || '',
      Uri.parse(wire.uri),
      toRange(wire.range),
      toRange(wire.selection_range),
    );
    if (wire.tags) item.tags = wire.tags;
    return item;
  }

  // --------------------------------------------------------------- features

  const features = {
    text_content: {
      kind: 'text_content',
      noDocument: true,
      run: async (provider, _document, request, _id, uri) => {
        const text = await provider.provideTextDocumentContent(Uri.parse(uri), NEVER_CANCELLED);
        return { feature: 'text_content', text: typeof text === 'string' ? text : null };
      },
    },
    declaration: {
      kind: 'declaration',
      run: async (provider, document, request) => ({
        feature: 'locations',
        locations: locationsToWire(
          await provider.provideDeclaration(
            document,
            toPosition(request.position),
            NEVER_CANCELLED,
          ),
        ),
      }),
    },
    implementation: {
      kind: 'implementation',
      run: async (provider, document, request) => ({
        feature: 'locations',
        locations: locationsToWire(
          await provider.provideImplementation(
            document,
            toPosition(request.position),
            NEVER_CANCELLED,
          ),
        ),
      }),
    },
    type_definition: {
      kind: 'type_definition',
      run: async (provider, document, request) => ({
        feature: 'locations',
        locations: locationsToWire(
          await provider.provideTypeDefinition(
            document,
            toPosition(request.position),
            NEVER_CANCELLED,
          ),
        ),
      }),
    },
    references: {
      kind: 'references',
      run: async (provider, document, request) => ({
        feature: 'locations',
        locations: locationsToWire(
          await provider.provideReferences(
            document,
            toPosition(request.position),
            { includeDeclaration: !!request.include_declaration },
            NEVER_CANCELLED,
          ),
        ),
      }),
    },
    document_highlights: {
      kind: 'document_highlight',
      run: async (provider, document, request) => ({
        feature: 'document_highlights',
        highlights: arrayOf(
          await provider.provideDocumentHighlights(
            document,
            toPosition(request.position),
            NEVER_CANCELLED,
          ),
        ).map((h) => ({
          range: rangeToWire(h.range),
          kind: u8(h.kind),
        })),
      }),
    },
    document_symbols: {
      kind: 'document_symbol',
      run: async (provider, document) => ({
        feature: 'document_symbols',
        symbols: arrayOf(await provider.provideDocumentSymbols(document, NEVER_CANCELLED)).map(
          (s) => symbolToWire(s),
        ),
      }),
    },
    workspace_symbols: {
      kind: 'workspace_symbol',
      run: async (provider, _document, request) => {
        const symbols = [];
        for (const symbol of arrayOf(
          await provider.provideWorkspaceSymbols(request.query, NEVER_CANCELLED),
        )) {
          symbols.push(
            await workspaceSymbolToWire(provider, symbol, symbols.length < MAX_RESOLVED),
          );
        }
        return { feature: 'workspace_symbols', symbols };
      },
    },
    folding_ranges: {
      kind: 'folding_range',
      run: async (provider, document) => ({
        feature: 'folding_ranges',
        ranges: arrayOf(await provider.provideFoldingRanges(document, {}, NEVER_CANCELLED))
          .filter((r) => Number.isFinite(r.start) && Number.isFinite(r.end))
          .map((r) => {
            const wire = { start: uint(r.start), end: uint(r.end) };
            if (r.kind !== undefined) wire.kind = u8(r.kind);
            return wire;
          }),
      }),
    },
    selection_ranges: {
      kind: 'selection_range',
      run: async (provider, document, request) => ({
        feature: 'selection_ranges',
        chains: arrayOf(
          await provider.provideSelectionRanges(
            document,
            request.positions.map(toPosition),
            NEVER_CANCELLED,
          ),
        ).map((selection) => {
          const chain = [];
          // Cycles in `parent` end the chain; so does a depth no editor needs.
          for (
            let at = selection, seen = new Set();
            at && !seen.has(at) && chain.length < MAX_SYMBOL_DEPTH;
            at = at.parent
          ) {
            seen.add(at);
            chain.push(rangeToWire(at.range));
          }
          return chain;
        }),
      }),
    },
    document_links: {
      kind: 'document_link',
      run: async (provider, document) => {
        const links = [];
        for (let link of arrayOf(await provider.provideDocumentLinks(document, NEVER_CANCELLED))) {
          if (
            !link.target &&
            typeof provider.resolveDocumentLink === 'function' &&
            links.length < MAX_RESOLVED
          ) {
            link = await resolved(provider, 'resolveDocumentLink', link);
          }
          const wire = { range: rangeToWire(link.range) };
          if (link.target) wire.target = link.target.toString();
          if (link.tooltip) wire.tooltip = String(link.tooltip);
          links.push(wire);
        }
        return { feature: 'document_links', links };
      },
    },
    prepare_rename: {
      kind: 'rename',
      run: async (provider, document, request) => {
        if (typeof provider.prepareRename !== 'function') {
          return { feature: 'prepare_rename', rename: null };
        }
        const found = await provider.prepareRename(
          document,
          toPosition(request.position),
          NEVER_CANCELLED,
        );
        if (!found) {
          return { feature: 'prepare_rename', rename: null };
        }
        const rename = found.range
          ? { range: rangeToWire(found.range) }
          : { range: rangeToWire(found) };
        if (found.placeholder !== undefined) rename.placeholder = String(found.placeholder);
        return { feature: 'prepare_rename', rename };
      },
    },
    rename: {
      kind: 'rename',
      run: async (provider, document, request) => {
        const edit = await provider.provideRenameEdits(
          document,
          toPosition(request.position),
          request.new_name,
          NEVER_CANCELLED,
        );
        return { feature: 'rename', edit: edit ? workspaceEditToWire(edit) : null };
      },
    },
    signature_help: {
      kind: 'signature_help',
      run: async (provider, document, request) => {
        const triggerCharacter = request.trigger_character;
        const context = {
          triggerKind: triggerCharacter === undefined ? 1 : 2, // Invoke / TriggerCharacter
          triggerCharacter,
          isRetrigger: !!request.is_retrigger,
          activeSignatureHelp: undefined,
        };
        const help = await provider.provideSignatureHelp(
          document,
          toPosition(request.position),
          NEVER_CANCELLED,
          context,
        );
        if (!help || !help.signatures) {
          return { feature: 'signature_help', help: null };
        }
        return {
          feature: 'signature_help',
          help: {
            signatures: help.signatures.map((signature) => {
              const wire = { label: String(signature.label) };
              const documentation = markup(signature.documentation);
              if (documentation) wire.documentation = documentation;
              if (signature.activeParameter !== undefined)
                wire.active_parameter = uint(signature.activeParameter);
              wire.parameters = arrayOf(signature.parameters).map((parameter) => {
                const label = Array.isArray(parameter.label)
                  ? [uint(parameter.label[0]), uint(parameter.label[1])]
                  : String(parameter.label);
                const out = { label };
                const doc = markup(parameter.documentation);
                if (doc) out.documentation = doc;
                return out;
              });
              return wire;
            }),
            active_signature: uint(help.activeSignature),
            active_parameter: uint(help.activeParameter),
          },
        };
      },
    },
    on_type_formatting: {
      kind: 'on_type_formatting',
      run: async (provider, document, request) => {
        const options = { tabSize: request.tab_size, insertSpaces: request.insert_spaces };
        const edits = await provider.provideOnTypeFormattingEdits(
          document,
          toPosition(request.position),
          request.character,
          options,
          NEVER_CANCELLED,
        );
        return { feature: 'edits', edits: arrayOf(edits).map(textEditToWire) };
      },
    },
    code_lenses: {
      kind: 'code_lens',
      run: async (provider, document) => {
        const lenses = [];
        for (let lens of arrayOf(await provider.provideCodeLenses(document, NEVER_CANCELLED))) {
          if (
            !lens.command &&
            typeof provider.resolveCodeLens === 'function' &&
            lenses.length < MAX_RESOLVED
          ) {
            lens = await resolved(provider, 'resolveCodeLens', lens);
          }
          const wire = { range: rangeToWire(lens.range) };
          const command = commandToWire(lens.command);
          if (command) wire.command = command;
          lenses.push(wire);
        }
        return { feature: 'code_lenses', lenses };
      },
    },
    inlay_hints: {
      kind: 'inlay_hints',
      run: async (provider, document, request) => {
        const hints = arrayOf(
          await provider.provideInlayHints(document, toRange(request.range), NEVER_CANCELLED),
        );
        return {
          feature: 'inlay_hints',
          hints: hints.map((hint) => {
            const label =
              typeof hint.label === 'string'
                ? hint.label
                : arrayOf(hint.label)
                    .map((part) => part.value)
                    .join('');
            const wire = {
              position: { line: hint.position.line, character: hint.position.character },
              label,
              padding_left: !!hint.paddingLeft,
              padding_right: !!hint.paddingRight,
            };
            if (hint.kind !== undefined) wire.kind = u8(hint.kind);
            const tooltip = markup(hint.tooltip);
            if (tooltip) wire.tooltip = tooltip;
            if (hint.textEdits && hint.textEdits.length)
              wire.text_edits = hint.textEdits.map(textEditToWire);
            return wire;
          }),
        };
      },
    },
    inline_completions: {
      kind: 'inline_completion',
      run: async (provider, document, request) => {
        const context = {
          triggerKind: request.automatic ? 1 : 0,
          selectedCompletionInfo: undefined,
        };
        const result = await provider.provideInlineCompletionItems(
          document,
          toPosition(request.position),
          context,
          NEVER_CANCELLED,
        );
        const items = Array.isArray(result) ? result : result && result.items ? result.items : [];
        return {
          feature: 'inline_completions',
          items: items
            .filter(
              (item) =>
                typeof item.insertText === 'string' ||
                (item.insertText && typeof item.insertText.value === 'string'),
            )
            .map((item) => {
              const wire = {
                insert_text:
                  typeof item.insertText === 'string' ? item.insertText : item.insertText.value,
              };
              if (item.range) wire.range = rangeToWire(item.range);
              if (item.filterText !== undefined) wire.filter_text = String(item.filterText);
              const command = commandToWire(item.command);
              if (command) wire.command = command;
              return wire;
            }),
        };
      },
    },
    inline_values: {
      kind: 'inline_values',
      run: async (provider, document, request) => {
        const context = {
          frameId: request.frame_id,
          stoppedLocation: toRange(request.stopped_location),
        };
        const values = arrayOf(
          await provider.provideInlineValues(
            document,
            toRange(request.range),
            context,
            NEVER_CANCELLED,
          ),
        );
        return {
          feature: 'inline_values',
          values: values.map((value) => {
            const range = rangeToWire(value.range);
            if (value instanceof classes.InlineValueText || typeof value.text === 'string')
              return { kind: 'text', range, text: String(value.text) };
            if (
              value instanceof classes.InlineValueVariableLookup ||
              'variableName' in value ||
              'caseSensitiveLookup' in value
            ) {
              return {
                kind: 'variable_lookup',
                range,
                variable_name: value.variableName,
                case_sensitive: value.caseSensitiveLookup !== false,
              };
            }
            return { kind: 'evaluatable_expression', range, expression: value.expression };
          }),
        };
      },
    },
    linked_editing_ranges: {
      kind: 'linked_editing_range',
      run: async (provider, document, request) => {
        const found = await provider.provideLinkedEditingRanges(
          document,
          toPosition(request.position),
          NEVER_CANCELLED,
        );
        if (!found || !found.ranges) {
          return { feature: 'linked_editing_ranges', ranges: null };
        }
        const ranges = { ranges: found.ranges.map(rangeToWire) };
        if (found.wordPattern) ranges.word_pattern = found.wordPattern.source;
        return { feature: 'linked_editing_ranges', ranges };
      },
    },
    document_colors: {
      kind: 'color',
      run: async (provider, document) => ({
        feature: 'document_colors',
        colors: arrayOf(await provider.provideDocumentColors(document, NEVER_CANCELLED)).map(
          (information) => ({
            range: rangeToWire(information.range),
            color: {
              red: unit(information.color.red),
              green: unit(information.color.green),
              blue: unit(information.color.blue),
              alpha: unit(information.color.alpha),
            },
          }),
        ),
      }),
    },
    color_presentations: {
      kind: 'color',
      run: async (provider, document, request) => {
        const color = new classes.Color(
          request.color.red,
          request.color.green,
          request.color.blue,
          request.color.alpha,
        );
        const presentations = await provider.provideColorPresentations(
          color,
          { document, range: toRange(request.range) },
          NEVER_CANCELLED,
        );
        return {
          feature: 'color_presentations',
          presentations: arrayOf(presentations).map((presentation) => {
            const wire = { label: String(presentation.label) };
            if (presentation.textEdit) wire.text_edit = textEditToWire(presentation.textEdit);
            if (presentation.additionalTextEdits && presentation.additionalTextEdits.length) {
              wire.additional_text_edits = presentation.additionalTextEdits.map(textEditToWire);
            }
            return wire;
          }),
        };
      },
    },
    semantic_tokens: {
      kind: 'semantic_tokens',
      run: async (provider, document) =>
        semanticTokens(await provider.provideDocumentSemanticTokens(document, NEVER_CANCELLED)),
    },
    semantic_tokens_range: {
      kind: 'semantic_tokens_range',
      run: async (provider, document, request) =>
        semanticTokens(
          await provider.provideDocumentRangeSemanticTokens(
            document,
            toRange(request.range),
            NEVER_CANCELLED,
          ),
        ),
    },
    prepare_call_hierarchy: {
      kind: 'call_hierarchy',
      run: async (provider, document, request, id) => ({
        feature: 'hierarchy_items',
        items: arrayOf(
          await provider.prepareCallHierarchy(
            document,
            toPosition(request.position),
            NEVER_CANCELLED,
          ),
        )
          .slice(0, MAX_ITEMS)
          .map((item) => itemToWire(id, item)),
      }),
    },
    incoming_calls: {
      kind: 'call_hierarchy',
      run: async (provider, _document, request, id) => {
        const item = itemFromWire(id, request.item, classes.CallHierarchyItem);
        const calls = arrayOf(
          await provider.provideCallHierarchyIncomingCalls(item, NEVER_CANCELLED),
        ).slice(0, MAX_ITEMS);
        return {
          feature: 'incoming_calls',
          calls: calls.map((call) => ({
            from: itemToWire(id, call.from),
            from_ranges: arrayOf(call.fromRanges).map(rangeToWire),
          })),
        };
      },
    },
    outgoing_calls: {
      kind: 'call_hierarchy',
      run: async (provider, _document, request, id) => {
        const item = itemFromWire(id, request.item, classes.CallHierarchyItem);
        const calls = arrayOf(
          await provider.provideCallHierarchyOutgoingCalls(item, NEVER_CANCELLED),
        ).slice(0, MAX_ITEMS);
        return {
          feature: 'outgoing_calls',
          calls: calls.map((call) => ({
            to: itemToWire(id, call.to),
            from_ranges: arrayOf(call.fromRanges).map(rangeToWire),
          })),
        };
      },
    },
    prepare_type_hierarchy: {
      kind: 'type_hierarchy',
      run: async (provider, document, request, id) => ({
        feature: 'hierarchy_items',
        items: arrayOf(
          await provider.prepareTypeHierarchy(
            document,
            toPosition(request.position),
            NEVER_CANCELLED,
          ),
        )
          .slice(0, MAX_ITEMS)
          .map((item) => itemToWire(id, item)),
      }),
    },
    supertypes: {
      kind: 'type_hierarchy',
      run: async (provider, _document, request, id) => ({
        feature: 'hierarchy_items',
        items: arrayOf(
          await provider.provideTypeHierarchySupertypes(
            itemFromWire(id, request.item, classes.TypeHierarchyItem),
            NEVER_CANCELLED,
          ),
        )
          .slice(0, MAX_ITEMS)
          .map((item) => itemToWire(id, item)),
      }),
    },
    subtypes: {
      kind: 'type_hierarchy',
      run: async (provider, _document, request, id) => ({
        feature: 'hierarchy_items',
        items: arrayOf(
          await provider.provideTypeHierarchySubtypes(
            itemFromWire(id, request.item, classes.TypeHierarchyItem),
            NEVER_CANCELLED,
          ),
        )
          .slice(0, MAX_ITEMS)
          .map((item) => itemToWire(id, item)),
      }),
    },
  };

  function semanticTokens(tokens) {
    if (!tokens || !tokens.data) {
      return { feature: 'semantic_tokens', tokens: null };
    }
    const wire = { data: Array.from(tokens.data, (n) => uint(n)) };
    if (tokens.resultId !== undefined) wire.result_id = String(tokens.resultId);
    return { feature: 'semantic_tokens', tokens: wire };
  }

  // Answers a `provide` request with the response message (without its id).
  async function provide(message) {
    const feature = features[message.request.feature];
    if (!feature) {
      throw new Error(`unknown language feature: ${message.request.feature}`);
    }
    const provider = providerFor(message.provider_id, feature.kind);
    const document =
      message.uri === undefined || feature.noDocument ? undefined : documentFor(message.uri);
    return {
      type: 'provided',
      result: await feature.run(
        provider,
        document,
        message.request,
        message.provider_id,
        message.uri,
      ),
    };
  }

  // ------------------------------------------------------------ registration

  const signatureCharacters = (rest) => {
    const first = rest[0];
    return first && typeof first === 'object' && !Array.isArray(first)
      ? { trigger: first.triggerCharacters || [], retrigger: first.retriggerCharacters || [] }
      : { trigger: rest, retrigger: [] };
  };

  const api = {
    registerDeclarationProvider: (selector, provider) =>
      register('declaration', selector, provider),
    registerImplementationProvider: (selector, provider) =>
      register('implementation', selector, provider),
    registerTypeDefinitionProvider: (selector, provider) =>
      register('type_definition', selector, provider),
    registerReferenceProvider: (selector, provider) => register('references', selector, provider),
    registerDocumentHighlightProvider: (selector, provider) =>
      register('document_highlight', selector, provider),
    registerDocumentSymbolProvider: (selector, provider) =>
      register('document_symbol', selector, provider),
    registerWorkspaceSymbolProvider: (provider) => register('workspace_symbol', [], provider),
    registerFoldingRangeProvider: (selector, provider) =>
      register('folding_range', selector, provider),
    registerSelectionRangeProvider: (selector, provider) =>
      register('selection_range', selector, provider),
    registerDocumentLinkProvider: (selector, provider) =>
      register('document_link', selector, provider),
    registerRenameProvider: (selector, provider) =>
      register('rename', selector, provider, [], {
        prepare_rename: typeof provider.prepareRename === 'function',
      }),
    registerSignatureHelpProvider(selector, provider, ...rest) {
      const { trigger, retrigger } = signatureCharacters(rest);
      return register(
        'signature_help',
        selector,
        provider,
        trigger,
        retrigger.length ? { retrigger_characters: retrigger } : {},
      );
    },
    registerOnTypeFormattingEditProvider: (selector, provider, first, ...more) =>
      register(
        'on_type_formatting',
        selector,
        provider,
        [first],
        more.length ? { more_trigger_characters: more } : {},
      ),
    registerCodeLensProvider: (selector, provider) => register('code_lens', selector, provider),
    registerInlayHintsProvider: (selector, provider) => register('inlay_hints', selector, provider),
    registerInlineCompletionItemProvider: (selector, provider) =>
      register('inline_completion', selector, provider),
    registerInlineValuesProvider: (selector, provider) =>
      register('inline_values', selector, provider),
    registerLinkedEditingRangeProvider: (selector, provider) =>
      register('linked_editing_range', selector, provider),
    registerColorProvider: (selector, provider) => register('color', selector, provider),
    registerDocumentSemanticTokensProvider: (selector, provider, legend) =>
      register('semantic_tokens', selector, provider, [], {
        legend: {
          token_types: [...legend.tokenTypes],
          token_modifiers: [...legend.tokenModifiers],
        },
      }),
    registerDocumentRangeSemanticTokensProvider: (selector, provider, legend) =>
      register('semantic_tokens_range', selector, provider, [], {
        legend: {
          token_types: [...legend.tokenTypes],
          token_modifiers: [...legend.tokenModifiers],
        },
      }),
    registerCallHierarchyProvider: (selector, provider) =>
      register('call_hierarchy', selector, provider),
    registerTypeHierarchyProvider: (selector, provider) =>
      register('type_hierarchy', selector, provider),
  };

  // A disposed provider's hierarchy items are no longer needed.
  function forget(providerId) {
    for (const [handle, entry] of handles) {
      if (entry.providerId === providerId) handles.delete(handle);
    }
  }

  return { api, provide, forget, requestTypes: ['provide'] };
};
