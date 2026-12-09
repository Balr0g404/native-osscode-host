'use strict';

const vscode = require('vscode');
const { languages, Range, Position, Uri } = vscode;
const S = 'plaintext';
const r = (a, b, c, d) => new Range(a, b, c, d);
const other = Uri.file('/work/other.txt');

function activate(context) {
  const push = (...d) => context.subscriptions.push(...d);

  // Numbers the host could not read if sent as they are.
  push(
    languages.registerFoldingRangeProvider(S, {
      provideFoldingRanges: () => [
        new vscode.FoldingRange(-1, 2),
        new vscode.FoldingRange(1, 4294967296),
        new vscode.FoldingRange(NaN, 3),
        new vscode.FoldingRange(2, 5),
      ],
    }),
    languages.registerDocumentSymbolProvider(S, {
      provideDocumentSymbols: () => {
        const weird = new vscode.DocumentSymbol(
          'weird',
          '',
          vscode.SymbolKind.Class,
          r(0, 0, 1, 0),
          r(0, 0, 0, 1),
        );
        weird.kind = undefined;
        // A chain of 101 levels.
        let top = new vscode.DocumentSymbol(
          'level0',
          '',
          vscode.SymbolKind.Class,
          r(0, 0, 9, 0),
          r(0, 0, 0, 1),
        );
        let at = top;
        for (let i = 1; i <= 100; i++) {
          const child = new vscode.DocumentSymbol(
            'level' + i,
            '',
            vscode.SymbolKind.Class,
            r(0, 0, 9, 0),
            r(0, 0, 0, 1),
          );
          at.children.push(child);
          at = child;
        }
        return [weird, top];
      },
    }),
    languages.registerColorProvider(S, {
      provideDocumentColors: () => [
        new vscode.ColorInformation(r(0, 0, 0, 3), new vscode.Color(NaN, 2, -1, 1)),
        new vscode.ColorInformation(r(1, 0, 1, 3), new vscode.Color(0, 1, 0, 1)),
      ],
      provideColorPresentations: () => [new vscode.ColorPresentation('A')],
    }),
    // A second color provider: the presentation must come from the one that found the color.
    languages.registerColorProvider(S, {
      provideDocumentColors: () => [
        new vscode.ColorInformation(r(2, 0, 2, 3), new vscode.Color(0, 0, 1, 1)),
      ],
      provideColorPresentations: () => [new vscode.ColorPresentation('B')],
    }),
    languages.registerDocumentSemanticTokensProvider(
      S,
      {
        provideDocumentSemanticTokens: () =>
          new vscode.SemanticTokens([0, -1, 1.7, NaN, 4294967297]),
      },
      new vscode.SemanticTokensLegend(['keyword']),
    ),
    languages.registerDocumentRangeSemanticTokensProvider(
      S,
      {
        provideDocumentRangeSemanticTokens: () =>
          new vscode.SemanticTokens(new Uint32Array([0, 0, 1, 1, 0])),
      },
      new vscode.SemanticTokensLegend(['comment', 'string']),
    ),
  );

  // Several providers for one feature: the first has nothing to say.
  for (const empty of [true, false]) {
    push(
      languages.registerSignatureHelpProvider(
        S,
        {
          provideSignatureHelp: () => {
            if (empty) return null;
            const help = new vscode.SignatureHelp();
            help.signatures.push(new vscode.SignatureInformation('second()'));
            return help;
          },
        },
        '(',
      ),
      languages.registerRenameProvider(S, {
        provideRenameEdits: () => {
          if (empty) return undefined;
          const edit = new vscode.WorkspaceEdit();
          edit.replace(Uri.parse('file:///work/doc.txt'), r(0, 0, 0, 1), 'second');
          return edit;
        },
      }),
      languages.registerLinkedEditingRangeProvider(S, {
        provideLinkedEditingRanges: () =>
          empty ? undefined : new vscode.LinkedEditingRanges([r(0, 0, 0, 1)]),
      }),
      languages.registerSelectionRangeProvider(S, {
        provideSelectionRanges: (document, positions) =>
          positions
            .map((p) =>
              empty && p.line === 1
                ? undefined
                : new vscode.SelectionRange(r(p.line, 0, p.line, 1)),
            )
            .filter(Boolean),
      }),
    );
  }

  // Code lenses and links: a provider whose resolve step throws, and a
  // command whose arguments cannot be sent.
  push(
    languages.registerCodeLensProvider(S, {
      provideCodeLenses: () => [
        new vscode.CodeLens(r(0, 0, 0, 1)),
        new vscode.CodeLens(r(1, 0, 1, 1), { command: 'big', title: 'Big', arguments: [10n] }),
        new vscode.CodeLens(r(2, 0, 2, 1), { command: 'ok', title: 'Ok' }),
      ],
      resolveCodeLens: () => {
        throw new Error('cannot resolve');
      },
    }),
    languages.registerInlineValuesProvider(S, {
      provideInlineValues: () => [
        new vscode.InlineValueVariableLookup(r(0, 0, 0, 1)),
        new vscode.InlineValueEvaluatableExpression(r(1, 0, 1, 1)),
      ],
    }),
    languages.registerInlineCompletionItemProvider(S, {
      provideInlineCompletionItems: () => [
        new vscode.InlineCompletionItem(undefined),
        new vscode.InlineCompletionItem('fine'),
      ],
    }),
  );

  // 1500 hierarchy items, each with data only the provider knows.
  const items = [];
  for (let i = 0; i < 1500; i++) {
    const item = new vscode.CallHierarchyItem(
      vscode.SymbolKind.Function,
      'item' + i,
      '',
      other,
      r(0, 0, 1, 0),
      r(0, 0, 0, 1),
    );
    item.data = 'secret' + i;
    items.push(item);
  }
  push(
    languages.registerCallHierarchyProvider(S, {
      prepareCallHierarchy: () => items,
      provideCallHierarchyIncomingCalls: (item) => [
        new vscode.CallHierarchyIncomingCall(
          new vscode.CallHierarchyItem(
            vscode.SymbolKind.Function,
            'caller:' + item.data,
            '',
            other,
            r(0, 0, 1, 0),
            r(0, 0, 0, 1),
          ),
          [r(0, 0, 0, 1)],
        ),
      ],
      provideCallHierarchyOutgoingCalls: () => [],
    }),
    // Registered last: the test waits for it.
    languages.registerTypeHierarchyProvider(S, {
      prepareTypeHierarchy: () => [],
      provideTypeHierarchySupertypes: () => [],
      provideTypeHierarchySubtypes: () => [],
    }),
  );
}

module.exports = { activate };
