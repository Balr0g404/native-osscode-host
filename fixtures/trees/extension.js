'use strict';

// Two tree views, as a bookmarks or a tasks panel has.

const vscode = require('vscode');

const { TreeItem, TreeItemCollapsibleState } = vscode;

// As TypeScript compiles a class to ES5: many published extensions do.
function Simple(uri) {
  const self = TreeItem.call(this, uri) || this;
  self.contextValue = 'simple';
  return self;
}
Simple.prototype = Object.create(TreeItem.prototype);
Simple.prototype.constructor = Simple;
Simple.prototype.isSimple = () => true;

// Elements are the extension's own objects: the editor never sees them.
const plants = {
  trees: { name: 'trees', children: ['oak', 'elm'] },
  flowers: { name: 'flowers', children: ['rose', 'rose'] },
};
const leaves = new Map();
const leaf = (parent, index) => {
  const key = `${parent.name}/${index}`;
  if (!leaves.has(key)) leaves.set(key, { name: parent.children[index], parent });
  return leaves.get(key);
};

exports.activate = (context) => {
  const log = [];
  const changed = new vscode.EventEmitter();
  let fail = false;
  let resolutions = 0;

  const provider = {
    onDidChangeTreeData: changed.event,
    getChildren(element) {
      if (fail) throw new Error('no plants today');
      if (!element) return Object.values(plants);
      return Promise.resolve(element.children.map((_, index) => leaf(element, index)));
    },
    getParent: (element) => element.parent,
    getTreeItem(element) {
      if (element.children) {
        const item = new TreeItem(element.name, TreeItemCollapsibleState.Collapsed);
        item.id = element.name;
        item.description = `${element.children.length} plants`;
        item.iconPath = new vscode.ThemeIcon('folder', new vscode.ThemeColor('charts.green'));
        return item;
      }
      const item = new TreeItem({ label: element.name, highlights: [[0, 1]] });
      item.contextValue = 'plant';
      item.tooltip = 'plain *text*';
      item.iconPath = { light: context.asAbsolutePath('l.svg'), dark: vscode.Uri.file('/d.svg') };
      item.command = { command: 'garden.pick', title: 'Pick', arguments: [element, 7] };
      item.checkboxState = vscode.TreeItemCheckboxState.Unchecked;
      return item;
    },
  };
  const view = vscode.window.createTreeView('garden.plants', {
    treeDataProvider: provider,
    canSelectMany: true,
  });
  view.title = 'My plants';
  view.message = 'Spring';
  view.badge = { value: 4, tooltip: 'plants' };

  const simple = vscode.window.registerTreeDataProvider('garden.simple', {
    getChildren: () => [vscode.Uri.file('/w/dir/a.txt')],
    getTreeItem: (uri) => new Simple(uri),
    resolveTreeItem(item) {
      resolutions++;
      if (!item.isSimple() || !(item instanceof TreeItem)) throw new Error('not its class');
      item.tooltip = new vscode.MarkdownString('**resolved**');
      item.command = { command: 'garden.pick', title: 'Pick', arguments: [{ name: 'late' }] };
      return item;
    },
  });

  const names = (elements) => elements && elements.map((each) => each.name);
  const command = (name, run) =>
    context.subscriptions.push(vscode.commands.registerCommand(`garden.${name}`, run));
  context.subscriptions.push(
    view,
    view.onDidExpandElement(({ element }) => log.push(['expanded', element.name])),
    view.onDidCollapseElement(({ element }) => log.push(['collapsed', element.name])),
    view.onDidChangeSelection(({ selection }) =>
      log.push(['selected', names(selection), names(view.selection)]),
    ),
    view.onDidChangeVisibility(({ visible }) => log.push(['visible', visible, view.visible])),
    view.onDidChangeCheckboxState(({ items }) =>
      log.push(['checked', items.map(([element, state]) => [element.name, state])]),
    ),
  );
  command('pick', (element, number) => log.push(['picked', element.name, number ?? null]));
  command('water', (element, selected) => log.push(['watered', element.name, names(selected)]));
  command('sow', () => log.push(['sown']));
  command('cut', (element) => log.push(['cut', element.name]));
  command('log', () => ({ log: log.splice(0), resolutions }));
  command('change', async (what) => {
    switch (what) {
      case 'rename':
        plants.trees.children = ['oak', 'ash'];
        leaves.delete('trees/1');
        changed.fire(plants.trees);
        break;
      case 'flood':
        for (let i = 0; i < 100; i++) changed.fire();
        break;
      case 'huge':
        plants.trees.children = Array.from({ length: 30000 }, (_, i) => `tree ${i}`);
        leaves.clear();
        changed.fire();
        break;
      case 'fail':
        fail = true;
        break;
      case 'reveal':
        await view.reveal(leaf(plants.flowers, 1), { focus: true, expand: 9 });
        break;
      case 'dry':
        await vscode.commands.executeCommand('setContext', 'garden.dry', true);
        await vscode.commands.executeCommand('setContext', 'garden.ready', ['yes']);
        break;
      case 'rain':
        await vscode.commands.executeCommand('setContext', 'garden.dry', undefined);
        await vscode.commands.executeCommand('setContext', 'garden.ready', false);
        break;
      case 'focus':
        await vscode.commands.executeCommand('garden.simple.focus');
        break;
      case 'dispose':
        simple.dispose();
        break;
      case 'misuse':
        try {
          vscode.window.createTreeView('garden.nothing', {});
        } catch (error) {
          return error.message;
        }
    }
    return undefined;
  });
};
