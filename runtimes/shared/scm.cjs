'use strict';

// Source control (`scm.createSourceControl`): the changes an extension lists,
// in groups, with a message to write and a command that commits them
// (`extHostSCM.ts` in src/vs/workbench/api/common). Editors that show tree
// views have all it takes to show that, so it is one: a view `osscode.scm` of
// each extension, whose first items are its source controls.

const nodePath = require('path');
const { EventEmitter } = require('./workspace.cjs').classes;

const VIEW = 'osscode.scm';

// What the menus of an item depend on (`scmMenus.ts`), read by the server:
// which kind it is, its source control, then the values of the keys of `when`.
const contextOf = (kind, { id, rootUri }, ...parts) =>
  [kind, id, rootUri, ...parts].map((part) => (part ? String(part) : '')).join('\n');

// `vscode.proposed.scmValidation` and `scmTextDocument` too: an extension that
// may not use them does not know of them.
class InputBox {
  #changed;
  #values = { value: '', placeholder: '', enabled: true, visible: true };
  #input = new EventEmitter();

  constructor(changed, { uri, say } = {}) {
    this.#changed = changed;
    this.onDidChange = this.#input.event;
    this.document = { uri, languageId: 'scminput', getText: () => this.value };
    this.showValidationMessage = (message, type) =>
      say(message && typeof message === 'object' ? message.value : message, type);
  }

  #set(name, value) {
    if (this.#values[name] === value) return;
    this.#values[name] = value;
    this.#changed();
    if (name === 'value') this.#input.fire(value);
  }

  get value() {
    return this.#values.value;
  }
  set value(value) {
    this.#set('value', value === undefined || value === null ? '' : String(value));
  }
  get placeholder() {
    return this.#values.placeholder;
  }
  set placeholder(value) {
    this.#set('placeholder', String(value || ''));
  }
  get enabled() {
    return this.#values.enabled;
  }
  set enabled(value) {
    this.#set('enabled', !!value);
  }
  get visible() {
    return this.#values.visible;
  }
  set visible(value) {
    this.#set('visible', !!value);
  }
}

