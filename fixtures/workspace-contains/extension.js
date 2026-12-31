const vscode = require('vscode');

function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand('workspaceContains.alive', () => 'alive'),
  );
}

module.exports = { activate };
