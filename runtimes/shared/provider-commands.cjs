'use strict';

// `vscode.execute*Provider`: commands that ask the language features for an
// answer, as extensions use them to build on each other's (or their own)
// providers. Here the providers are the ones this extension registered; those
// of other extensions live in other runtimes and are not reachable.

// How long a provider has to answer; the environment can change it (tests).
const timeoutMs = (fallback) => Number(process.env.OSSCODE_PROVIDER_TIMEOUT_MS) || fallback;
// Most items one command returns: a provider that lists everything is cut.
const MAX_ITEMS = 10000;

module.exports = function install(api) {
  const { Position, Range, Uri } = api;
  const languages = api.languages;

  const uriOf = (value) => {
    if (typeof value === 'string') return Uri.parse(value);
    // From the editor, a Uri arrives as plain data.
    if (value && !(value instanceof Uri) && typeof value.scheme === 'string')
      return Uri.from(value);
    return value;
  };
  const positionOf = (value) =>
    value instanceof Position ? value : new Position(value.line, value.character);
  const rangeOf = (value) =>
    value instanceof Range ? value : new Range(positionOf(value.start), positionOf(value.end));
  const open = (uri) => api.workspace.openTextDocument(uriOf(uri));

  const flatten = (lists) =>
    lists
      .flatMap((list) =>
        list === undefined || list === null ? [] : Array.isArray(list) ? list : [list],
      )
      .slice(0, MAX_ITEMS);

  // Runs `call(provider, document, token)` on every provider of `kinds` for
  // the document, all at once, and gathers the answers. A provider that
  // throws, or does not answer in time (its token is cancelled then), does not
  // hide the others.
  async function ask(kinds, document, call, limit = 5000) {
    const providers = languages._providersFor(kinds, document);
    const settled = await Promise.all(
      providers.map(async (provider) => {
        const source = new api.CancellationTokenSource();
        let timer;
        try {
          const timeout = new Promise((resolve) => {
            timer = setTimeout(() => {
              source.cancel();
              resolve({ timedOut: true });
            }, timeoutMs(limit));
          });
          const answered = Promise.resolve()
            .then(() => call(provider, document, source.token))
            .then((value) => ({ value }));
          const outcome = await Promise.race([answered, timeout]);
          if (outcome.timedOut) {
            process.stderr.write('a provider did not answer in time\n');
            return { value: undefined };
          }
          return outcome;
        } catch (error) {
          process.stderr.write(`a provider failed: ${error && error.message}\n`);
          return { value: undefined };
        } finally {
          clearTimeout(timer);
          source.dispose();
        }
      }),
    );
    return settled.map((entry) => entry.value);
  }

  const aboutPosition =
    (kinds, method, extra = () => []) =>
    async (uri, position, ...rest) => {
      const document = await open(uri);
      const at = positionOf(position);
      return flatten(
        await ask(kinds, document, (provider, _doc, token) =>
          typeof provider[method] === 'function'
            ? provider[method](document, at, ...extra(...rest), token)
            : undefined,
        ),
      );
    };

  const handlers = {
    'vscode.executeDefinitionProvider': aboutPosition(['definition'], 'provideDefinition'),
    'vscode.executeDeclarationProvider': aboutPosition(['declaration'], 'provideDeclaration'),
    'vscode.executeImplementationProvider': aboutPosition(
      ['implementation'],
      'provideImplementation',
    ),
    'vscode.executeTypeDefinitionProvider': aboutPosition(
      ['type_definition'],
      'provideTypeDefinition',
    ),
    'vscode.executeReferenceProvider': aboutPosition(['references'], 'provideReferences', () => [
      { includeDeclaration: true },
    ]),
    'vscode.executeHoverProvider': aboutPosition(['hover'], 'provideHover'),
    'vscode.executeDocumentHighlights': aboutPosition(
      ['document_highlight'],
      'provideDocumentHighlights',
    ),

    async 'vscode.executeCompletionItemProvider'(
      uri,
      position,
      triggerCharacter,
      itemResolveCount,
    ) {
      const document = await open(uri);
      const at = positionOf(position);
      const context = { triggerKind: triggerCharacter ? 1 : 0, triggerCharacter };
      const answers = await ask(
        ['completion'],
        document,
        async (provider, _doc, token) => {
          const list = await provider.provideCompletionItems(document, at, token, context);
          // `itemResolveCount`: the first items come back resolved.
          const items = Array.isArray(list) ? list : (list && list.items) || [];
          if (typeof provider.resolveCompletionItem === 'function') {
            for (const [index, item] of items
              .slice(0, Math.max(0, Number(itemResolveCount) || 0))
              .entries()) {
              const resolved = await provider.resolveCompletionItem(item, token);
              if (resolved) items[index] = resolved;
            }
          }
          return list;
        },
        10000,
      );
      const items = [];
      let isIncomplete = false;
      for (const list of answers) {
        if (!list) continue;
        if (Array.isArray(list)) items.push(...list);
        else {
          items.push(...(list.items || []));
          isIncomplete = isIncomplete || !!list.isIncomplete;
        }
      }
      if (items.length > MAX_ITEMS) {
        items.length = MAX_ITEMS;
        isIncomplete = true;
      }
      return new api.CompletionList(items, isIncomplete);
    },

    async 'vscode.executeSignatureHelpProvider'(uri, position, triggerCharacter) {
      const document = await open(uri);
      const at = positionOf(position);
      const context = {
        triggerKind: triggerCharacter ? 2 : 1,
        triggerCharacter,
        isRetrigger: false,
      };
      const answers = await ask(['signature_help'], document, (provider, _doc, token) =>
        provider.provideSignatureHelp(document, at, token, context),
      );
      return answers.find(Boolean);
    },

    async 'vscode.executeDocumentSymbolProvider'(uri) {
      const document = await open(uri);
      return flatten(
        await ask(['document_symbol'], document, (provider, _doc, token) =>
          provider.provideDocumentSymbols(document, token),
        ),
      );
    },

    async 'vscode.executeWorkspaceSymbolProvider'(query) {
      return flatten(
        await ask(['workspace_symbol'], undefined, (provider, _doc, token) =>
          provider.provideWorkspaceSymbols(String(query === undefined ? '' : query), token),
        ),
      );
    },

    async 'vscode.executeFormatDocumentProvider'(uri, options) {
      const document = await open(uri);
      return flatten(
        await ask(['formatting'], document, (provider, _doc, token) =>
          provider.provideDocumentFormattingEdits(document, options || {}, token),
        ),
      );
    },

    async 'vscode.executeFormatRangeProvider'(uri, range, options) {
      const document = await open(uri);
      return flatten(
        await ask(['range_formatting'], document, (provider, _doc, token) =>
          provider.provideDocumentRangeFormattingEdits(
            document,
            rangeOf(range),
            options || {},
            token,
          ),
        ),
      );
    },

    async 'vscode.executeCodeActionProvider'(uri, range, kind) {
      const document = await open(uri);
      const context = {
        diagnostics: api.languages.getDiagnostics(document.uri),
        only:
          kind === undefined || kind === null
            ? undefined
            : typeof kind === 'string'
              ? new api.CodeActionKind(kind)
              : kind,
        triggerKind: 1,
      };
      return flatten(
        await ask(['code_actions'], document, (provider, _doc, token) =>
          provider.provideCodeActions(document, rangeOf(range), context, token),
        ),
      );
    },

    async 'vscode.executeCodeLensProvider'(uri) {
      const document = await open(uri);
      return flatten(
        await ask(['code_lens'], document, (provider, _doc, token) =>
          provider.provideCodeLenses(document, token),
        ),
      );
    },

    async 'vscode.executeInlayHintProvider'(uri, range) {
      const document = await open(uri);
      return flatten(
        await ask(['inlay_hints'], document, (provider, _doc, token) =>
          provider.provideInlayHints(document, rangeOf(range), token),
        ),
      );
    },

    async 'vscode.executeLinkProvider'(uri) {
      const document = await open(uri);
      return flatten(
        await ask(['document_link'], document, (provider, _doc, token) =>
          provider.provideDocumentLinks(document, token),
        ),
      );
    },

    async 'vscode.executeFoldingRangeProvider'(uri) {
      const document = await open(uri);
      return flatten(
        await ask(['folding_range'], document, (provider, _doc, token) =>
          provider.provideFoldingRanges(document, {}, token),
        ),
      );
    },

    async 'vscode.executeSelectionRangeProvider'(uri, positions) {
      const document = await open(uri);
      const list = (positions || []).map(positionOf);
      // One chain of ranges per position: the first provider that has them.
      const answers = await ask(['selection_range'], document, (provider, _doc, token) =>
        provider.provideSelectionRanges(document, list, token),
      );
      return answers.find((answer) => Array.isArray(answer) && answer.length) || [];
    },

    async 'vscode.executeDocumentRenameProvider'(uri, position, newName) {
      const document = await open(uri);
      const at = positionOf(position);
      const answers = await ask(['rename'], document, (provider, _doc, token) =>
        provider.provideRenameEdits(document, at, String(newName), token),
      );
      return answers.find(Boolean);
    },
  };

  return handlers;
};
