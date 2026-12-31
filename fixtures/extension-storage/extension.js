'use strict';

// Keeps a value in each of the places an ExtensionContext offers, and
// reports what it finds there.

const vscode = require('vscode');

exports.activate = (context) => {
  const register = (name, callback) =>
    context.subscriptions.push(vscode.commands.registerCommand(name, callback));

  register('storage.report', async () => ({
    global: context.globalState.get('value', null),
    globalKeys: context.globalState.keys(),
    workspace: context.workspaceState.get('value', null),
    secret: (await context.secrets.get('value')) ?? null,
    globalStorage: context.globalStorageUri.fsPath,
    storage: context.storageUri ? context.storageUri.fsPath : null,
  }));
  // Not awaited: an update made just before the runtime stops is kept too.
  register('storage.set', (value, key = 'value') => {
    context.globalState.update(key, value ?? undefined);
    context.workspaceState.update(key, value ?? undefined);
    context.secrets.store(key, String(value));
  });
  register('storage.cyclic', async () => {
    const cyclic = {};
    cyclic.self = cyclic;
    return context.globalState.update('cyclic', cyclic).then(
      () => 'stored',
      () => 'refused',
    );
  });
};
