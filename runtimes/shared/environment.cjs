'use strict';

// `vscode.env`, `vscode.extensions`, `vscode.version` and the
// `ExtensionContext` an extension's `activate()` receives (docs/PLAN.md §29 M12),
// shared by the Node and Deno mini-hosts.
//
// `env` describes this host honestly: `appName` is not "Visual Studio
// Code", telemetry is off, and nothing leaves the machine unless the editor
// opens a link (`openExternal` asks it). State a context offers
// (`globalState`, `workspaceState`, `secrets`) lives in memory for the
// session; storage folders are under the OS temp directory.

const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');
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

class Memento {
  constructor() {
    this._values = new Map();
  }

  keys() {
    return [...this._values.keys()];
  }

  get(key, defaultValue) {
    return this._values.has(key) ? this._values.get(key) : defaultValue;
  }

  update(key, value) {
    if (value === undefined) {
      this._values.delete(key);
    } else {
      this._values.set(key, value);
    }
    return Promise.resolve();
  }

  setKeysForSync() {}
}

module.exports = function createEnvironmentApi(extensionDir, asker) {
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

  const storageRoot = path.join(os.tmpdir(), 'native-osscode-host', id.toLowerCase());
  const storage = (name) => {
    const dir = path.join(storageRoot, name);
    fs.mkdirSync(dir, { recursive: true });
    return dir;
  };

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
    return {
      subscriptions: [],
      extension: self,
      extensionUri,
      extensionPath: extensionDir,
      extensionMode: 1, // ExtensionMode.Production
      asAbsolutePath: (relative) => path.join(extensionDir, relative),
      globalState: new Memento(),
      workspaceState: new Memento(),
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
      globalStorageUri: Uri.file(storage('global')),
      globalStoragePath: storage('global'),
      storageUri: Uri.file(storage('workspace')),
      storagePath: storage('workspace'),
      logUri: Uri.file(storage('log')),
      logPath: storage('log'),
    };
  }

  return { api: { env, extensions, version: API_VERSION }, createContext };
};
