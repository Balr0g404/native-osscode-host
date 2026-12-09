'use strict';

const vscode = require('vscode');
const { languages, Range, Position, Uri, Location } = vscode;

const SELECTOR = 'plaintext';
const other = Uri.file('/work/other.txt');
const range = (a, b, c, d) => new Range(a, b, c, d);

function activate(context) {
  const legend = new vscode.SemanticTokensLegend(['word', 'number'], ['bold']);
  const push = (...disposables) => context.subscriptions.push(...disposables);

  push(
    languages.registerDeclarationProvider(SELECTOR, {
      provideDeclaration: (document, position) =>
        new Location(document.uri, new Position(position.line, 0)),
    }),
    languages.registerImplementationProvider(SELECTOR, {
      provideImplementation: () => [new Location(other, range(1, 0, 1, 2))],
    }),
    languages.registerTypeDefinitionProvider(SELECTOR, {
      provideTypeDefinition: () => ({
        targetUri: other,
        targetRange: range(0, 0, 5, 0),
        targetSelectionRange: range(2, 1, 2, 3),
      }),
    }),
    languages.registerReferenceProvider(SELECTOR, {
      provideReferences: (document, position, context) => [
        new Location(document.uri, range(0, 0, 0, 1)),
        ...(context.includeDeclaration ? [new Location(other, range(9, 0, 9, 1))] : []),
      ],
    }),
    languages.registerDocumentHighlightProvider(SELECTOR, {
      provideDocumentHighlights: () => [
        new vscode.DocumentHighlight(range(0, 0, 0, 3)),
        new vscode.DocumentHighlight(range(1, 0, 1, 3), vscode.DocumentHighlightKind.Write),
      ],
    }),
    languages.registerDocumentSymbolProvider(SELECTOR, {
      provideDocumentSymbols: () => {
        const parent = new vscode.DocumentSymbol(
          'Outer',
          'the outer',
          vscode.SymbolKind.Class,
          range(0, 0, 5, 0),
          range(0, 6, 0, 11),
        );
        parent.children.push(
          new vscode.DocumentSymbol(
            'inner',
            '',
            vscode.SymbolKind.Method,
            range(1, 0, 2, 0),
            range(1, 2, 1, 7),
          ),
        );
        // The flat form.
        const flat = new vscode.SymbolInformation(
          'flat',
          vscode.SymbolKind.Variable,
          'container',
          new Location(Uri.file('/work/a.txt'), range(7, 0, 7, 4)),
        );
        return [parent, flat];
      },
    }),
    languages.registerWorkspaceSymbolProvider({
      provideWorkspaceSymbols: (query) => [
        new vscode.SymbolInformation(
          'match:' + query,
          vscode.SymbolKind.Function,
          '',
          new Location(other, range(3, 0, 3, 5)),
        ),
      ],
    }),
    languages.registerFoldingRangeProvider(SELECTOR, {
      provideFoldingRanges: () => [
        new vscode.FoldingRange(0, 4, vscode.FoldingRangeKind.Region),
        new vscode.FoldingRange(6, 7),
        new vscode.FoldingRange(9, 3), // inverted: dropped by the host
      ],
    }),
    languages.registerSelectionRangeProvider(SELECTOR, {
      provideSelectionRanges: (document, positions) =>
        positions.map(
          (p) =>
            new vscode.SelectionRange(
              range(p.line, p.character, p.line, p.character + 1),
              new vscode.SelectionRange(range(p.line, 0, p.line, 80)),
            ),
        ),
    }),
    languages.registerDocumentLinkProvider(SELECTOR, {
      provideDocumentLinks: () => [
        new vscode.DocumentLink(range(0, 0, 0, 5), Uri.parse('https://example.com/a')),
        new vscode.DocumentLink(range(1, 0, 1, 5)), // resolved lazily
      ],
      resolveDocumentLink: (link) => {
        link.target = Uri.parse('https://example.com/resolved');
        return link;
      },
    }),
    languages.registerRenameProvider(SELECTOR, {
      prepareRename: (document, position) =>
        position.line === 0 ? { range: range(0, 0, 0, 3), placeholder: 'word' } : undefined,
      provideRenameEdits: (document, position, newName) => {
        const edit = new vscode.WorkspaceEdit();
        edit.replace(document.uri, range(0, 0, 0, 3), newName);
        return edit;
      },
    }),
    languages.registerSignatureHelpProvider(
      SELECTOR,
      {
        provideSignatureHelp: (document, position, token, context) => {
          const help = new vscode.SignatureHelp();
          const signature = new vscode.SignatureInformation(
            'f(a, b)',
            new vscode.MarkdownString('**f** does things'),
          );
          signature.parameters.push(
            new vscode.ParameterInformation('a', 'first'),
            new vscode.ParameterInformation([5, 6]),
          );
          help.signatures.push(signature);
          help.activeParameter = context.triggerCharacter === ',' ? 1 : 0;
          help.activeSignature = 0;
          return help;
        },
      },
      { triggerCharacters: ['('], retriggerCharacters: [','] },
    ),
    languages.registerOnTypeFormattingEditProvider(
      SELECTOR,
      {
        provideOnTypeFormattingEdits: (document, position, ch) => [
          vscode.TextEdit.insert(position, `<${ch}>`),
        ],
      },
      ';',
      '}',
    ),
    languages.registerCodeLensProvider(SELECTOR, {
      provideCodeLenses: () => [
        new vscode.CodeLens(range(0, 0, 0, 1), {
          command: 'lens.run',
          title: 'Run',
          arguments: [1, 'a'],
        }),
        new vscode.CodeLens(range(2, 0, 2, 1)), // resolved lazily
      ],
      resolveCodeLens: (lens) => {
        lens.command = { command: 'lens.resolved', title: 'Resolved' };
        return lens;
      },
    }),
    languages.registerInlayHintsProvider(SELECTOR, {
      provideInlayHints: (document, within) => {
        const hint = new vscode.InlayHint(
          new Position(within.start.line, 4),
          [new vscode.InlayHintLabelPart(': '), new vscode.InlayHintLabelPart('number')],
          vscode.InlayHintKind.Type,
        );
        hint.paddingLeft = true;
        hint.tooltip = 'a number';
        hint.textEdits = [vscode.TextEdit.insert(new Position(within.start.line, 4), ': number')];
        return [hint];
      },
    }),
    languages.registerInlineCompletionItemProvider(SELECTOR, {
      provideInlineCompletionItems: (document, position, context) => [
        new vscode.InlineCompletionItem(
          'suggested' + context.triggerKind,
          range(position.line, 0, position.line, position.character),
        ),
        new vscode.InlineCompletionItem(new vscode.SnippetString('snip$1')),
      ],
    }),
    languages.registerInlineValuesProvider(SELECTOR, {
      provideInlineValues: (document, viewPort, context) => [
        new vscode.InlineValueText(range(0, 0, 0, 1), `frame ${context.frameId}`),
        new vscode.InlineValueVariableLookup(range(1, 0, 1, 1), 'x', false),
        new vscode.InlineValueEvaluatableExpression(range(2, 0, 2, 1), 'a + b'),
      ],
    }),
    languages.registerLinkedEditingRangeProvider(SELECTOR, {
      provideLinkedEditingRanges: (document, position) =>
        new vscode.LinkedEditingRanges(
          [range(position.line, 1, position.line, 4), range(position.line, 8, position.line, 11)],
          /[a-z]+/,
        ),
    }),
    languages.registerColorProvider(SELECTOR, {
      provideDocumentColors: () => [
        new vscode.ColorInformation(range(0, 0, 0, 7), new vscode.Color(1, 0, 0.5, 1)),
      ],
      provideColorPresentations: (color, context) => {
        const presentation = new vscode.ColorPresentation(
          `rgb(${Math.round(color.red * 255)}, ${Math.round(color.green * 255)}, ${Math.round(color.blue * 255)})`,
        );
        presentation.textEdit = vscode.TextEdit.replace(context.range, presentation.label);
        return [presentation];
      },
    }),
    languages.registerDocumentSemanticTokensProvider(
      SELECTOR,
      {
        provideDocumentSemanticTokens: (document) => {
          const builder = new vscode.SemanticTokensBuilder(legend);
          // Pushed out of order on purpose: the builder sorts and encodes.
          builder.push(range(1, 2, 1, 5), 'number', ['bold']);
          builder.push(range(0, 0, 0, 3), 'word');
          return builder.build('r1');
        },
      },
      legend,
    ),
    languages.registerDocumentRangeSemanticTokensProvider(
      SELECTOR,
      {
        provideDocumentRangeSemanticTokens: () =>
          new vscode.SemanticTokens(new Uint32Array([3, 1, 2, 1, 0])),
      },
      legend,
    ),
    languages.registerCallHierarchyProvider(SELECTOR, {
      prepareCallHierarchy: (document, position) =>
        new vscode.CallHierarchyItem(
          vscode.SymbolKind.Function,
          'main',
          'file',
          document.uri,
          range(0, 0, 3, 0),
          range(0, 0, 0, 4),
        ),
      provideCallHierarchyIncomingCalls: (item) => [
        new vscode.CallHierarchyIncomingCall(
          new vscode.CallHierarchyItem(
            vscode.SymbolKind.Function,
            'caller of ' + item.name,
            '',
            other,
            range(0, 0, 1, 0),
            range(0, 0, 0, 6),
          ),
          [range(0, 1, 0, 2)],
        ),
      ],
      provideCallHierarchyOutgoingCalls: (item) => [
        new vscode.CallHierarchyOutgoingCall(
          new vscode.CallHierarchyItem(
            vscode.SymbolKind.Function,
            'callee of ' + item.name,
            '',
            other,
            range(4, 0, 5, 0),
            range(4, 0, 4, 6),
          ),
          [range(1, 1, 1, 3)],
        ),
      ],
    }),
    languages.registerTypeHierarchyProvider(SELECTOR, {
      prepareTypeHierarchy: (document) => [
        new vscode.TypeHierarchyItem(
          vscode.SymbolKind.Class,
          'Dog',
          '',
          document.uri,
          range(0, 0, 4, 0),
          range(0, 6, 0, 9),
        ),
      ],
      provideTypeHierarchySupertypes: (item) => [
        new vscode.TypeHierarchyItem(
          vscode.SymbolKind.Class,
          'Animal (super of ' + item.name + ')',
          '',
          other,
          range(0, 0, 1, 0),
          range(0, 0, 0, 6),
        ),
      ],
      provideTypeHierarchySubtypes: (item) => [
        new vscode.TypeHierarchyItem(
          vscode.SymbolKind.Class,
          'Puppy (sub of ' + item.name + ')',
          '',
          other,
          range(2, 0, 3, 0),
          range(2, 0, 2, 5),
        ),
      ],
    }),
  );
}

module.exports = { activate };
