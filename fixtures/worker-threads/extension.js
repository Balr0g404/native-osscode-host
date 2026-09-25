'use strict';

const vscode = require('vscode');
const path = require('path');
const { Worker } = require('worker_threads');

function activate(context) {
  const disposable = vscode.commands.registerCommand('workerThreads.run', () => {
    return new Promise((resolve, reject) => {
      const worker = new Worker(path.join(__dirname, 'worker.js'));
      worker.once('message', (message) => {
        vscode.window.showInformationMessage(message);
        worker.terminate().then(resolve, reject);
      });
      worker.once('error', reject);
    });
  });
  context.subscriptions.push(disposable);
}

function deactivate() {}

module.exports = { activate, deactivate };
