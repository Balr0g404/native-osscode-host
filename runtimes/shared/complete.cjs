'use strict';

const { killGroup, trackGroup } = require('./process-groups.cjs');

// The rest of the `vscode` API surface (docs/PLAN.md): what `workspace.cjs`,
// `languages.cjs`, `window.cjs` and `environment.cjs` leave out. Installed
// by both mini-hosts after the main shim, before the generated data classes.
//
// Three kinds of members, and the difference matters to the compatibility
// report (only what `SHIM_APIS` lists counts as supported):
//
// * Real: it does what VS Code's does, in the runtime or with a message to
//   the editor (`findFiles`, file watchers, `openTextDocument` from disk,
//   `l10n`, `authentication`, `tasks`, terminals as headless shells, a test
//   controller's bookkeeping...).
// * Accepted: it exists so that an extension starts and its own logic keeps
//   working, but nothing is shown by the editor (tree views, webviews, SCM,
//   debug, notebooks, chat): the objects work, no one sees them.
// * Absent: anything else; calling it throws.

const childProcess = require('child_process');
const { Disposable, EventEmitter, Uri } = require('./workspace.cjs').classes;
const classes = require('./classes.cjs');
const createL10n = require('./l10n.cjs');
const createAuthentication = require('./authentication.cjs');
const createTasks = require('./tasks.cjs');
const addFiles = require('./files.cjs');
const commandResult = require('./command-result.cjs');

const MAX_TERMINALS = 32;
const NEVER_CANCELLED = Object.freeze({
  isCancellationRequested: false,
  onCancellationRequested: new EventEmitter().event,
});

const noop = () => {};
const disposable = () => new Disposable(noop);
// An event that never fires.
const never = () => new EventEmitter().event;

// ---------------------------------------------------------------- terminals

// A terminal is a shell the runtime starts, headless: `sendText` writes to
// its input, its output goes to an output channel named after it. Enough to
// run commands an extension asks for; not a TTY (no colors, no prompts).
function createTerminals(send) {
  const terminals = [];
  const opened = new EventEmitter();
  const closed = new EventEmitter();

  function create(nameOrOptions, shellPath, shellArgs) {
    if (terminals.length >= MAX_TERMINALS) {
      throw new Error(`too many terminals are open (${MAX_TERMINALS})`);
    }
    const options =
      typeof nameOrOptions === 'object' && nameOrOptions !== null
        ? nameOrOptions
        : { name: nameOrOptions, shellPath, shellArgs };
    const name = options.name || 'Terminal';
    const channel = `Terminal: ${name}`;
    const write = (text) => send({ type: 'append_output', channel, text: String(text) });
    let child;
    let pty;
    const terminal = {
      name,
      creationOptions: Object.freeze({ ...options }),
      exitStatus: undefined,
      state: Object.freeze({ isInteractedWith: false }),
      shellIntegration: undefined,
      processId: Promise.resolve(undefined),
      sendText(text, shouldExecute = true) {
        const line = shouldExecute ? `${text}\n` : String(text);
        if (pty && pty.handleInput) pty.handleInput(line);
        else if (child && child.stdin.writable) child.stdin.write(line);
      },
      show() {},
      hide() {},
      dispose() {
        if (child) killGroup(child, 'SIGTERM');
        if (pty && pty.close) pty.close();
        finish(undefined, 'Extension');
      },
    };
    let done = false;
    function finish(code, reason) {
      if (done) return;
      done = true;
      terminal.exitStatus = Object.freeze({ code, reason: reason === 'Extension' ? 4 : 2 });
      const at = terminals.indexOf(terminal);
      if (at >= 0) terminals.splice(at, 1);
      closed.fire(terminal);
    }
    if (options.pty) {
      pty = options.pty;
      if (pty.onDidWrite) pty.onDidWrite(write);
      if (pty.onDidClose) pty.onDidClose((code) => finish(code));
      Promise.resolve().then(() => pty.open(undefined));
    } else {
      // The person's shell; on Windows the system's command interpreter,
      // quiet (/q: no prompt, no echo of the lines it is sent).
      const windows = process.platform === 'win32';
      const executable =
        options.shellPath ||
        (windows ? process.env.ComSpec || 'cmd.exe' : process.env.SHELL || '/bin/sh');
      const shellArgs = options.shellArgs || (windows && !options.shellPath ? ['/d', '/q'] : []);
      child = childProcess.spawn(executable, shellArgs, {
        cwd: options.cwd && (typeof options.cwd === 'string' ? options.cwd : options.cwd.fsPath),
        env: { ...process.env, ...(options.env || {}) },
        stdio: ['pipe', 'pipe', 'pipe'],
        detached: process.platform !== 'win32', // its own process group, so that what it started goes with it
      });
      trackGroup(child);
      terminal.processId = new Promise((resolve) => {
        child.on('spawn', () => resolve(child.pid));
        child.on('error', () => resolve(undefined));
      });
      child.stdout.on('data', write);
      child.stderr.on('data', write);
      child.stdin.on('error', noop);
      child.on('error', (error) => {
        write(`${error.message}\n`);
        finish(undefined);
      });
      child.on('close', (code) => finish(code === null ? undefined : code));
    }
    terminals.push(terminal);
    opened.fire(terminal);
    return terminal;
  }

  return { create, terminals, opened, closed };
}

