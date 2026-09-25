'use strict';

const vscode = require('vscode');
const path = require('path');

function activate(context) {
  const disposable = vscode.commands.registerCommand('nativeAddon.greet', () => {
    // build/Release is where node-gyp puts the compiled binary; there is no
    // build/Debug here since the fixture is only ever built in Release mode.
    const addon = require(path.join(__dirname, 'build', 'Release', 'addon.node'));
    vscode.window.showInformationMessage(addon.greet());
  });
  context.subscriptions.push(disposable);
}

function deactivate() {}

module.exports = { activate, deactivate };
