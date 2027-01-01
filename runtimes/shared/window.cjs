'use strict';

// The `vscode.window` part of the `vscode` shim (docs/PLAN.md §29 M12), shared by
// the Node and Deno mini-hosts: messages, output channels, the active text
// editor, and the status bar objects extensions create.
//
// Output channels reach the editor (`append_output`). Status bar items and
// language status items are accepted and kept — an extension can set their
// text, command and colors — but not shown yet: there is no wire message
// for them. `TextEditor` has its document, `edit()`, `setDecorations()`,
// `selections` and `options`; the editor does not say what is scrolled into
// view, so `visibleRanges` is the whole document: what an extension computes
// for it is right wherever the person looks.

const createAsker = require('./ask.cjs');
const createDecorations = require('./decorations.cjs');
const { Disposable, EventEmitter, Position, Range, Selection, TextEdit, WorkspaceEdit, Uri } =
  require('./workspace.cjs').classes;

const QuickPickItemKind = Object.freeze({
  Separator: -1,
  Default: 0,
  [-1]: 'Separator',
  0: 'Default',
});

class TabInputText {
  constructor(uri) {
    this.uri = uri;
  }
}

// `showQuickPick` takes strings and objects; what is shown is the label.
function quickPickItemToWire(item) {
  if (typeof item === 'string') {
    return { label: item };
  }
  const wire = {
    label: String(item.label),
    picked: !!item.picked,
    separator: item.kind === QuickPickItemKind.Separator,
  };
  if (item.description !== undefined) wire.description = String(item.description);
  if (item.detail !== undefined) wire.detail = String(item.detail);
  return wire;
}

function filtersToWire(filters) {
  return Object.entries(filters || {}).map(([name, extensions]) => ({
    name,
    extensions: [...extensions],
  }));
}

// A QuickPick object (`createQuickPick`): its state is plain properties; the
// editor shows it on `show()` and answers once, so it accepts or hides.
class QuickPick {
  constructor(asker) {
    this._asker = asker;
    this._events = {};
    for (const name of [
      'DidChangeValue',
      'DidAccept',
      'DidHide',
      'DidChangeSelection',
      'DidChangeActive',
      'DidTriggerButton',
      'DidTriggerItemButton',
    ]) {
      this._events[name] = new EventEmitter();
      this['on' + name] = this._events[name].event;
    }
    Object.assign(this, {
      title: undefined,
      step: undefined,
      totalSteps: undefined,
      value: '',
      placeholder: undefined,
      buttons: [],
      items: [],
      canSelectMany: false,
      matchOnDescription: false,
      matchOnDetail: false,
      keepScrollPosition: false,
      activeItems: [],
      selectedItems: [],
      enabled: true,
      busy: false,
      ignoreFocusOut: false,
      sortByLabel: true,
    });
    this._shown = false;
    this._session = 0;
  }

  show() {
    if (this._shown) {
      return;
    }
    this._shown = true;
    // An answer belongs to the `show()` that asked: after hide() and
    // another show() the first one's answer is stale.
    const session = ++this._session;
    const items = [...this.items];
    this._asker
      .ask({
        kind: 'quick_pick',
        items: items.map(quickPickItemToWire),
        can_pick_many: this.canSelectMany,
        title: this.title,
        placeholder: this.placeholder,
      })
      .then((answer) => {
        if (!this._shown || session !== this._session) {
          return;
        }
        const chosen = ((answer && answer.indices) || [])
          .map((index) => items[index])
          .filter((item) => item !== undefined);
        if (chosen.length) {
          this.selectedItems = chosen;
          this.activeItems = chosen;
          this._events.DidChangeSelection.fire(chosen);
          this._events.DidAccept.fire(undefined);
        }
        this.hide();
      });
  }

  hide() {
    if (this._shown) {
      this._shown = false;
      this._events.DidHide.fire(undefined);
    }
  }

  dispose() {
    this.hide();
    for (const emitter of Object.values(this._events)) {
      emitter.dispose();
    }
  }
}