module.exports = function createScm(api) {
  const controls = [];
  const changes = new EventEmitter();
  let view;
  let telling = false;

  const count = (control) =>
    control.count === undefined || control.count === null
      ? control.groups.reduce((total, group) => total + group.resourceStates.length, 0)
      : Number(control.count) || 0;

  // An extension changes several things in a row.
  function changed() {
    if (telling) return;
    telling = true;
    Promise.resolve().then(() => {
      telling = false;
      if (!view) return;
      const total = controls.reduce((sum, { control }) => sum + count(control), 0);
      view.badge = total ? { value: total, tooltip: `${total} changes` } : undefined;
      changes.fire();
    });
  }

  /** An object whose `fields` tell when they are set. */
  function observed(target, fields, after) {
    for (const [name, initial] of Object.entries(fields)) {
      let current = initial;
      Object.defineProperty(target, name, {
        enumerable: true,
        get: () => current,
        set(value) {
          const before = current;
          current = value;
          if (after) after(name, value, before);
          changed();
        },
      });
    }
    return target;
  }

  /** What commits, and what the extension proposes to do next if it is not that. */
  function commandsOf({ acceptInputCommand: accept, actionButton: button }) {
    const next = button && button.enabled !== false && button.command;
    return [accept, next && (!accept || next.command !== accept.command) && next].filter(Boolean);
  }

  function childrenOf({ kind, entry, group }) {
    if (kind === 'group') {
      const ids = new Map();
      return group.resourceStates.map((state) => {
        // The same file may be there twice.
        const name = `${entry.key}/${group.id}/${state.resourceUri}`;
        const seen = ids.get(name) || 0;
        ids.set(name, seen + 1);
        return { kind: 'state', entry, group, state, id: seen ? `${name}#${seen}` : name };
      });
    }
    if (kind !== 'control') return [];
    const { control } = entry;
    return [
      ...(control.inputBox.visible ? [{ kind: 'input', entry }] : []),
      ...commandsOf(control).map((command) => ({ kind: 'command', entry, command })),
      ...control.groups
        .filter((each) => !each.hideWhenEmpty || each.resourceStates.length)
        .map((each) => ({ kind: 'group', entry, group: each })),
    ];
  }

  async function writeMessage({ inputBox, label }) {
    if (!inputBox.enabled) return;
    const value = await api.window.showInputBox({
      value: inputBox.value,
      prompt: `${label}: message`,
      // `{0}` is the keys that commit, which are the editor's.
      placeHolder: inputBox.placeholder.replace(/\s*(\([^()]*\{0\}[^()]*\)|\{0\})/g, ''),
    });
    if (value !== undefined) inputBox.value = value;
  }

  function describe(element) {
    const { kind, entry, group, state } = element;
    const { control, key } = entry;
    const { None, Expanded } = api.TreeItemCollapsibleState;
    const item = (label, id, more) =>
      Object.assign(new api.TreeItem(label, more.collapsibleState || None), { id }, more);
    switch (kind) {
      case 'control':
        return item(control.label, key, {
          collapsibleState: Expanded,
          description: control.rootUri && nodePath.basename(control.rootUri.fsPath),
          tooltip: control.rootUri && control.rootUri.fsPath,
          contextValue: contextOf('scmProvider', control, control.contextValue),
        });
      case 'input':
        return item(control.inputBox.value || 'Message', `${key}/input`, {
          iconPath: new api.ThemeIcon('edit'),
          description: control.inputBox.value ? undefined : 'none written',
          command: { command: 'osscode.scm.input', run: () => writeMessage(control) },
        });
      case 'command': {
        const { title, command, arguments: args, tooltip } = element.command;
        return item(title || 'Commit', `${key}/command/${command}`, {
          iconPath: new api.ThemeIcon('check'),
          tooltip,
          command: { command, arguments: args },
        });
      }
      case 'group':
        return item(group.label, `${key}/${group.id}`, {
          collapsibleState: Expanded,
          description: String(group.resourceStates.length),
          contextValue: contextOf('scmResourceGroup', control, group.id, group.contextValue),
        });
      default: {
        const { decorations = {}, resourceUri, command, contextValue } = state;
        const icon = (theme) => (decorations[theme] || {}).iconPath || decorations.iconPath;
        const folder = nodePath.dirname(api.workspace.asRelativePath(resourceUri, false));
        return item(nodePath.basename(resourceUri.fsPath), element.id, {
          resourceUri,
          description: folder === '.' ? undefined : folder,
          tooltip: decorations.tooltip || resourceUri.fsPath,
          iconPath: icon('light') && icon('dark') && { light: icon('light'), dark: icon('dark') },
          contextValue: contextOf('scmResourceState', control, group.id, contextValue),
          command,
        });
      }
    }
  }

  // What the command of a menu is given (`scmViewPane.ts`).
  function argumentsOf(element, selected) {
    switch (element.kind) {
      case 'group':
        return [element.group];
      case 'state': {
        const states = selected.filter((each) => each.kind === 'state').map((each) => each.state);
        return states.includes(element.state) ? states : [element.state];
      }
      default:
        return [element.entry.control];
    }
  }

  function show() {
    if (view) return;
    view = api.window.createTreeView(VIEW, {
      canSelectMany: true,
      argumentsOf,
      treeDataProvider: {
        onDidChangeTreeData: changes.event,
        getChildren: (element) =>
          element ? childrenOf(element) : controls.map((entry) => ({ kind: 'control', entry })),
        getTreeItem: describe,
      },
    });
    view.title = 'Source Control';
  }

  let made = 0;
  function createSourceControl(id, label, rootUri) {
    const entry = { key: `${id}/${made++}` };
    let bar = [];
    const showStatus = (commands) => {
      bar.forEach((item) => item.dispose());
      bar = (commands || []).map((command, index) => {
        const item = api.window.createStatusBarItem(
          `${VIEW}.${entry.key}.${index}`,
          api.StatusBarAlignment.Left,
          100 - index,
        );
        Object.assign(item, { text: command.title, tooltip: command.tooltip, command });
        item.show();
        return item;
      });
    };
    const control = observed(
      {
        id,
        label,
        rootUri,
        inputBox: new InputBox(changed, {
          uri: api.Uri.from({ scheme: 'vscode-scm', path: `${id}/${entry.key}/input` }),
          say: (message, type) =>
            [
              api.window.showErrorMessage,
              api.window.showWarningMessage,
              api.window.showInformationMessage,
            ][type || 0](String(message)),
        }),
        // The one the person works with: the first.
        get selected() {
          return controls[0] === entry;
        },
        onDidChangeSelection: new EventEmitter().event,
        createResourceGroup(groupId, groupLabel) {
          const group = observed(
            {
              id: groupId,
              dispose() {
                entry.control.groups = entry.control.groups.filter((each) => each !== group);
                changed();
              },
            },
            {
              label: groupLabel,
              hideWhenEmpty: undefined,
              contextValue: undefined,
              resourceStates: [],
            },
          );
          entry.control.groups.push(group);
          changed();
          return group;
        },
        dispose() {
          const at = controls.indexOf(entry);
          if (at < 0) return;
          controls.splice(at, 1);
          showStatus([]);
          if (controls.length) {
            changed();
          } else {
            view.dispose();
            view = undefined;
          }
        },
      },
      {
        count: undefined,
        quickDiffProvider: undefined,
        commitTemplate: undefined,
        acceptInputCommand: undefined,
        statusBarCommands: undefined,
        actionButton: undefined,
        contextValue: undefined,
      },
      (name, value, before) => {
        if (name === 'statusBarCommands') showStatus(value);
        // A template is the message until one is written.
        if (name === 'commitTemplate' && [before || '', ''].includes(control.inputBox.value)) {
          control.inputBox.value = value;
        }
      },
    );
    Object.defineProperty(control, 'groups', { value: [], writable: true, enumerable: false });
    entry.control = control;
    controls.push(entry);
    show();
    changed();
    return control;
  }

  const none = new InputBox(() => {});
  return {
    createSourceControl,
    // Deprecated: that of the extension's last source control.
    get inputBox() {
      const last = controls[controls.length - 1];
      return last ? last.control.inputBox : none;
    },
  };
};
