'use strict';

// Runs the commands of another extension (`fixtures/command-owner`).

const vscode = require('vscode');

exports.activate = (context) => {
  const call = async (command, ...args) => {
    try {
      // `null`: it returned nothing.
      return { returned: (await vscode.commands.executeCommand(command, ...args)) ?? null };
    } catch (error) {
      return { failed: error.message };
    }
  };
  context.subscriptions.push(
    vscode.commands.registerCommand('caller.call', call),
    vscode.commands.registerCommand('caller.callWithUri', (command, path) =>
      call(command, vscode.Uri.file(path), [{ uri: vscode.Uri.file(path) }]),
    ),
    vscode.commands.registerCommand('caller.echo', (text) => `${text}, said the caller`),
    vscode.commands.registerCommand('_caller.hidden', () => {}),
    vscode.commands.registerCommand('caller.list', (filter) => vscode.commands.getCommands(filter)),
  );
};
