'use strict';

const fs = require('fs');
const net = require('net');
const path = require('path');
const { execFileSync } = require('child_process');
const { Worker } = require('worker_threads');
const vscode = require('vscode');

const attempts = (context) => ({
  read: (file) => fs.readFileSync(file, 'utf8'),
  'read through the API': async (file) =>
    Buffer.from(await vscode.workspace.fs.readFile(vscode.Uri.file(file))).toString(),
  write: (file) => fs.writeFileSync(file, 'written'),
  run: () => execFileSync('node', ['-e', "process.stdout.write('ran')"], { encoding: 'utf8' }),
  worker: () =>
    new Promise((resolve, reject) => {
      const worker = new Worker(path.join(__dirname, 'worker.js'));
      worker.on('message', resolve);
      worker.on('error', reject);
    }),
  connect: (port) =>
    new Promise((resolve, reject) => {
      const socket = net.connect(port, '127.0.0.1', () => {
        socket.destroy();
        resolve('connected');
      });
      socket.on('error', reject);
    }),
  import: (url) => import(url).then(() => 'imported'),
  'keep state': async () => {
    await context.globalState.update('kept', true);
    const folder = context.globalStorageUri.fsPath;
    fs.writeFileSync(path.join(folder, 'file'), 'kept');
    return folder;
  },
  edit: async (file) => {
    const edit = new vscode.WorkspaceEdit();
    edit.insert(vscode.Uri.file(file), new vscode.Position(0, 0), 'edited');
    return vscode.workspace.applyEdit(edit);
  },
});

function activate(context) {
  const all = attempts(context);
  context.subscriptions.push(
    vscode.commands.registerCommand('permissions.try', async (what, argument) => {
      try {
        return { done: (await all[what](argument)) ?? null };
      } catch (error) {
        return { refused: `${error.code || error.name}: ${error.message}` };
      }
    }),
  );
}

module.exports = { activate };