// An InputBox object (`createInputBox`): `show()` asks the editor once; the
// answer is the value, then `onDidAccept` fires, and it hides. A handler that
// sets `validationMessage` keeps it open: the question is asked again.
class InputBox {
  constructor(askInput) {
    this._askInput = askInput;
    this._events = {};
    for (const name of ['DidChangeValue', 'DidAccept', 'DidHide', 'DidTriggerButton']) {
      this._events[name] = new EventEmitter();
      this['on' + name] = this._events[name].event;
    }
    Object.assign(this, {
      title: undefined,
      step: undefined,
      totalSteps: undefined,
      value: '',
      placeholder: undefined,
      password: false,
      buttons: [],
      prompt: undefined,
      validationMessage: undefined,
      enabled: true,
      busy: false,
      ignoreFocusOut: false,
    });
    this._shown = false;
    this._session = 0;
  }

  show() {
    if (this._shown) {
      return;
    }
    this._shown = true;
    const session = ++this._session;
    (async () => {
      for (let round = 0; round < 20 && this._shown && session === this._session; round++) {
        const text = await this._askInput(this, this.validationMessage);
        if (!this._shown || session !== this._session || text === undefined) {
          break;
        }
        this.validationMessage = undefined;
        if (text !== this.value) {
          this.value = text;
          this._events.DidChangeValue.fire(text);
        }
        this._events.DidAccept.fire(undefined);
        if (!this.validationMessage) {
          break;
        }
      }
      this.hide();
    })();
  }

  hide() {
    if (this._shown) {
      this._shown = false;
      this._events.DidHide.fire(undefined);
    }
  }

  dispose() {
    this.hide();
    for (const emitter of Object.values(this._events)) {
      emitter.dispose();
    }
  }
}

const StatusBarAlignment = Object.freeze({ Left: 1, Right: 2 });
// `vscode.ColorThemeKind`.
const ColorThemeKind = Object.freeze({ Light: 1, Dark: 2, HighContrast: 3, HighContrastLight: 4 });

class ThemeColor {
  constructor(id) {
    this.id = id;
  }
}

class ThemeIcon {
  constructor(id, color) {
    this.id = id;
    this.color = color;
  }
}

// `vscode.TextEditorSelectionChangeKind`, by its name on the wire.
const SELECTION_CHANGE_KINDS = { keyboard: 1, mouse: 2, command: 3 };
// What a message to the editor holds (VS Code stops at 10,000 cursors).
const MAX_SELECTIONS = 8000;

const sameSelections = (a, b) =>
  a.length === b.length &&
  a.every((each, i) => each.anchor.isEqual(b[i].anchor) && each.active.isEqual(b[i].active));

const positionToWire = ({ line, character }) => ({ line, character });

// What `TextEditor.edit` hands its callback: edits are collected, then
// applied together as one workspace edit.
class TextEditorEdit {
  constructor() {
    this.edits = [];
  }

  replace(location, value) {
    const range = location.start ? location : new Range(location, location);
    this.edits.push(new TextEdit(range, value));
  }

  insert(position, value) {
    this.edits.push(TextEdit.insert(position, value));
  }

  delete(location) {
    this.edits.push(TextEdit.delete(location));
  }

  setEndOfLine() {}
}

