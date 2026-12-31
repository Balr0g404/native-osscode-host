'use strict';

// Where an ExtensionContext keeps things: `globalState` and
// `workspaceState` (JSON files), and the folders behind `globalStorageUri`,
// `storageUri` and `logUri`. Shared by the Node and Deno mini-hosts.
//
//   <root>/state/<id>.json                       globalState
//   <root>/global/<id>/                          globalStorageUri
//   <root>/logs/<id>/                            logUri
//   <root>/workspaces/<workspace>/state/<id>.json  workspaceState
//   <root>/workspaces/<workspace>/files/<id>/      storageUri
//
// Extensions put programs they downloaded there and run them, so nobody else
// may write to it: folders are created with mode 0700, files with 0600, and
// never at a guessable path of the shared temp directory. Without a root (or
// with one that cannot be used), a private temp folder serves for the
// session and is removed when the runtime exits.

const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');

const hash = (text) => crypto.createHash('sha256').update(text).digest('hex').slice(0, 32);

// The folder name of an extension: its id in lower case, as in VS Code. A
// manifest is not trusted: an id that is no plain name is hashed.
function folderName(id) {
  const name = id.toLowerCase();
  return /^[a-z0-9_-][a-z0-9._-]{0,200}$/.test(name) && !name.endsWith('.') ? name : hash(name);
}

// One workspace, whatever the order its folders are listed in. Case only
// counts on Linux, as in VS Code's getWorkspaceIdentifier
// (platform/workspaces/node/workspaces.ts). Unlike VS Code, a folder deleted
// and made again keeps its storage.
function workspaceName(folders) {
  const uris = folders.map((folder) => folder.uri.toString()).sort();
  const key = JSON.stringify(uris);
  return hash(process.platform === 'linux' ? key : key.toLowerCase());
}

function makePrivateDirectory(directory) {
  fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
  return directory;
}

// The state in `file`: empty when there is none yet or it is damaged, as in
// VS Code. Any other failure throws, so that a file that could not be read
// is never replaced by an empty one.
function readState(file) {
  let text;
  try {
    text = fs.readFileSync(file, 'utf8');
  } catch (error) {
    if (error.code === 'ENOENT') return new Map();
    throw error;
  }
  try {
    const state = JSON.parse(text);
    if (state && typeof state === 'object' && !Array.isArray(state)) {
      return new Map(Object.entries(state));
    }
  } catch {
    // Damaged.
  }
  return new Map();
}

// On Windows a file cannot be replaced while another process reads it.
function replaceFile(from, to) {
  for (let attempt = 1; ; attempt++) {
    try {
      return fs.renameSync(from, to);
    } catch (error) {
      const busy = ['EPERM', 'EACCES', 'EBUSY'].includes(error.code);
      if (process.platform !== 'win32' || !busy || attempt === 10) throw error;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10);
    }
  }
}

// `vscode.Memento`, kept in `file`; without one, it lasts as long as the
// runtime.
class Memento {
  constructor(file) {
    this._file = file;
    this._values = new Map();
    if (file) {
      try {
        this._values = readState(file);
      } catch (error) {
        process.stderr.write(`extension state not read: ${error.message}\n`);
      }
    }
    // Changes not written yet: key to JSON, undefined for a removed key.
    this._unsaved = new Map();
    this._saving = undefined;
  }

  keys() {
    return [...this._values.keys()];
  }

  get(key, defaultValue) {
    return this._values.has(key) ? this._values.get(key) : defaultValue;
  }

  // Resolves once the value is on disk. Updates of one turn are one write.
  async update(key, value) {
    // Throws for what JSON cannot hold, before anything changes.
    const json = value === undefined ? undefined : JSON.stringify(value);
    if (value === undefined) this._values.delete(key);
    else this._values.set(key, value);
    if (!this._file) return;
    this._unsaved.set(key, json);
    this._saving ??= new Promise((resolve, reject) => {
      setImmediate(() => {
        this._saving = undefined;
        try {
          this.flush();
          resolve();
        } catch (error) {
          reject(error);
        }
      });
    });
    await this._saving;
  }

  // Writes the changes over what the file holds now: another editor may run
  // the same extension, and its keys are kept. A file is replaced whole, so
  // a crash never leaves half of one.
  flush() {
    if (!this._file || this._unsaved.size === 0) return;
    const state = readState(this._file);
    for (const [key, json] of this._unsaved) {
      if (json === undefined) state.delete(key);
      else state.set(key, JSON.parse(json));
    }
    makePrivateDirectory(path.dirname(this._file));
    const temporary = `${this._file}.${crypto.randomUUID()}.tmp`;
    try {
      fs.writeFileSync(temporary, JSON.stringify(Object.fromEntries(state)), {
        mode: 0o600,
        flag: 'wx',
      });
      replaceFile(temporary, this._file);
    } catch (error) {
      fs.rmSync(temporary, { force: true });
      throw error;
    }
    this._unsaved.clear();
  }

  setKeysForSync() {}
}

// `workspaceFolders()` gives the folders open now. The workspace is the one
// open when the extension first asks: VS Code restarts extensions when it
// changes.
module.exports = function createStorage({ root, id, workspaceFolders }) {
  const name = folderName(id);
  const mementos = [];
  let temporary;
  let workspace;

  // The root, once known to be usable; nothing is created for an extension
  // that stores nothing.
  let checked = !root;
  const usableRoot = () => {
    if (!checked) {
      checked = true;
      try {
        root = makePrivateDirectory(path.resolve(root));
        fs.accessSync(root, fs.constants.W_OK);
      } catch (error) {
        process.stderr.write(
          `extension storage: ${error.message}; nothing is kept after this session\n`,
        );
        root = undefined;
      }
    }
    return root;
  };

  process.on('exit', () => {
    for (const memento of mementos) {
      try {
        memento.flush();
      } catch (error) {
        process.stderr.write(`extension state not saved: ${error.message}\n`);
      }
    }
    if (temporary) {
      try {
        fs.rmSync(temporary, { recursive: true, force: true });
      } catch {
        // Still in use on Windows: the OS cleans its temp directory.
      }
    }
  });

  const directory = (...parts) => {
    const base = usableRoot();
    if (!base) temporary ??= fs.mkdtempSync(path.join(os.tmpdir(), 'native-osscode-'));
    return makePrivateDirectory(path.join(base || temporary, ...parts));
  };
  const memento = (file) => {
    const created = new Memento(file);
    mementos.push(created);
    return created;
  };
  const currentWorkspace = () => {
    const folders = workspaceFolders();
    if (!workspace && folders && folders.length) workspace = workspaceName(folders);
    return workspace;
  };

  return {
    globalState: () => memento(usableRoot() && path.join(root, 'state', `${name}.json`)),
    workspaceState: () =>
      memento(
        usableRoot() && currentWorkspace()
          ? path.join(root, 'workspaces', workspace, 'state', `${name}.json`)
          : undefined,
      ),
    globalStorage: () => directory('global', name),
    // Undefined without a workspace, as in VS Code.
    workspaceStorage: () => currentWorkspace() && directory('workspaces', workspace, 'files', name),
    log: () => directory('logs', name),
  };
};
