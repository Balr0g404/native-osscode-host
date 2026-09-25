'use strict';

const vscode = require('vscode');
const fs = require('fs');
const path = require('path');

// A real `require.extensions` hook, registered by the extension itself
// (not by the host) — proves the runtime lets extension code, not just the
// host, intercept module loading.
require.extensions['.txt'] = (module, filename) => {
  module.exports = fs.readFileSync(filename, 'utf8').trim();
};

function activate(context) {
  const disposable = vscode.commands.registerCommand('moduleHooks.greet', () => {
    const greeting = require(path.join(__dirname, 'greeting.txt'));
    vscode.window.showInformationMessage(greeting);
  });
  context.subscriptions.push(disposable);
}

function deactivate() {}

module.exports = { activate, deactivate };
