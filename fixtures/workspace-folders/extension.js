'use strict';

const vscode = require('vscode');

function activate(context) {
  const events = [];

  context.subscriptions.push(
    vscode.workspace.onDidChangeWorkspaceFolders((e) => {
      const added = e.added.map((f) => f.name).join(',');
      const removed = e.removed.map((f) => f.name).join(',');
      events.push(`added:${added}|removed:${removed}`);
    }),
    vscode.commands.registerCommand('workspaceFolders.report', () => {
      const folders = vscode.workspace.workspaceFolders;
      const summary = folders
        ? folders.map((f) => `${f.index}:${f.name}:${f.uri.toString()}`).join(';')
        : 'none';
      vscode.window.showInformationMessage(`folders:${summary}`);
      vscode.window.showInformationMessage(`events:${events.join(';')}`);
      const match = vscode.workspace.getWorkspaceFolder(vscode.Uri.parse('file:///root/src/a.js'));
      vscode.window.showInformationMessage(`match:${match ? match.name : 'none'}`);
    }),
    // Separate from `report`: proves `getWorkspaceFolder`'s longest-match
    // rule against a *nested* folder, independent of the two folders'
    // push order (both are exercised by the Rust test using this).
    vscode.commands.registerCommand('workspaceFolders.reportNested', () => {
      const match = vscode.workspace.getWorkspaceFolder(
        vscode.Uri.parse('file:///root/nested/x.js'),
      );
      vscode.window.showInformationMessage(`nestedMatch:${match ? match.name : 'none'}`);
    }),
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
