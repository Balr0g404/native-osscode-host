'use strict';

const vscode = require('vscode');

function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand('slowCommand.fast', () => {}),
    vscode.commands.registerCommand(
      'slowCommand.wait',
      () => new Promise((resolve) => setTimeout(resolve, 300)),
    ),
    vscode.commands.registerCommand(
      'slowCommand.long',
      () => new Promise((resolve) => setTimeout(resolve, 2000)),
    ),
    vscode.commands.registerCommand('slowCommand.hang', () => new Promise(() => {})),
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