// ------------------------------------------------------------------- tests

class TestItemCollection {
  constructor(parent) {
    this._items = new Map();
    this._parent = parent;
  }

  get size() {
    return this._items.size;
  }

  replace(items) {
    this._items.clear();
    for (const item of items) this.add(item);
  }

  forEach(callback, thisArg) {
    for (const item of this._items.values()) callback.call(thisArg, item, this);
  }

  add(item) {
    item.parent = this._parent;
    this._items.set(item.id, item);
  }

  delete(id) {
    this._items.delete(id);
  }

  get(id) {
    return this._items.get(id);
  }

  [Symbol.iterator]() {
    return [...this._items.entries()][Symbol.iterator]();
  }
}

function createTestController(send, id, label) {
  const channel = `Tests: ${label}`;
  const controller = {
    id,
    label,
    items: new TestItemCollection(undefined),
    refreshHandler: undefined,
    resolveHandler: undefined,
    createRunProfile(profileLabel, kind, runHandler, isDefault, tag, supportsContinuousRun) {
      return {
        label: profileLabel,
        kind,
        isDefault: !!isDefault,
        tag,
        supportsContinuousRun: !!supportsContinuousRun,
        runHandler,
        onDidChangeDefault: never(),
        configureHandler: undefined,
        loadDetailedCoverage: undefined,
        loadDetailedCoverageForTest: undefined,
        dispose: noop,
      };
    },
    createTestItem(itemId, itemLabel, uri) {
      const item = {
        id: itemId,
        uri,
        parent: undefined,
        tags: [],
        canResolveChildren: false,
        busy: false,
        label: itemLabel,
        description: undefined,
        sortText: undefined,
        range: undefined,
        error: undefined,
      };
      item.children = new TestItemCollection(item);
      return item;
    },
    createTestRun(request, name, persist = true) {
      const ended = new EventEmitter();
      return {
        name,
        token: NEVER_CANCELLED,
        isPersisted: !!persist,
        enqueued: noop,
        started: noop,
        skipped: noop,
        failed: noop,
        errored: noop,
        passed: noop,
        appendOutput(output) {
          send({ type: 'append_output', channel, text: String(output) });
        },
        addCoverage: noop,
        end() {
          ended.fire(undefined);
        },
        onDidDispose: ended.event,
      };
    },
    invalidateTestResults: noop,
    dispose: noop,
  };
  return controller;
}

// ---------------------------------------------------------------- installer

