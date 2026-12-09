'use strict';

const vscode = require('vscode');

// Everything the extension sees is reported as a JSON information message,
// so the Rust test can assert on it.
function report(kind, data) {
  vscode.window.showInformationMessage(JSON.stringify({ kind, ...data }));
}

// Writes straight to file descriptor 1, the protocol channel, as a hostile
// runtime would: `process.stdout.write` goes to stderr in the host. The pipe
// may be non-blocking, so a full pipe (EAGAIN) is retried until the host has
// read enough of it.
function writeToProtocolChannel(text) {
  const fs = require('fs');
  let rest = Buffer.from(text);
  while (rest.length > 0) {
    try {
      rest = rest.subarray(fs.writeSync(1, rest));
    } catch (error) {
      if (error.code !== 'EAGAIN') throw error;
    }
  }
}

const labelOf = (item) => (typeof item === 'string' ? item : item.label);

function activate(context) {
  const { window, workspace, commands, env } = vscode;
  const uris = (list) => list.map((uri) => uri.toString());

  context.subscriptions.push(
    commands.registerCommand('ui.quickPick', async () => {
      const items = [
        'alpha',
        { label: 'sep', kind: vscode.QuickPickItemKind.Separator },
        { label: 'beta', description: 'second', detail: 'the second one' },
      ];
      const chosen = await window.showQuickPick(items, {
        title: 'Pick one',
        placeHolder: 'type here',
      });
      report('quickPick', {
        chosen: chosen === undefined ? null : labelOf(chosen),
        sameObject: chosen === items[2],
      });
    }),
    commands.registerCommand('ui.quickPickMany', async () => {
      const chosen = await window.showQuickPick(Promise.resolve(['a', 'b', 'c']), {
        canPickMany: true,
      });
      report('quickPickMany', { chosen: chosen === undefined ? null : chosen });
    }),
    // Does not wait: the command returns at once, the report comes with the answer.
    commands.registerCommand('ui.quickPickLater', () => {
      window
        .showQuickPick(['x', 'y'])
        .then((chosen) =>
          report('quickPickLater', { chosen: chosen === undefined ? null : chosen }),
        );
    }),
    // A hostile runtime: raw `ask` lines, the same id over and over.
    commands.registerCommand('ui.floodAsks', () => {
      const lines = [];
      for (let i = 0; i < 300; i++) {
        lines.push(
          JSON.stringify({
            type: 'ask',
            ask_id: 7,
            ask: { kind: 'open_external', uri: 'https://example.com/' + i },
          }),
        );
      }
      for (let i = 0; i < 300; i++) {
        lines.push(
          JSON.stringify({
            type: 'ask',
            ask_id: 1000 + i,
            ask: { kind: 'open_external', uri: 'https://example.com/d' + i },
          }),
        );
      }
      writeToProtocolChannel(lines.join('\n') + '\n');
    }),
    // show(), hide(), show() again: the first answer must not leak into the second.
    commands.registerCommand('ui.staleQuickPick', () => {
      const pick = window.createQuickPick();
      const events = [];
      pick.onDidAccept(() =>
        events.push('accept:' + pick.selectedItems.map((i) => i.label).join(',')),
      );
      pick.onDidHide(() => events.push('hide'));
      pick.items = [{ label: 'old' }];
      pick.show();
      pick.hide();
      pick.items = [{ label: 'new1' }, { label: 'new2' }];
      pick.show();
      globalThis.stalePick = { events };
    }),
    commands.registerCommand('ui.staleReport', () =>
      report('stale', { events: globalThis.stalePick.events }),
    ),
    commands.registerCommand('ui.createQuickPick', () => {
      const pick = window.createQuickPick();
      pick.title = 'Created';
      pick.items = [{ label: 'one' }, { label: 'two' }];
      const events = [];
      pick.onDidChangeSelection((items) =>
        events.push('selection:' + items.map((i) => i.label).join(',')),
      );
      pick.onDidAccept(() =>
        events.push('accept:' + pick.selectedItems.map((i) => i.label).join(',')),
      );
      pick.onDidHide(() => {
        events.push('hide');
        report('createQuickPick', { events });
        pick.dispose();
      });
      pick.show();
    }),
    commands.registerCommand('ui.openDialog', async () => {
      const files = await window.showOpenDialog({
        canSelectMany: true,
        canSelectFolders: false,
        openLabel: 'Choose',
        filters: { Text: ['txt', 'md'] },
      });
      report('openDialog', { files: files === undefined ? null : uris(files) });
    }),
    commands.registerCommand('ui.saveDialog', async () => {
      const file = await window.showSaveDialog({
        defaultUri: vscode.Uri.file('/work/out.txt'),
        saveLabel: 'Write',
      });
      report('saveDialog', { file: file === undefined ? null : file.toString() });
    }),
    commands.registerCommand('ui.showDocument', async (uri, line) => {
      try {
        const editor = await window.showTextDocument(vscode.Uri.parse(uri), {
          selection: new vscode.Range(line, 0, line, 3),
          preview: false,
        });
        report('showDocument', { shown: editor.document.uri.toString() });
      } catch (error) {
        report('showDocument', { error: error.message });
      }
    }),
    commands.registerCommand('ui.openExternal', async (target) => {
      report('openExternal', { opened: await env.openExternal(vscode.Uri.parse(target)) });
    }),
    commands.registerCommand('ui.state', () => {
      report('state', {
        visible: window.visibleTextEditors.map((e) => e.document.uri.toString()),
        tabs: window.tabGroups.all.map((g) =>
          g.tabs.map((t) => ({
            label: t.label,
            uri: t.input ? t.input.uri.toString() : null,
            active: t.isActive,
            dirty: t.isDirty,
          })),
        ),
        activeGroup: window.tabGroups.activeTabGroup.isActive,
        active: window.activeTextEditor ? window.activeTextEditor.document.uri.toString() : null,
      });
    }),

    // The theme the editor shows: extensions (Catppuccin) ask for it when they
    // activate, and listen for it to change.
    commands.registerCommand('ui.colorTheme', () => {
      const subscription = window.onDidChangeActiveColorTheme(() => {});
      report('colorTheme', {
        kind: window.activeColorTheme.kind,
        dark: window.activeColorTheme.kind === vscode.ColorThemeKind.Dark,
        names: Object.keys(vscode.ColorThemeKind),
        disposable: typeof subscription.dispose === 'function',
      });
      subscription.dispose();
    }),

    window.onDidChangeVisibleTextEditors((editors) =>
      report('visible', { visible: editors.map((e) => e.document.uri.toString()) }),
    ),
    window.tabGroups.onDidChangeTabs((e) =>
      report('tabs', {
        opened: e.opened.map((t) => t.label),
        closed: e.closed.map((t) => t.label),
        changed: e.changed.map((t) => t.label),
      }),
    ),

    workspace.onDidCreateFiles((e) => report('created', { files: uris(e.files) })),
    workspace.onDidDeleteFiles((e) => report('deleted', { files: uris(e.files) })),
    workspace.onDidRenameFiles((e) =>
      report('renamed', { files: e.files.map((f) => [f.oldUri.toString(), f.newUri.toString()]) }),
    ),

    // Rename listeners answer with a workspace edit (update an import) and a
    // second one that fails: only the first counts.
    workspace.onWillRenameFiles((e) => {
      const edit = new vscode.WorkspaceEdit();
      edit.replace(
        vscode.Uri.parse('file:///work/app/index.js'),
        new vscode.Range(0, 8, 0, 11),
        './' + e.files[0].newUri.path.split('/').pop(),
      );
      e.waitUntil(Promise.resolve(edit));
      e.waitUntil(Promise.reject(new Error('ignored')));
    }),
    workspace.onWillCreateFiles((e) => {
      const edit = new vscode.WorkspaceEdit();
      edit.createFile(vscode.Uri.parse('file:///work/app/created.log'), { ignoreIfExists: true });
      e.waitUntil(edit);
    }),
    workspace.onWillDeleteFiles(() => {
      // Never calls waitUntil: contributes nothing.
    }),
    // A listener that never answers must not cost the others their edits.
    workspace.onWillSaveTextDocument((e) => e.waitUntil(new Promise(() => {}))),
    workspace.onWillSaveTextDocument((e) => {
      e.waitUntil(
        Promise.resolve([
          vscode.TextEdit.insert(new vscode.Position(0, 0), `// saved (reason ${e.reason})\n`),
        ]),
      );
    }),
  );
}

module.exports = { activate };
