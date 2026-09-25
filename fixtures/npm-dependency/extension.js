'use strict';

const vscode = require('vscode');
const { greet } = require('tiny-greeter');

function activate(context) {
  const disposable = vscode.commands.registerCommand('npmDependency.greet', () => {
    vscode.window.showInformationMessage(greet('native-osscode-host'));
  });
  context.subscriptions.push(disposable);
}

function deactivate() {}

module.exports = { activate, deactivate };
