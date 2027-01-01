'use strict';

// Starts when one of its commands is run, by the person or by an extension.

const vscode = require('vscode');

exports.activate = (context) => {
  context.subscriptions.push(
    vscode.commands.registerCommand('owner.add', (a, b) => a + b),
    vscode.commands.registerCommand('owner.nothing', () => {}),
    vscode.commands.registerCommand('owner.fail', () => {
      throw new Error('out of paint');
    }),
    vscode.commands.registerCommand('owner.paths', (uri, [nested]) => [
      uri instanceof vscode.Uri,
      uri.fsPath,
      nested.uri.fsPath,
    ]),
    vscode.commands.registerCommand('owner.askBack', (text) =>
      vscode.commands.executeCommand('caller.echo', text),
    ),
  );
};
