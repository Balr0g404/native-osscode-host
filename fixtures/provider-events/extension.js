'use strict';

const vscode = require('vscode');
const { languages, workspace, commands, EventEmitter, Uri } = vscode;

function report(kind, data) {
  vscode.window.showInformationMessage(JSON.stringify({ kind, ...data }));
}

function activate(context) {
  const lenses = new EventEmitter();
  const hints = new EventEmitter();
  const tokens = new EventEmitter();
  const folding = new EventEmitter();
  const virtualChanged = new EventEmitter();
  let counter = 1;
  const legend = new vscode.SemanticTokensLegend(['word']);

  const lensRegistration = languages.registerCodeLensProvider('plaintext', {
    onDidChangeCodeLenses: lenses.event,
    provideCodeLenses: () => [],
  });
  context.subscriptions.push(
    lensRegistration,
    languages.registerInlayHintsProvider('plaintext', {
      onDidChangeInlayHints: hints.event,
      provideInlayHints: () => [],
    }),
    languages.registerDocumentSemanticTokensProvider(
      'plaintext',
      { onDidChangeSemanticTokens: tokens.event, provideDocumentSemanticTokens: () => undefined },
      legend,
    ),
    languages.registerFoldingRangeProvider('plaintext', {
      onDidChangeFoldingRanges: folding.event,
      provideFoldingRanges: () => [],
    }),
    workspace.registerTextDocumentContentProvider('virt', {
      onDidChange: virtualChanged.event,
      provideTextDocumentContent: (uri) => `content of ${uri.path} #${counter}`,
    }),
    languages.onDidChangeDiagnostics((e) =>
      report('diagnostics', { uris: e.uris.map((u) => u.toString()) }),
    ),
    workspace.onDidChangeTextDocument((e) =>
      report('changed', {
        uri: e.document.uri.toString(),
        text: e.document.getText(),
        version: e.document.version,
      }),
    ),
    workspace.onDidOpenTextDocument(
      (d) =>
        d.uri.scheme === 'virt' &&
        report('opened', { uri: d.uri.toString(), text: d.getText(), languageId: d.languageId }),
    ),

    commands.registerCommand('events.fire', () => {
      // Several changes in one turn are one message.
      lenses.fire();
      lenses.fire();
      hints.fire();
      tokens.fire();
      folding.fire();
    }),
    commands.registerCommand('events.diagnostics', () => {
      const collection = languages.createDiagnosticCollection('t');
      const a = Uri.file('/work/a.txt');
      const b = Uri.file('/work/b.txt');
      const diagnostic = new vscode.Diagnostic(new vscode.Range(0, 0, 0, 1), 'x');
      collection.set(a, [diagnostic]);
      collection.set([
        [a, [diagnostic]],
        [b, [diagnostic]],
      ]);
      collection.delete(b);
      collection.clear();
      collection.dispose();
    }),
    commands.registerCommand('events.openVirtual', async () => {
      const document = await workspace.openTextDocument(Uri.parse('virt:/doc'));
      report('read', {
        text: document.getText(),
        open: workspace.textDocuments.some((d) => d === document),
      });
    }),
    commands.registerCommand('events.changeVirtual', () => {
      counter += 1;
      virtualChanged.fire(Uri.parse('virt:/doc'));
    }),
    commands.registerCommand('events.dispose', () => lensRegistration.dispose()),

    // A content provider that starts failing, and one that fires without a uri:
    // the runtime must survive both.
    commands.registerCommand('events.failing', async () => {
      const emitter = new EventEmitter();
      let broken = false;
      context.subscriptions.push(
        workspace.registerTextDocumentContentProvider('flaky', {
          onDidChange: emitter.event,
          provideTextDocumentContent: () => {
            if (broken) throw new Error('provider broke');
            return 'fine';
          },
        }),
      );
      await workspace.openTextDocument(Uri.parse('flaky:/a'));
      broken = true;
      emitter.fire(Uri.parse('flaky:/a'));
      emitter.fire(); // no uri at all
      await new Promise((resolve) => setTimeout(resolve, 50));
      report('survived', {});
    }),
    // A provider whose change event throws when subscribed to is not registered.
    commands.registerCommand('events.registerBroken', () => {
      try {
        languages.registerCodeLensProvider('plaintext', {
          get onDidChangeCodeLenses() {
            return () => {
              throw new Error('cannot subscribe');
            };
          },
          provideCodeLenses: () => [],
        });
        report('registerBroken', { threw: false });
      } catch (error) {
        report('registerBroken', { threw: true, message: error.message });
      }
    }),
    // The same provider object registered twice: disposing one registration
    // leaves the other.
    commands.registerCommand('events.twice', async () => {
      const provider = { provideTextDocumentContent: () => 'twice' };
      const first = workspace.registerTextDocumentContentProvider('dup', provider);
      workspace.registerTextDocumentContentProvider('dup', provider);
      first.dispose();
      const document = await workspace.openTextDocument(Uri.parse('dup:/a'));
      report('twice', { text: document.getText() });
    }),
    commands.registerCommand('events.textOf', (uri) => {
      const document = workspace.textDocuments.find((d) => d.uri.toString() === uri);
      report('textOf', {
        text: document && document.getText(),
        version: document && document.version,
      });
    }),
  );
}

module.exports = { activate };