module.exports.install = function install(api, internals) {
  const { send, commands, asker } = internals;
  const { workspace, window } = api;
  const activeEditor = () => window.activeTextEditor;

  // Classes with behavior of their own: before the generated data classes.
  Object.assign(api, classes);

  // -------------------------------------------------------------- workspace
  addFiles(api, { send });
  const tasks = createTasks({ send, workspace });
  const terminals = createTerminals(send);

  const asUri = (target) => (typeof target === 'string' ? Uri.file(target) : target.uri || target);
  Object.assign(workspace, {
    // The editor owns the documents: it saves them, or says it did not.
    async save(uri) {
      const answer = await asker.ask({
        kind: 'save_documents',
        uri: uri.toString(),
        include_untitled: false,
      });
      return answer && answer.done ? uri : undefined;
    },
    async saveAll(includeUntitled = false) {
      const answer = await asker.ask({
        kind: 'save_documents',
        include_untitled: !!includeUntitled,
      });
      return !!(answer && answer.done);
    },
    async saveAs(uri) {
      const answer = await asker.ask({ kind: 'save_document_as', uri: uri.toString() });
      return answer && answer.uris && answer.uris.length ? Uri.parse(answer.uris[0]) : undefined;
    },
    // Folders to remove and add at an index; `false` when the change makes
    // no sense (as VS Code's), else what the editor says.
    async updateWorkspaceFolders(start, deleteCount, ...toAdd) {
      const folders = workspace.workspaceFolders || [];
      const remove = typeof deleteCount === 'number' ? deleteCount : 0;
      if (
        !Number.isInteger(start) ||
        start < 0 ||
        start > folders.length ||
        remove < 0 ||
        start + remove > folders.length
      ) {
        return false;
      }
      if (remove === 0 && toAdd.length === 0) {
        return false;
      }
      const kept = folders
        .filter((_, index) => index < start || index >= start + remove)
        .map((folder) => folder.uri.toString());
      const added = toAdd.map((folder) => asUri(folder.uri).toString());
      if (new Set([...kept, ...added]).size !== kept.length + added.length) {
        return false;
      }
      const answer = await asker.ask({
        kind: 'update_workspace_folders',
        start,
        delete_count: remove,
        add: toAdd.map((folder) => ({ uri: asUri(folder.uri).toString(), name: folder.name })),
      });
      return !!(answer && answer.done);
    },
    registerTaskProvider: tasks.registerTaskProvider,
    registerNotebookSerializer: disposable,
    openNotebookDocument: () => Promise.reject(new Error('notebooks are not supported')),
    // No notebook is ever open: the list is empty and nothing fires.
    notebookDocuments: [],
    onDidOpenNotebookDocument: never(),
    onDidCloseNotebookDocument: never(),
    onDidChangeNotebookDocument: never(),
    onDidSaveNotebookDocument: never(),
    onWillSaveNotebookDocument: never(),
  });

  // -------------------------------------------------------------- commands
  // The editor's own commands: `setContext` is kept here (`getContext`-style
  // reads are the extension's own business), `vscode.open` shows a document,
  // the rest is the editor's to run, or to say it has not got.
  const contextKeys = new Map();
  const providerCommands = require('./provider-commands.cjs')(api);
  const runOwn = api.commands.executeCommand.bind(api.commands);
  api.commands.executeCommand = async (command, ...args) => {
    if (commands.has(command)) {
      return runOwn(command, ...args);
    }
    if (Object.prototype.hasOwnProperty.call(providerCommands, command)) {
      return providerCommands[command](...args);
    }
    switch (command) {
      case 'setContext':
        contextKeys.set(String(args[0]), args[1]);
        return undefined;
      case 'vscode.open': {
        const target = args[0];
        const uri = typeof target === 'string' ? Uri.parse(target) : target;
        const answer = await asker.ask({
          kind: 'show_document',
          uri: uri.toString(),
          preserve_focus: false,
          preview: true,
        });
        if (!answer || !answer.done) {
          throw new Error(`the editor could not open ${uri.toString()}`);
        }
        return undefined;
      }
      default: {
        const answer = await asker.ask({
          kind: 'execute_command',
          command: String(command),
          arguments: args.map((arg) => commandResult(arg)),
        });
        if (!answer || typeof answer.text !== 'string') {
          throw new Error(`command '${command}' not found`);
        }
        return JSON.parse(answer.text);
      }
    }
  };
  Object.assign(api.commands, {
    // The commands this runtime knows: the extension's own. The editor's are
    // not reachable from here.
    getCommands: (filterInternal) =>
      Promise.resolve(
        [...commands.keys()].filter((name) => !filterInternal || !name.startsWith('_')),
      ),
    registerTextEditorCommand(command, callback, thisArg) {
      return api.commands.registerCommand(command, (...args) => {
        const editor = activeEditor();
        if (!editor) return undefined;
        const edits = [];
        const builder = {
          replace: (location, value) => edits.push([location, value]),
          insert: (position, value) => edits.push([position, value]),
          delete: (location) => edits.push([location, '']),
          setEndOfLine: noop,
        };
        const result = callback.call(thisArg, editor, builder, ...args);
        return Promise.resolve(result).then(() =>
          edits.length
            ? editor.edit((b) =>
                edits.forEach(([where, value]) =>
                  value === '' && where.start
                    ? b.delete(where)
                    : where.start
                      ? b.replace(where, value)
                      : b.insert(where, value),
                ),
              )
            : undefined,
        );
      });
    },
  });

  // ------------------------------------------------------------- languages
  const languageConfigurations = new Map();
  Object.assign(api.languages, {
    setLanguageConfiguration(languageId, configuration) {
      languageConfigurations.set(languageId, configuration);
      return new Disposable(() => languageConfigurations.delete(languageId));
    },
    async setTextDocumentLanguage(document, languageId) {
      const answer = await asker.ask({
        kind: 'set_language',
        uri: document.uri.toString(),
        language_id: String(languageId),
      });
      if (!answer || !answer.done) {
        throw new Error(`the editor did not change the language of ${document.uri.toString()}`);
      }
      document.languageId = languageId;
      return document;
    },
  });

  // ------------------------------------------------------------------ env
  Object.assign(api.env, {
    isAppPortable: false,
    remoteName: undefined,
    onDidChangeShell: never(),
    onDidChangeLogLevel: never(),
    createTelemetryLogger() {
      const states = never();
      return {
        isUsageEnabled: false,
        isErrorsEnabled: false,
        onDidChangeEnableStates: states,
        logUsage: noop,
        logError: noop,
        dispose: noop,
      };
    },
  });
  Object.defineProperty(api.env, 'logLevel', { enumerable: true, get: () => 3 });

  // ---------------------------------------------------------------- window
  let nextDecoration = 1;
  Object.assign(window, {
    state: Object.freeze({ focused: true, active: true }),
    activeNotebookEditor: undefined,
    visibleNotebookEditors: [],
    activeTerminal: undefined,
    createTerminal: terminals.create,
    onDidOpenTerminal: terminals.opened.event,
    onDidCloseTerminal: terminals.closed.event,
    setStatusBarMessage(text, hideAfterTimeoutOrThenable) {
      const item = window.createStatusBarItem();
      item.text = text;
      item.show();
      const hide = () => item.dispose();
      if (typeof hideAfterTimeoutOrThenable === 'number')
        setTimeout(hide, hideAfterTimeoutOrThenable).unref();
      else if (hideAfterTimeoutOrThenable && typeof hideAfterTimeoutOrThenable.then === 'function')
        hideAfterTimeoutOrThenable.then(hide, hide);
      return new Disposable(hide);
    },
    createTextEditorDecorationType: () => ({
      key: `decoration-${nextDecoration++}`,
      dispose: noop,
    }),
    // The editor may not know about folders the extension names; the pick is
    // among the workspace's own.
    async showWorkspaceFolderPick(options) {
      const folders = workspace.workspaceFolders || [];
      if (folders.length === 0) return undefined;
      const picked = await window.showQuickPick(
        folders.map((folder) => ({ label: folder.name, description: folder.uri.fsPath, folder })),
        { placeHolder: options && options.placeHolder },
      );
      return picked && picked.folder;
    },
    createTreeView(viewId, options) {
      return {
        selection: [],
        visible: false,
        title: undefined,
        description: undefined,
        message: undefined,
        badge: undefined,
        onDidExpandElement: never(),
        onDidCollapseElement: never(),
        onDidChangeSelection: never(),
        onDidChangeVisibility: never(),
        onDidChangeCheckboxState: never(),
        reveal: () => Promise.resolve(),
        dispose: noop,
      };
    },
    registerTreeDataProvider: disposable,
    createWebviewPanel(viewType, title, showOptions, options) {
      const received = new EventEmitter();
      const viewState = new EventEmitter();
      const disposed = new EventEmitter();
      return {
        viewType,
        title,
        iconPath: undefined,
        options: options || {},
        viewColumn: undefined,
        active: false,
        visible: false,
        webview: {
          html: '',
          options:
            (options && {
              enableScripts: options.enableScripts,
              enableCommandUris: options.enableCommandUris,
            }) ||
            {},
          cspSource: 'native-osscode:',
          asWebviewUri: (uri) => uri,
          postMessage: () => Promise.resolve(false),
          onDidReceiveMessage: received.event,
        },
        onDidChangeViewState: viewState.event,
        onDidDispose: disposed.event,
        reveal: noop,
        dispose() {
          disposed.fire(undefined);
        },
      };
    },
    registerWebviewViewProvider: disposable,
    registerWebviewPanelSerializer: disposable,
    registerCustomEditorProvider: disposable,
    registerFileDecorationProvider: disposable,
    registerTerminalLinkProvider: disposable,
    registerTerminalProfileProvider: disposable,
    registerUriHandler: disposable,
    showNotebookDocument: () => Promise.reject(new Error('notebooks are not supported')),
    withScmProgress: (task) => Promise.resolve(task({ report: noop })),
    onDidChangeActiveNotebookEditor: never(),
    onDidChangeNotebookEditorSelection: never(),
    onDidChangeNotebookEditorVisibleRanges: never(),
    onDidChangeVisibleNotebookEditors: never(),
    onDidChangeActiveTerminal: never(),
    onDidChangeTerminalState: never(),
    onDidChangeTerminalShellIntegration: never(),
    onDidStartTerminalShellExecution: never(),
    onDidEndTerminalShellExecution: never(),
    onDidChangeTextEditorOptions: never(),
    onDidChangeTextEditorViewColumn: never(),
  });
  Object.defineProperty(window, 'terminals', {
    enumerable: true,
    get: () => [...terminals.terminals],
  });

  // ----------------------------------------------------------------- tasks
  api.tasks = { ...(api.tasks || {}), ...tasks };

  // ---------------------------------------------------------------- l10n etc
  api.l10n = createL10n();
  api.authentication = createAuthentication();

  // ----------------------------------------------------- accepted subsystems
  const debugEvents = [
    'onDidChangeActiveDebugSession',
    'onDidStartDebugSession',
    'onDidReceiveDebugSessionCustomEvent',
    'onDidTerminateDebugSession',
    'onDidChangeBreakpoints',
    'onDidChangeActiveStackItem',
  ];
  api.debug = {
    activeDebugSession: undefined,
    activeDebugConsole: { append: noop, appendLine: noop },
    activeStackItem: undefined,
    breakpoints: [],
    addBreakpoints: noop,
    removeBreakpoints: noop,
    asDebugSourceUri: (source) =>
      Uri.from({ scheme: 'debug', path: `/${source.path || source.name || ''}` }),
    startDebugging: () => Promise.resolve(false),
    stopDebugging: () => Promise.resolve(),
    registerDebugAdapterDescriptorFactory: disposable,
    registerDebugAdapterTrackerFactory: disposable,
    registerDebugConfigurationProvider: disposable,
    ...Object.fromEntries(debugEvents.map((name) => [name, never()])),
  };

  api.notebooks = {
    createNotebookController: (id, notebookType, label) => ({
      id,
      notebookType,
      label,
      supportedLanguages: undefined,
      supportsExecutionOrder: false,
      description: undefined,
      detail: undefined,
      executeHandler: undefined,
      interruptHandler: undefined,
      onDidChangeSelectedNotebooks: never(),
      updateNotebookAffinity: noop,
      createNotebookCellExecution: () => {
        throw new Error('notebooks are not supported');
      },
      dispose: noop,
    }),
    createRendererMessaging: (rendererId) => ({
      rendererId,
      onDidReceiveMessage: never(),
      postMessage: () => Promise.resolve(false),
    }),
    registerNotebookCellStatusBarItemProvider: disposable,
  };

  api.scm = {
    inputBox: { value: '', placeholder: '', enabled: true, visible: true },
    createSourceControl(id, label, rootUri) {
      return {
        id,
        label,
        rootUri,
        inputBox: { value: '', placeholder: '', enabled: true, visible: true },
        count: undefined,
        quickDiffProvider: undefined,
        commitTemplate: undefined,
        acceptInputCommand: undefined,
        statusBarCommands: undefined,
        createResourceGroup: (groupId, groupLabel) => ({
          id: groupId,
          label: groupLabel,
          hideWhenEmpty: false,
          resourceStates: [],
          dispose: noop,
        }),
        dispose: noop,
      };
    },
  };

  api.tests = { createTestController: (id, label) => createTestController(send, id, label) };

  api.chat = {
    createChatParticipant: (id, handler) => ({
      id,
      requestHandler: handler,
      iconPath: undefined,
      followupProvider: undefined,
      helpTextPrefix: undefined,
      additionalWelcomeMessage: undefined,
      titleProvider: undefined,
      summarizer: undefined,
      onDidReceiveFeedback: never(),
      dispose: noop,
    }),
  };

  api.lm = {
    selectChatModels: () => Promise.resolve([]),
    tools: [],
    invokeTool: (name) => Promise.reject(new Error(`no language model tool named '${name}'`)),
    registerTool: disposable,
    registerLanguageModelChatProvider: disposable,
    registerMcpServerDefinitionProvider: disposable,
    onDidChangeChatModels: never(),
  };

  return { terminals, tasks, languageConfigurations };
};
