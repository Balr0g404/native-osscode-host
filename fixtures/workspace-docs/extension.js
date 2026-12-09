'use strict';

const vscode = require('vscode');

// Everything the extension sees is reported as a JSON information message,
// so the Rust test can assert on it.
function report(kind, data) {
  vscode.window.showInformationMessage(JSON.stringify({ kind, ...data }));
}

function describe(document) {
  return {
    uri: document.uri.toString(),
    fsPath: document.uri.fsPath,
    languageId: document.languageId,
    version: document.version,
    isDirty: document.isDirty,
    lineCount: document.lineCount,
    text: document.getText(),
  };
}

function activate(context) {
  const { workspace, commands } = vscode;
  context.subscriptions.push(
    workspace.onDidOpenTextDocument((document) => report('open', describe(document))),
    workspace.onDidChangeTextDocument((event) =>
      report('change', {
        ...describe(event.document),
        changes: event.contentChanges.map((c) => ({
          start: [c.range.start.line, c.range.start.character],
          end: [c.range.end.line, c.range.end.character],
          rangeOffset: c.rangeOffset,
          rangeLength: c.rangeLength,
          text: c.text,
        })),
      }),
    ),
    workspace.onDidSaveTextDocument((document) => report('save', describe(document))),
    workspace.onDidCloseTextDocument((document) =>
      report('close', { uri: document.uri.toString(), isClosed: document.isClosed }),
    ),
    workspace.onDidChangeWorkspaceFolders((event) =>
      report('folders', {
        added: event.added.map((f) => f.name),
        removed: event.removed.map((f) => f.name),
      }),
    ),

    commands.registerCommand('workspaceDocs.report', () => {
      const [first] = workspace.textDocuments;
      report('state', {
        documents: workspace.textDocuments.map((d) => d.uri.toString()),
        folders: (workspace.workspaceFolders || []).map((f) => f.uri.toString()),
        relative: first ? workspace.asRelativePath(first.uri) : null,
        folderOfFirst:
          first && workspace.getWorkspaceFolder(first.uri)
            ? workspace.getWorkspaceFolder(first.uri).name
            : null,
      });
    }),

    // Inserts a line at the top of the first document and, once applyEdit
    // resolves, reports what the document looks like then.
    commands.registerCommand('workspaceDocs.edit', async () => {
      const [first] = workspace.textDocuments;
      const edit = new vscode.WorkspaceEdit();
      edit.insert(first.uri, new vscode.Position(0, 0), '// edited\n');
      const applied = await workspace.applyEdit(edit);
      report('edit', { applied, text: first.getText(), version: first.version });
    }),

    // Positions, ranges and offsets on a document with CRLF, astral
    // characters and combining marks.
    commands.registerCommand('workspaceDocs.positions', () => {
      const document = workspace.textDocuments[0];
      const end = document.positionAt(document.getText().length);
      report('positions', {
        lineCount: document.lineCount,
        eol: document.eol,
        end: [end.line, end.character],
        offsetOfLine1: document.offsetAt(new vscode.Position(1, 0)),
        clamped: (({ line, character }) => [line, character])(
          document.validatePosition(new vscode.Position(0, 2)),
        ),
        line1: document.lineAt(1).text,
        range: document.getText(new vscode.Range(0, 0, 0, 3)),
      });
    }),

    commands.registerCommand('workspaceDocs.uris', () => {
      const uri = vscode.Uri.file('/tmp/a b/é.txt');
      report('uris', {
        string: uri.toString(),
        roundTrip: vscode.Uri.parse(uri.toString()).path,
        drive: vscode.Uri.parse('file:///c%3A/Users/Ann/x.txt').path,
        withFragment: uri.with({ fragment: 'L3' }).toString(),
      });
    }),
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