module.exports = function createWindowApi(send, workspace) {
  const asker = createAsker(send);
  const decorations = createDecorations(send);
  let activeTextEditor;
  let visibleUris = null; // null: the editor never said; only the active one is visible
  let tabGroupList = [];
  const activeEditorChanged = new EventEmitter();
  // The editor does not tell the runtime which theme is on yet: a dark one, and
  // the event that would announce a change, for the extensions that listen.
  const colorThemeChanged = new EventEmitter();
  const activeColorTheme = Object.freeze({ kind: ColorThemeKind.Dark });
  const visibleEditorsChanged = new EventEmitter();
  const selectionChanged = new EventEmitter();
  const tabsChanged = new EventEmitter();
  const tabGroupsChanged = new EventEmitter();
  const editors = new Map(); // by document uri: one TextEditor per document
  const accepters = new WeakMap(); // by TextEditor: takes the cursors the editor reports

  function editorFor(document) {
    const key = document.uri.toString();
    const known = editors.get(key);
    if (known && known.document === document) {
      return known;
    }
    // `editor.tabSize` and the like, until the extension assigns others: they
    // are its own view, the editor is not told.
    const assigned = {};

    // As in VS Code (extHostTextEditor.ts, `_trySetSelection`): what an
    // extension assigns is what it reads back at once, and the event comes
    // when the editor says its cursors moved.
    let selections = [new Selection(0, 0, 0, 0)];
    let reported = selections;
    let moving = false;
    let moveAgain = false;
    async function moveCursors() {
      if (moving) {
        // One question at a time; the last position assigned wins.
        moveAgain = true;
        return;
      }
      moving = true;
      do {
        moveAgain = false;
        if (editors.get(key) !== editor) break; // closed
        await asker.ask({
          kind: 'select',
          uri: key,
          selections: selections.slice(0, MAX_SELECTIONS).map(({ anchor, active }) => ({
            anchor: positionToWire(document.validatePosition(anchor)),
            active: positionToWire(document.validatePosition(active)),
          })),
        });
      } while (moveAgain);
      moving = false;
    }

    const editor = {
      document,
      get options() {
        const settings = workspace.getConfiguration('editor', document);
        return {
          tabSize: settings.get('tabSize'),
          indentSize: settings.get('tabSize'),
          insertSpaces: settings.get('insertSpaces'),
          ...assigned,
        };
      },
      set options(value) {
        Object.assign(assigned, value);
      },
      get visibleRanges() {
        return [document.validateRange(new Range(0, 0, document.lineCount, 0))];
      },
      setDecorations(type, ranges) {
        // Not once the document is closed, as VS Code's disposed editors.
        if (editors.get(key) === editor) {
          decorations.set(editor, type, ranges);
        }
      },
      get selection() {
        return selections[0];
      },
      set selection(value) {
        if (!(value instanceof Selection)) {
          throw new Error('Illegal argument: selection');
        }
        selections = [value];
        moveCursors();
      },
      get selections() {
        return selections;
      },
      set selections(value) {
        if (!Array.isArray(value) || value.some((each) => !(each instanceof Selection))) {
          throw new Error('Illegal argument: selections');
        }
        selections = value.length ? value : [new Selection(0, 0, 0, 0)];
        moveCursors();
      },
      // The editor shows the cursor an extension moves; it does not scroll to
      // another place.
      revealRange() {},
      edit(callback) {
        const builder = new TextEditorEdit();
        callback(builder);
        const edit = new WorkspaceEdit();
        edit.set(document.uri, builder.edits);
        return workspace.applyEdit(edit);
      },
    };
    editors.set(key, editor);
    accepters.set(editor, (next, kind) => {
      const changed = !sameSelections(reported, next);
      selections = next;
      // A copy: the extension may change the array it is given.
      reported = [...next];
      if (changed) {
        selectionChanged.fire({ textEditor: editor, selections: next, kind });
      }
    });
    return editor;
  }

  function documentOf(target) {
    const uri = typeof target === 'string' ? Uri.file(target) : target.uri || target;
    return workspace.textDocuments.find((document) => document.uri.toString() === uri.toString());
  }

  function visibleEditors() {
    if (visibleUris === null) {
      return activeTextEditor ? [activeTextEditor] : [];
    }
    return visibleUris
      .map((uri) => workspace.textDocuments.find((d) => d.uri.toString() === uri))
      .filter(Boolean)
      .map(editorFor);
  }

  // A closed document leaves no editor behind (nor an active one).
  workspace.onDidCloseTextDocument((document) => {
    editors.delete(document.uri.toString());
    if (activeTextEditor && activeTextEditor.document === document) {
      activeTextEditor = undefined;
      activeEditorChanged.fire(undefined);
    }
  });

  const tabKey = (tab) => (tab.input ? tab.input.uri.toString() : 'label:' + tab.label);
  const tabState = (tab) =>
    `${tab.isActive}|${tab.isDirty}|${tab.isPinned}|${tab.isPreview}|${tab.label}`;

  const tabGroups = {
    get all() {
      return tabGroupList;
    },
    get activeTabGroup() {
      return (
        tabGroupList.find((group) => group.isActive) ||
        tabGroupList[0] || { tabs: [], isActive: true, viewColumn: 1, activeTab: undefined }
      );
    },
    onDidChangeTabs: tabsChanged.event,
    onDidChangeTabGroups: tabGroupsChanged.event,
  };

  // `show*Message(message, [options], ...items)`. Without items (and not
  // modal) it is a notification and resolves at once; with items, the editor
  // is asked and the chosen item comes back (the very object given).
  const message =
    (type, severity) =>
    (text, ...rest) => {
      let options = {};
      if (
        rest.length &&
        rest[0] !== null &&
        typeof rest[0] === 'object' &&
        typeof rest[0].title !== 'string'
      ) {
        options = rest.shift();
      }
      const items = rest.filter((item) => item !== undefined && item !== null);
      if (items.length === 0 && !options.modal) {
        send({ type, message: text });
        return Promise.resolve(undefined);
      }
      return asker
        .ask({
          kind: 'message',
          severity,
          message: String(text),
          detail: options.detail === undefined ? undefined : String(options.detail),
          modal: !!options.modal,
          items: items.map((item) => (typeof item === 'string' ? item : String(item.title))),
        })
        .then((answer) => {
          const index = ((answer && answer.indices) || [])[0];
          return index === undefined ? undefined : items[index];
        });
    };

  // One round of an input box: the typed text, or `undefined` when dismissed.
  async function askInput(fields, validationMessage) {
    const answer = await asker.ask({
      kind: 'input_box',
      title: fields.title,
      prompt: fields.prompt,
      value: fields.value,
      placeholder: fields.placeHolder === undefined ? fields.placeholder : fields.placeHolder,
      password: !!fields.password,
      validation_message: validationMessage,
    });
    return answer && typeof answer.text === 'string' ? answer.text : undefined;
  }

  const MAX_INPUT_ROUNDS = 20;

  const window = {
    showInformationMessage: message('show_information_message', 'information'),
    showWarningMessage: message('show_warning_message', 'warning'),
    showErrorMessage: message('show_error_message', 'error'),

    // `validateInput` runs on the answer; an error asks again with its
    // message (the editor does not call it while typing).
    async showInputBox(options = {}) {
      let current = options;
      let validation;
      for (let round = 0; round < MAX_INPUT_ROUNDS; round++) {
        const text = await askInput(current, validation);
        if (text === undefined || !options.validateInput) {
          return text;
        }
        const problem = await options.validateInput(text);
        if (!problem) {
          return text;
        }
        const severity = typeof problem === 'object' ? problem.severity : 3; // InputBoxValidationSeverity.Error
        if (severity !== undefined && severity !== 3) {
          return text;
        }
        validation = typeof problem === 'string' ? problem : problem.message;
        current = { ...options, value: text };
      }
      return undefined;
    },

    createInputBox: () => new InputBox(askInput),

    // With `{ log: true }` it is a `LogOutputChannel`: leveled lines, each
    // written as `[level] message`.
    createOutputChannel(name, options) {
      const append = (text) => send({ type: 'append_output', channel: name, text: String(text) });
      const channel = {
        name,
        append,
        appendLine: (line) => append(line + '\n'),
        replace: (text) => append(text),
        clear() {},
        show() {},
        hide() {},
        dispose() {},
      };
      if (options && typeof options === 'object' && options.log) {
        const format = (value) =>
          value instanceof Error
            ? value.stack || value.message
            : typeof value === 'string'
              ? value
              : JSON.stringify(value);
        const level =
          (tag) =>
          (message, ...args) =>
            channel.appendLine(`[${tag}] ${[message, ...args].map(format).join(' ')}`);
        Object.assign(channel, {
          logLevel: 2, // LogLevel.Info
          onDidChangeLogLevel: new EventEmitter().event,
          trace: level('trace'),
          debug: level('debug'),
          info: level('info'),
          warn: level('warning'),
          error: level('error'),
        });
      }
      return channel;
    },

    // Both overloads: (alignment?, priority?) and (id, alignment?, priority?).
    createStatusBarItem(idOrAlignment, alignmentOrPriority, priority) {
      const named = typeof idOrAlignment === 'string';
      return {
        id: named ? idOrAlignment : undefined,
        alignment: (named ? alignmentOrPriority : idOrAlignment) || StatusBarAlignment.Left,
        priority: named ? priority : alignmentOrPriority,
        name: undefined,
        text: '',
        tooltip: undefined,
        color: undefined,
        backgroundColor: undefined,
        command: undefined,
        visible: false,
        show() {
          this.visible = true;
        },
        hide() {
          this.visible = false;
        },
        dispose() {
          this.visible = false;
        },
      };
    },

    createTextEditorDecorationType: (options) => decorations.createType(options),
    get activeTextEditor() {
      return activeTextEditor;
    },
    get visibleTextEditors() {
      return visibleEditors();
    },
    onDidChangeActiveTextEditor: activeEditorChanged.event,
    get activeColorTheme() {
      return activeColorTheme;
    },
    onDidChangeActiveColorTheme: colorThemeChanged.event,
    onDidChangeVisibleTextEditors: visibleEditorsChanged.event,
    onDidChangeTextEditorSelection: selectionChanged.event,
    tabGroups,

    // Items are strings or objects, or a promise of them. Resolves with the
    // chosen item (the very object given), with an array of them when
    // `canPickMany`, and with `undefined` when nothing was chosen.
    async showQuickPick(itemsOrPromise, options = {}) {
      const items = [...(await itemsOrPromise)];
      const answer = await asker.ask({
        kind: 'quick_pick',
        items: items.map(quickPickItemToWire),
        can_pick_many: !!options.canPickMany,
        title: options.title,
        placeholder: options.placeHolder,
      });
      const chosen = ((answer && answer.indices) || [])
        .map((index) => items[index])
        .filter((item) => item !== undefined);
      if (chosen.length === 0) {
        return undefined;
      }
      return options.canPickMany ? chosen : chosen[0];
    },

    createQuickPick: () => new QuickPick(asker),

    async showOpenDialog(options = {}) {
      const answer = await asker.ask({
        kind: 'open_dialog',
        can_select_files: options.canSelectFiles !== false,
        can_select_folders: !!options.canSelectFolders,
        can_select_many: !!options.canSelectMany,
        default_uri: options.defaultUri && options.defaultUri.toString(),
        title: options.title,
        open_label: options.openLabel,
        filters: filtersToWire(options.filters),
      });
      const uris = ((answer && answer.uris) || []).map((uri) => Uri.parse(uri));
      return uris.length ? uris : undefined;
    },

    async showSaveDialog(options = {}) {
      const answer = await asker.ask({
        kind: 'save_dialog',
        default_uri: options.defaultUri && options.defaultUri.toString(),
        title: options.title,
        save_label: options.saveLabel,
        filters: filtersToWire(options.filters),
      });
      return answer && answer.uris && answer.uris.length ? Uri.parse(answer.uris[0]) : undefined;
    },

    // Only documents the editor has opened can be shown (as for
    // `openTextDocument`). The second argument is a column or an options
    // object; only `selection`, `preserveFocus` and `preview` are passed on.
    async showTextDocument(target, columnOrOptions, preserveFocus) {
      const document = documentOf(target);
      if (!document) {
        throw new Error(
          `cannot show ${(target.uri || target).toString()}: only documents the editor has opened are available`,
        );
      }
      const options = columnOrOptions && typeof columnOrOptions === 'object' ? columnOrOptions : {};
      const answer = await asker.ask({
        kind: 'show_document',
        uri: document.uri.toString(),
        selection: options.selection && {
          start: {
            line: options.selection.start.line,
            character: options.selection.start.character,
          },
          end: { line: options.selection.end.line, character: options.selection.end.character },
        },
        preserve_focus: !!(options.preserveFocus !== undefined
          ? options.preserveFocus
          : preserveFocus),
        preview: options.preview !== false,
      });
      if (!answer || !answer.done) {
        throw new Error(`the editor could not show ${document.uri.toString()}`);
      }
      const editor = editorFor(document);
      if (options.selection) {
        const { start, end } = document.validateRange(options.selection);
        accepters.get(editor)([new Selection(start, end)], undefined);
      }
      return editor;
    },
  };

  function tabGroupFrom(wire, index) {
    const group = {
      isActive: !!wire.active,
      viewColumn: index + 1,
      tabs: [],
      activeTab: undefined,
    };
    group.tabs = wire.tabs.map((tab) => ({
      label: tab.label,
      group,
      input: tab.uri ? new TabInputText(Uri.parse(tab.uri)) : undefined,
      isActive: !!tab.active,
      isDirty: !!tab.dirty,
      isPinned: !!tab.pinned,
      isPreview: !!tab.preview,
    }));
    group.activeTab = group.tabs.find((tab) => tab.isActive);
    return group;
  }

  // A tab's identity for diffing: its group, what it shows, and which of
  // the identical ones it is (the same file twice in a group).
  function identify(groups) {
    const result = new Map();
    groups.forEach((group, index) => {
      const seen = new Map();
      for (const tab of group.tabs) {
        const base = `${index}|${tabKey(tab)}`;
        const n = seen.get(base) || 0;
        seen.set(base, n + 1);
        result.set(`${base}|${n}`, tab);
      }
    });
    return result;
  }

  function changeTabs(wireGroups) {
    const before = tabGroupList;
    tabGroupList = wireGroups.map(tabGroupFrom);
    const oldTabs = identify(before);
    const newTabs = identify(tabGroupList);
    const opened = [...newTabs].filter(([key]) => !oldTabs.has(key)).map(([, tab]) => tab);
    const closed = [...oldTabs].filter(([key]) => !newTabs.has(key)).map(([, tab]) => tab);
    const changed = [...newTabs]
      .filter(([key, tab]) => oldTabs.has(key) && tabState(oldTabs.get(key)) !== tabState(tab))
      .map(([, tab]) => tab);
    if (opened.length || closed.length || changed.length) {
      tabsChanged.fire({ opened, closed, changed });
    }
    const groupsOpened = tabGroupList.slice(before.length);
    const groupsClosed = before.slice(tabGroupList.length);
    if (groupsOpened.length || groupsClosed.length) {
      tabGroupsChanged.fire({ opened: groupsOpened, closed: groupsClosed, changed: [] });
    }
  }

  // What the host tells us. Returns whether it handled the message.
  function handle(message) {
    if (asker.handle(message)) {
      return true;
    }
    switch (message.type) {
      case 'active_editor': {
        const document =
          message.uri && workspace.textDocuments.find((d) => d.uri.toString() === message.uri);
        activeTextEditor = document ? editorFor(document) : undefined;
        activeEditorChanged.fire(activeTextEditor);
        return true;
      }
      case 'selections': {
        const document = workspace.textDocuments.find((d) => d.uri.toString() === message.uri);
        if (document && message.selections.length) {
          const at = ({ line, character }) =>
            document.validatePosition(new Position(line, character));
          accepters.get(editorFor(document))(
            message.selections.map(({ anchor, active }) => new Selection(at(anchor), at(active))),
            SELECTION_CHANGE_KINDS[message.kind],
          );
        }
        return true;
      }
      case 'visible_editors': {
        const before = visibleEditors();
        visibleUris = message.uris;
        const after = visibleEditors();
        if (before.length !== after.length || before.some((editor, i) => editor !== after[i])) {
          visibleEditorsChanged.fire(after);
        }
        return true;
      }
      case 'tabs':
        changeTabs(message.groups);
        return true;
      default:
        return false;
    }
  }

  return {
    handle,
    asker,
    api: {
      window,
      StatusBarAlignment,
      ColorThemeKind,
      ThemeColor,
      ThemeIcon,
      QuickPickItemKind,
      TabInputText,
    },
  };
};

module.exports.Disposable = Disposable;
