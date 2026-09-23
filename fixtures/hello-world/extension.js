'use strict';

const vscode = require('vscode');

function activate(context) {
  const disposable = vscode.commands.registerCommand('helloWorld.sayHello', () => {
    vscode.window.showInformationMessage('Hello World!');
  });
  context.subscriptions.push(disposable);
}

function deactivate() {}

module.exports = { activate, deactivate };
