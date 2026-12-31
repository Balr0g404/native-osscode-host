'use strict';

// `vscode.env`, `vscode.extensions`, `vscode.version` and the
// `ExtensionContext` an extension's `activate()` receives (docs/PLAN.md §29 M12),
// shared by the Node and Deno mini-hosts.
//
// `env` describes this host honestly: `appName` is not "Visual Studio
// Code", telemetry is off, and nothing leaves the machine unless the editor
// opens a link (`openExternal` asks it). A context's state and folders are
// kept by storage.cjs; its `secrets` live in memory for the session, as VS
// Code's do when the OS offers no encryption (platform/secrets/common/
// secrets.ts): they are never written to disk in clear.

const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');
const createStorage = require('./storage.cjs');
const { EventEmitter, Uri } = require('./workspace.cjs').classes;

// The version of the `vscode` API the shim stands for: the one the
// compatibility analyzer checks against.
const API_VERSION = '1.140.0';

function readManifest(extensionDir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(extensionDir, 'package.json'), 'utf8'));
  } catch {
    return {};
  }
}

// `storageRoot` is where the extension's state is kept, undefined for nowhere;
// `workspace` the `vscode.workspace` shim.
module.exports = function createEnvironmentApi(extensionDir, asker, { storageRoot, workspace }) {
  const manifest = readManifest(extensionDir);
  const id = `${manifest.publisher || 'undefined_publisher'}.${manifest.name || path.basename(extensionDir)}`;
  const extensionUri = Uri.file(extensionDir);
  const telemetryChanged = new EventEmitter();
  const extensionsChanged = new EventEmitter();

  const self = {
    id,
    extensionUri,
    extensionPath: extensionDir,
    isActive: false,
    packageJSON: manifest,
    extensionKind: 1, // ExtensionKind.UI is 1, Workspace 2: it runs where the editor does
    exports: undefined,
    activate: () => Promise.resolve(undefined),
  };

  const storage = createStorage({
    root: storageRoot,
    id,
    workspaceFolders: () => workspace.workspaceFolders,
  });

  const env = {
    appName: 'native-osscode-host',
    appRoot: '',
    appHost: 'desktop',
    uriScheme: 'native-osscode',
    language: 'en',
    machineId: crypto.createHash('sha256').update(os.hostname()).digest('hex'),
    sessionId: crypto.randomUUID(),
    isNewAppInstall: false,
    isTelemetryEnabled: false,
    onDidChangeTelemetryEnabled: telemetryChanged.event,
    shell: process.env.SHELL || process.env.ComSpec || '',
    uiKind: 1, // UIKind.Desktop
    remoteName: undefined,
    // Resolves with whether the desktop opened it.
    async openExternal(target) {
      const uri = typeof target === 'string' ? Uri.parse(target) : target;
      const answer = await asker.ask({ kind: 'open_external', uri: uri.toString() });
      return !!(answer && answer.done);
    },
    asExternalUri: (uri) => Promise.resolve(uri),
    // Through the editor, which owns the desktop's clipboard; an editor
    // without one dismisses the question, and the promise rejects.
    clipboard: {
      async readText() {
        const answer = await asker.ask({ kind: 'clipboard_read' });
        if (!answer || typeof answer.text !== 'string') {
          throw new Error('the clipboard is not available');
        }
        return answer.text;
      },
      async writeText(text) {
        const answer = await asker.ask({ kind: 'clipboard_write', text: String(text) });
        if (!answer || !answer.done) {
          throw new Error('the clipboard is not available');
        }
      },
    },
  };

  const extensions = {
    // This extension only: the host runs one extension per runtime.
    get all() {
      return [self];
    },
    getExtension: (extensionId) =>
      String(extensionId).toLowerCase() === id.toLowerCase() ? self : undefined,
    onDidChange: extensionsChanged.event,
  };

  function createContext() {
    self.isActive = true;
    // Read when the extension first asks: the workspace is not known yet when
    // the runtime starts, and most extensions never use some of these.
    const lazy = (create) => {
      let value;
      let created = false;
      return () => {
        if (!created) {
          value = create();
          created = true;
        }
        return value;
      };
    };
    const globalState = lazy(storage.globalState);
    const workspaceState = lazy(storage.workspaceState);
    return {
      subscriptions: [],
      extension: self,
      extensionUri,
      extensionPath: extensionDir,
      extensionMode: 1, // ExtensionMode.Production
      asAbsolutePath: (relative) => path.join(extensionDir, relative),
      get globalState() {
        return globalState();
      },
      get workspaceState() {
        return workspaceState();
      },
      secrets: {
        _values: new Map(),
        get(key) {
          return Promise.resolve(this._values.get(key));
        },
        store(key, value) {
          this._values.set(key, value);
          return Promise.resolve();
        },
        delete(key) {
          this._values.delete(key);
          return Promise.resolve();
        },
        onDidChange: new EventEmitter().event,
      },
      environmentVariableCollection: {
        persistent: true,
        replace() {},
        append() {},
        prepend() {},
        get() {},
        forEach() {},
        delete() {},
        clear() {},
      },
      get globalStorageUri() {
        return Uri.file(storage.globalStorage());
      },
      get globalStoragePath() {
        return storage.globalStorage();
      },
      get storageUri() {
        const directory = storage.workspaceStorage();
        return directory && Uri.file(directory);
      },
      get storagePath() {
        return storage.workspaceStorage();
      },
      get logUri() {
        return Uri.file(storage.log());
      },
      get logPath() {
        return storage.log();
      },
    };
  }

  return { api: { env, extensions, version: API_VERSION }, createContext };
};
