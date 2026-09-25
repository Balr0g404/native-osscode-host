'use strict';

const vscode = require('vscode');
const { execFileSync } = require('child_process');

function activate(context) {
  const disposable = vscode.commands.registerCommand('childProcess.run', () => {
    // `node` rather than `process.execPath`: the host running this
    // extension may itself be Deno, whose CLI does not take `-e` the way
    // Node's does. `node` is guaranteed present (native-osscode-testkit's
    // own Node runtime needs it too).
    const output = execFileSync('node', ['-e', "process.stdout.write('child says hi')"], {
      encoding: 'utf8',
    });
    vscode.window.showInformationMessage(`child process output: ${output}`);
  });
  context.subscriptions.push(disposable);
}

function deactivate() {}

module.exports = { activate, deactivate };
