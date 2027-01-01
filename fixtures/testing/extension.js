'use strict';

// A test framework: in a file `*.sums`, `# name` begins a group and
// `1 + 1 = 2` is a test.

const vscode = require('vscode');

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

exports.activate = (context) => {
  const controller = vscode.tests.createTestController('sums', 'Sums');
  context.subscriptions.push(controller);
  const wrongs = []; // the errors of wrong calls
  const attempt = (wrong) => {
    try {
      wrong();
    } catch (error) {
      wrongs.push(error.message);
    }
  };
  const handled = [];

  const read = (document) => {
    if (!document.uri.path.endsWith('.sums')) return;
    const id = document.uri.toString();
    let file = controller.items.get(id);
    if (!file) {
      file = controller.createTestItem(id, document.uri.path.split('/').pop(), document.uri);
      file.canResolveChildren = true;
      controller.items.add(file);
    }
    const groups = [];
    let group;
    document
      .getText()
      .split('\n')
      .forEach((text, line) => {
        const range = new vscode.Range(line, 0, line, text.length);
        if (text.startsWith('#')) {
          group = controller.createTestItem(text, text.slice(2), document.uri);
          group.range = range;
          groups.push(group);
        } else if (group && text.includes('=')) {
          const test = controller.createTestItem(text, text, document.uri);
          test.range = range;
          test.sortText = String(line).padStart(4, '0');
          if (text.startsWith('0')) test.tags = [new vscode.TestTag('slow')];
          group.children.add(test);
        }
      });
    file.children.replace(groups);
  };

  controller.resolveHandler = async (item) => {
    handled.push(item ? item.label : 'all');
    if (!item) vscode.workspace.textDocuments.forEach(read);
  };
  controller.refreshHandler = async () => {
    handled.push('refresh');
    controller.items.replace([]);
    vscode.workspace.textDocuments.forEach(read);
  };
  context.subscriptions.push(
    vscode.workspace.onDidOpenTextDocument(read),
    vscode.workspace.onDidChangeTextDocument(({ document }) => read(document)),
  );

  const run = async (request, token) => {
    handled.push([
      request.profile.label,
      (request.include || ['all']).map((item) => item.label || item),
      request.exclude.map((item) => item.label),
    ]);
    const run = controller.createTestRun(request, 'sums');
    await vscode.commands.executeCommand('testing.showMostRecentOutput');
    const excluded = new Set(request.exclude);
    const queue = [];
    const walk = (item) => {
      if (excluded.has(item)) return;
      if (item.children.size) item.children.forEach(walk);
      else if (item.label.includes('=')) queue.push(item);
    };
    (request.include || [...controller.items].map(([, item]) => item)).forEach(walk);
    queue.forEach((test) => run.enqueued(test));
    for (const test of queue) {
      if (token.isCancellationRequested) break;
      run.started(test);
      const [sum, said] = test.label.split(' = ');
      if (said === 'wait') {
        await new Promise((resolve) => token.onCancellationRequested(resolve));
        continue;
      }
      await sleep(1);
      const [a, b] = sum.split(' + ').map(Number);
      run.appendOutput(`${sum} is ${a + b}\r\n`, undefined, test);
      if (said === '?') run.skipped(test);
      else if (said === 'x') run.errored(test, new vscode.TestMessage('not a number'));
      else if (a + b === Number(said)) run.passed(test, 12);
      else run.failed(test, vscode.TestMessage.diff('Wrong sum', String(a + b), said), 3);
    }
    run.end();
    attempt(() => run.passed(queue[0])); // too late: nothing happens
  };
  controller.createRunProfile('Run', vscode.TestRunProfileKind.Run, run, true);
  const slow = controller.createRunProfile(
    'Slow',
    vscode.TestRunProfileKind.Run,
    () => {
      throw new Error('too slow');
    },
    false,
    new vscode.TestTag('slow'),
  );

  const actions = {
    handled: () => handled.splice(0),
    wrongs: () => {
      const other = vscode.tests.createTestController('other', 'Other');
      attempt(() => controller.items.add({ id: 'made up' }));
      attempt(() => controller.items.add(other.createTestItem('theirs', 'theirs')));
      const twice = controller.createTestItem('twice', 'twice');
      attempt(() => controller.items.replace([twice, twice]));
      attempt(() => controller.createTestItem('a\0b', 'nul'));
      attempt(() => vscode.tests.createTestController('sums', 'Again'));
      other.dispose();
      return wrongs.splice(0);
    },
    // A test belongs to one group at a time.
    parents: () => {
      const [one, two, test] = ['one', 'two', 'test'].map((id) =>
        controller.createTestItem(id, id),
      );
      one.children.add(test);
      two.children.add(test);
      controller.items.add(one);
      const result = [one.children.size, test.parent.id, one.parent === undefined];
      controller.items.delete('one');
      return result;
    },
    // A run nobody asked for, with a test of its own.
    own: () => {
      const item = controller.createTestItem('own', 'own = 1');
      controller.items.add(item);
      const run = controller.createTestRun(new vscode.TestRunRequest([item]), 'by itself');
      run.failed(
        item,
        Array.from({ length: 30 }, (_, i) => new vscode.TestMessage(`${i}${'x'.repeat(60000)}`)),
      );
      run.end();
    },
    outdate: () => controller.invalidateTestResults(),
    rename: () => {
      controller.label = 'Additions';
      slow.dispose();
    },
    dispose: () => controller.dispose(),
  };
  context.subscriptions.push(
    vscode.commands.registerCommand('testing.run', (what) => actions[what]()),
  );
};
