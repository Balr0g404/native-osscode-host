'use strict';

// Status bar items and progress, as linters and Git extensions show them.

const vscode = require('vscode');

exports.activate = (context) => {
  const clicks = [];
  const item = vscode.window.createStatusBarItem(
    'status.main',
    vscode.StatusBarAlignment.Right,
    10.5,
  );
  item.name = 'Main';
  item.text = '$(check) fine';
  item.tooltip = new vscode.MarkdownString('**all** fine');
  item.color = new vscode.ThemeColor('charts.green');
  // Live objects: they stay in this process.
  item.command = { command: 'status.click', title: 'Click', arguments: [{ self: () => 'me' }] };
  item.show();

  let finish;
  const wait = () => new Promise((resolve) => (finish = resolve));
  const progress = (options, task) => vscode.window.withProgress(options, task);

  const runs = {
    clicks: () => clicks,
    change() {
      // Told once, as it is at the end.
      for (let i = 0; i <= 100; i++) item.text = `${i}%`;
      item.command = undefined;
      item.tooltip = 'plain';
      item.backgroundColor = new vscode.ThemeColor('statusBarItem.errorBackground');
    },
    hide: () => item.hide(),
    dispose() {
      item.dispose();
      item.text = 'gone';
      item.show();
    },
    message: () => void vscode.window.setStatusBarMessage('saved', 300),
    quick: () =>
      progress({ location: vscode.ProgressLocation.Window, title: 'Quick' }, async () => 1),
    start() {
      const options = {
        location: vscode.ProgressLocation.Notification,
        title: 'Indexing',
        cancellable: true,
      };
      progress(options, async (report, token) => {
        token.onCancellationRequested(() => {
          clicks.push('cancelled');
          finish();
        });
        report.report({ increment: 10 });
        report.report({ increment: 15, message: 'a.js' });
        await wait();
      }).then(() => clicks.push('done'));
    },
    async report() {
      let tell;
      progress({ location: { viewId: 'some.view' } }, async (report) => {
        tell = report;
        await wait();
      });
      setTimeout(() => tell.report({ message: 'two', increment: 200 }), 250);
      setTimeout(() => finish(), 300);
    },
    fail: () =>
      progress({ location: vscode.ProgressLocation.Window }, () => {
        throw new Error('no progress');
      }).catch((error) => error.message),
  };
  context.subscriptions.push(
    item,
    vscode.commands.registerCommand('status.click', (argument) => clicks.push(argument.self())),
    vscode.commands.registerCommand('status.run', (what) => runs[what]()),
  );
};
