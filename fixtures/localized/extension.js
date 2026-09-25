'use strict';

const vscode = require('vscode');

function activate(context) {
  context.subscriptions.push(vscode.commands.registerCommand('localized.greet', () => {}));
}

module.exports = { activate };
