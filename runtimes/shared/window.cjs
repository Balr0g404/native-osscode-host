'use strict';

// The `vscode.window` part of the `vscode` shim (PLAN.md §29 M12), shared by
// the Node and Deno mini-hosts: messages, output channels, the active text
// editor, and the status bar objects extensions create.
//
// Output channels reach the editor (`append_output`). Status bar items and
// language status items are accepted and kept — an extension can set their
// text, command and colors — but not shown yet: there is no wire message
// for them. `TextEditor` is minimal: its document and `edit()`.

const { Disposable, EventEmitter, Range, TextEdit, WorkspaceEdit } = require('./workspace.cjs').classes;

const StatusBarAlignment = Object.freeze({ Left: 1, Right: 2 });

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
  let activeTextEditor;
  const activeEditorChanged = new EventEmitter();

  function editorFor(document) {
    return {
      document,
      selection: new Range(0, 0, 0, 0),
      selections: [new Range(0, 0, 0, 0)],
      edit(callback) {
        const builder = new TextEditorEdit();
        callback(builder);
        const edit = new WorkspaceEdit();
        edit.set(document.uri, builder.edits);
        return workspace.applyEdit(edit);
      },
    };
  }

  const message = (type) => (text) => {
    send({ type, message: text });
    return Promise.resolve(undefined);
  };

  const window = {
    showInformationMessage: message('show_information_message'),
    showWarningMessage: message('show_warning_message'),
    showErrorMessage: message('show_error_message'),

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
        const format = (value) => (value instanceof Error ? value.stack || value.message : typeof value === 'string' ? value : JSON.stringify(value));
        const level = (tag) => (message, ...args) => channel.appendLine(`[${tag}] ${[message, ...args].map(format).join(' ')}`);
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

    get activeTextEditor() {
      return activeTextEditor;
    },
    get visibleTextEditors() {
      return activeTextEditor ? [activeTextEditor] : [];
    },
    onDidChangeActiveTextEditor: activeEditorChanged.event,
  };

  // What the host tells us: which document the active editor shows.
  function handle(message) {
    if (message.type !== 'active_editor') {
      return false;
    }
    const document = message.uri && workspace.textDocuments.find((d) => d.uri.toString() === message.uri);
    activeTextEditor = document ? editorFor(document) : undefined;
    activeEditorChanged.fire(activeTextEditor);
    return true;
  }

  return { handle, api: { window, StatusBarAlignment, ThemeColor, ThemeIcon } };
};

module.exports.Disposable = Disposable;
