'use strict';

// The `vscode.workspace` part of the `vscode` shim (PLAN.md §29 M10), shared
// by the Node and Deno mini-hosts: Uri, Position, Range, TextEdit,
// WorkspaceEdit, TextDocument and the workspace events. A `.cjs` file so
// that both runtimes load it as CommonJS whatever package.json is nearby.
//
// The editor owns the documents; the host tells this module what happened
// (`document_opened`, `document_changed`, ...) and this module keeps the
// extension's view of it. Columns are UTF-16 code units, as in JavaScript
// strings, so offsets from the host index `text` directly.
//
// Also here (M12): `workspace.getConfiguration` (the extension's declared
// defaults under the editor's settings), `workspace.fs` over the local
// filesystem, and file system watchers.
//
// Not supported, and said so rather than faked: opening a document the
// editor has not opened (`openTextDocument` rejects), saving from the
// extension (`save()` resolves `false`), file system watchers that fire
// (they are created and disposed but never see a change), and updating
// settings (`update()` rejects).

const nodeFs = require('fs');
const nodePath = require('path');

const isWindows = process.platform === 'win32';

class Disposable {
  constructor(callOnDispose) {
    this._callOnDispose = callOnDispose;
  }

  static from(...disposables) {
    return new Disposable(() => disposables.forEach((d) => d && d.dispose()));
  }

  dispose() {
    const callback = this._callOnDispose;
    this._callOnDispose = undefined;
    if (callback) {
      callback();
    }
  }
}

class EventEmitter {
  constructor() {
    this._listeners = new Set();
    this.event = (listener, thisArg, disposables) => {
      const bound = thisArg ? listener.bind(thisArg) : listener;
      this._listeners.add(bound);
      const disposable = new Disposable(() => this._listeners.delete(bound));
      if (Array.isArray(disposables)) {
        disposables.push(disposable);
      }
      return disposable;
    };
  }

  fire(data) {
    // A listener that throws does not stop the others, as in VS Code.
    for (const listener of [...this._listeners]) {
      try {
        listener(data);
      } catch (error) {
        process.stderr.write(`event listener failed: ${error && error.stack ? error.stack : error}\n`);
      }
    }
  }

  dispose() {
    this._listeners.clear();
  }
}

// ---------------------------------------------------------------- Uri

const ENCODE_KEEP = /[A-Za-z0-9\-._~]/;

function encode(text, { path = false, authority = false } = {}) {
  let out = '';
  for (const ch of text) {
    if (ENCODE_KEEP.test(ch) || (path && ch === '/') || (authority && '[]:'.includes(ch))) {
      out += ch;
    } else {
      out += encodeURIComponent(ch).replace(/[!'()*]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase());
    }
  }
  return out;
}

// Tolerant like VS Code's: a malformed escape stays as written.
function decode(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text.replace(/(%[0-9A-Fa-f]{2})+/g, (run) => {
      try {
        return decodeURIComponent(run);
      } catch {
        return run;
      }
    });
  }
}

class Uri {
  constructor(scheme, authority, path, query, fragment) {
    scheme = scheme || 'file';
    if (!/^[A-Za-z][A-Za-z0-9+.-]*$/.test(scheme)) {
      throw new Error(`[UriError]: Scheme contains illegal characters: ${scheme}`);
    }
    authority = authority || '';
    path = path || '';
    if (['https', 'http', 'file'].includes(scheme) && !path.startsWith('/')) {
      path = '/' + path;
    }
    if (authority) {
      if (path && !path.startsWith('/')) {
        throw new Error('[UriError]: If a URI contains an authority component, then the path component must either be empty or begin with a slash ("/") character');
      }
    } else if (path.startsWith('//')) {
      throw new Error('[UriError]: If a URI does not contain an authority component, then the path cannot begin with two slash characters ("//")');
    }
    this.scheme = scheme;
    this.authority = authority;
    this.path = path;
    this.query = query || '';
    this.fragment = fragment || '';
  }

  static parse(value) {
    const match = /^(?:([^:/?#]+?):)?(?:\/\/([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?/.exec(value);
    return new Uri(
      match[1] || '',
      decode(match[2] || ''),
      decode(match[3] || ''),
      decode(match[4] || ''),
      decode(match[5] || ''),
    );
  }

  static file(path) {
    let authority = '';
    if (isWindows) {
      path = path.replace(/\\/g, '/');
    }
    if (path.startsWith('//') && !path.startsWith('///')) {
      const index = path.indexOf('/', 2);
      authority = index === -1 ? path.slice(2) : path.slice(2, index);
      path = index === -1 ? '/' : path.slice(index);
    } else if (path.startsWith('//')) {
      path = '/' + path.replace(/^\/+/, '');
    }
    if (!path.startsWith('/')) {
      path = '/' + path;
    }
    return new Uri('file', authority, path, '', '');
  }

  // Like VS Code's: segments are joined with `/`, then `.` and `..` resolve.
  static joinPath(base, ...segments) {
    const joined = nodePath.posix.normalize([base.path || '/', ...segments].join('/'));
    return base.with({ path: joined });
  }

  static from(components) {
    return new Uri(components.scheme, components.authority, components.path, components.query, components.fragment);
  }

  with(change) {
    const pick = (key) => (change[key] === undefined ? this[key] : change[key] || '');
    return new Uri(pick('scheme'), pick('authority'), pick('path'), pick('query'), pick('fragment'));
  }

  get fsPath() {
    let value;
    if (this.authority && this.path.length > 1 && this.scheme === 'file') {
      value = `//${this.authority}${this.path}`;
    } else if (/^\/[A-Za-z]:/.test(this.path)) {
      value = this.path[1].toLowerCase() + this.path.slice(2);
    } else {
      value = this.path;
    }
    return isWindows ? value.replace(/\//g, '\\') : value;
  }

  toString() {
    let out = this.scheme + ':';
    if (this.authority || this.scheme === 'file') {
      out += '//';
    }
    if (this.authority) {
      const at = this.authority.lastIndexOf('@');
      if (at !== -1) {
        out += encode(this.authority.slice(0, at), { authority: true }) + '@';
      }
      out += encode(this.authority.slice(at + 1).toLowerCase(), { authority: true });
    }
    if (this.path) {
      out += /^\/[A-Za-z]:/.test(this.path)
        ? `/${this.path[1].toLowerCase()}%3A${encode(this.path.slice(3), { path: true })}`
        : encode(this.path, { path: true });
    }
    if (this.query) {
      out += '?' + encode(this.query);
    }
    if (this.fragment) {
      out += '#' + encode(this.fragment);
    }
    return out;
  }

  toJSON() {
    return { scheme: this.scheme, authority: this.authority, path: this.path, query: this.query, fragment: this.fragment };
  }
}

// ----------------------------------------------------- Position, Range

class Position {
  constructor(line, character) {
    if (line < 0) {
      throw new Error('illegal argument: line must be non-negative');
    }
    if (character < 0) {
      throw new Error('illegal argument: character must be non-negative');
    }
    this.line = line;
    this.character = character;
  }

  isBefore(other) {
    return this.compareTo(other) < 0;
  }

  isBeforeOrEqual(other) {
    return this.compareTo(other) <= 0;
  }

  isAfter(other) {
    return this.compareTo(other) > 0;
  }

  isAfterOrEqual(other) {
    return this.compareTo(other) >= 0;
  }

  isEqual(other) {
    return this.compareTo(other) === 0;
  }

  compareTo(other) {
    return this.line - other.line || this.character - other.character;
  }

  translate(lineDelta, characterDelta) {
    if (typeof lineDelta === 'object' && lineDelta !== null) {
      ({ lineDelta, characterDelta } = lineDelta);
    }
    return new Position(this.line + (lineDelta || 0), this.character + (characterDelta || 0));
  }

  with(line, character) {
    if (typeof line === 'object' && line !== null) {
      ({ line, character } = line);
    }
    return new Position(line === undefined ? this.line : line, character === undefined ? this.character : character);
  }
}

class Range {
  constructor(startLineOrStart, startCharacterOrEnd, endLine, endCharacter) {
    let start;
    let end;
    if (typeof startLineOrStart === 'number') {
      start = new Position(startLineOrStart, startCharacterOrEnd);
      end = new Position(endLine, endCharacter);
    } else {
      start = startLineOrStart;
      end = startCharacterOrEnd;
    }
    if (start.isAfter(end)) {
      [start, end] = [end, start];
    }
    this.start = start;
    this.end = end;
  }

  get isEmpty() {
    return this.start.isEqual(this.end);
  }

  get isSingleLine() {
    return this.start.line === this.end.line;
  }

  contains(positionOrRange) {
    if (positionOrRange instanceof Range) {
      return this.contains(positionOrRange.start) && this.contains(positionOrRange.end);
    }
    return positionOrRange.isAfterOrEqual(this.start) && positionOrRange.isBeforeOrEqual(this.end);
  }

  isEqual(other) {
    return this.start.isEqual(other.start) && this.end.isEqual(other.end);
  }

  intersection(other) {
    const start = this.start.isAfter(other.start) ? this.start : other.start;
    const end = this.end.isBefore(other.end) ? this.end : other.end;
    return start.isAfter(end) ? undefined : new Range(start, end);
  }

  union(other) {
    return new Range(
      this.start.isBefore(other.start) ? this.start : other.start,
      this.end.isAfter(other.end) ? this.end : other.end,
    );
  }

  with(start, end) {
    if (start && !(start instanceof Position)) {
      ({ start, end } = start);
    }
    return new Range(start || this.start, end || this.end);
  }
}

// ------------------------------------------------- TextEdit, WorkspaceEdit

class TextEdit {
  constructor(range, newText) {
    this.range = range;
    this.newText = newText || '';
  }

  static replace(range, newText) {
    return new TextEdit(range, newText);
  }

  static insert(position, newText) {
    return new TextEdit(new Range(position, position), newText);
  }

  static delete(range) {
    return new TextEdit(range, '');
  }
}

class WorkspaceEdit {
  constructor() {
    this._edits = []; // [uri, TextEdit[]], in order of first touch
    this._operations = [];
  }

  get size() {
    return this._edits.length;
  }

  _editsFor(uri) {
    const key = uri.toString();
    let entry = this._edits.find(([u]) => u.toString() === key);
    if (!entry) {
      entry = [uri, []];
      this._edits.push(entry);
    }
    return entry[1];
  }

  replace(uri, range, newText) {
    this._editsFor(uri).push(new TextEdit(range, newText));
  }

  insert(uri, position, newText) {
    this._editsFor(uri).push(TextEdit.insert(position, newText));
  }

  delete(uri, range) {
    this._editsFor(uri).push(TextEdit.delete(range));
  }

  has(uri) {
    return this._edits.some(([u]) => u.toString() === uri.toString());
  }

  set(uri, edits) {
    const target = this._editsFor(uri);
    target.length = 0;
    // Entries may be `[TextEdit, metadata]` pairs; the metadata (annotations
    // asking for confirmation) is not used.
    target.push(...(edits || []).map((entry) => (Array.isArray(entry) ? entry[0] : entry)));
  }

  get(uri) {
    const entry = this._edits.find(([u]) => u.toString() === uri.toString());
    return entry ? entry[1] : [];
  }

  entries() {
    return this._edits.map(([uri, edits]) => [uri, [...edits]]);
  }

  createFile(uri, options) {
    this._operations.push({ kind: 'create', uri, overwrite: !!(options && options.overwrite), ignore_if_exists: !!(options && options.ignoreIfExists) });
  }

  deleteFile(uri, options) {
    this._operations.push({ kind: 'delete', uri, recursive: !!(options && options.recursive), ignore_if_not_exists: !!(options && options.ignoreIfNotExists) });
  }

  renameFile(oldUri, newUri, options) {
    this._operations.push({ kind: 'rename', old_uri: oldUri, new_uri: newUri, overwrite: !!(options && options.overwrite), ignore_if_exists: !!(options && options.ignoreIfExists) });
  }

  toWire() {
    const range = (r) => ({ start: { ...r.start }, end: { ...r.end } });
    return {
      text_edits: this._edits.map(([uri, edits]) => ({
        uri: uri.toString(),
        edits: edits.map((e) => ({ range: range(e.range), new_text: e.newText })),
      })),
      file_operations: this._operations.map((op) => {
        const wire = { ...op };
        for (const key of ['uri', 'old_uri', 'new_uri']) {
          if (wire[key]) {
            wire[key] = wire[key].toString();
          }
        }
        return wire;
      }),
    };
  }
}

const EndOfLine = Object.freeze({ LF: 1, CRLF: 2, 1: 'LF', 2: 'CRLF' });

// -------------------------------------------------------- TextDocument

const LINE_BREAK = /\r\n|\r|\n/g;

class TextDocument {
  constructor(uri, languageId, version, text) {
    this.uri = uri;
    this.languageId = languageId;
    this.version = version;
    this.isDirty = false;
    this.isClosed = false;
    this._set(text);
  }

  _set(text) {
    this._text = text;
    this._lines = null;
  }

  // [start offset, text without break, break length] per line.
  _index() {
    if (!this._lines) {
      const lines = [];
      let start = 0;
      for (const match of this._text.matchAll(LINE_BREAK)) {
        lines.push({ start, text: this._text.slice(start, match.index), breakLength: match[0].length });
        start = match.index + match[0].length;
      }
      lines.push({ start, text: this._text.slice(start), breakLength: 0 });
      this._lines = lines;
    }
    return this._lines;
  }

  get fileName() {
    return this.uri.fsPath;
  }

  get isUntitled() {
    return this.uri.scheme === 'untitled';
  }

  get lineCount() {
    return this._index().length;
  }

  get eol() {
    const first = /\r\n|\n|\r/.exec(this._text);
    return first && first[0] === '\r\n' ? EndOfLine.CRLF : EndOfLine.LF;
  }

  save() {
    return Promise.resolve(false);
  }

  validatePosition(position) {
    const lines = this._index();
    if (position.line >= lines.length) {
      return new Position(lines.length - 1, lines[lines.length - 1].text.length);
    }
    const line = lines[position.line];
    let character = Math.min(position.character, line.text.length);
    // Never between the two halves of a surrogate pair.
    const code = line.text.charCodeAt(character - 1);
    if (character > 0 && code >= 0xd800 && code <= 0xdbff && character < line.text.length) {
      character -= 1;
    }
    return new Position(position.line, character);
  }

  validateRange(range) {
    return new Range(this.validatePosition(range.start), this.validatePosition(range.end));
  }

  offsetAt(position) {
    const valid = this.validatePosition(position);
    return this._index()[valid.line].start + valid.character;
  }

  positionAt(offset) {
    offset = Math.max(0, Math.min(offset, this._text.length));
    const lines = this._index();
    let low = 0;
    let high = lines.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (lines[mid].start <= offset) {
        low = mid;
      } else {
        high = mid - 1;
      }
    }
    return this.validatePosition(new Position(low, offset - lines[low].start));
  }

  getText(range) {
    if (!range) {
      return this._text;
    }
    return this._text.slice(this.offsetAt(range.start), this.offsetAt(range.end));
  }

  lineAt(lineOrPosition) {
    const line = typeof lineOrPosition === 'number' ? lineOrPosition : lineOrPosition.line;
    const lines = this._index();
    if (line < 0 || line >= lines.length) {
      throw new Error('Illegal value for `line`');
    }
    const { text, breakLength } = lines[line];
    const first = text.search(/\S|$/);
    return {
      lineNumber: line,
      text,
      range: new Range(line, 0, line, text.length),
      rangeIncludingLineBreak: line < lines.length - 1 ? new Range(line, 0, line + 1, 0) : new Range(line, 0, line, text.length),
      firstNonWhitespaceCharacterIndex: first,
      isEmptyOrWhitespace: first === text.length,
      _breakLength: breakLength,
    };
  }
}

// ----------------------------------------------------------- workspace

const FileType = Object.freeze({ Unknown: 0, File: 1, Directory: 2, SymbolicLink: 64 });

// `contributes.configuration` is one object or an array of them; each has
// `properties` keyed by the full setting name.
function declaredDefaults(extensionDir) {
  const defaults = {};
  try {
    const manifest = JSON.parse(nodeFs.readFileSync(nodePath.join(extensionDir, 'package.json'), 'utf8'));
    const configuration = manifest.contributes && manifest.contributes.configuration;
    for (const section of [].concat(configuration || [])) {
      for (const [key, schema] of Object.entries(section.properties || {})) {
        if (schema && schema.default !== undefined) {
          defaults[key] = schema.default;
        }
      }
    }
  } catch {
    // No readable manifest: no declared defaults.
  }
  return defaults;
}

function createWorkspace(send, options) {
  const defaults = options.extensionDir ? declaredDefaults(options.extensionDir) : {};
  let settings = {};
  const configurationChanged = new EventEmitter();
  const documents = new Map(); // uri string -> TextDocument
  let folders = [];
  const pendingEdits = new Map();
  let nextEditId = 1;

  const opened = new EventEmitter();
  const changed = new EventEmitter();
  const saved = new EventEmitter();
  const closed = new EventEmitter();
  const foldersChanged = new EventEmitter();

  const folderOf = (uri) => {
    const path = uri.path;
    let best;
    for (const folder of folders) {
      const root = folder.uri.path.replace(/\/+$/, '');
      const inside = folder.uri.scheme === uri.scheme && folder.uri.authority === uri.authority && (path === root || path.startsWith(root + '/'));
      if (inside && (!best || root.length > best.uri.path.replace(/\/+$/, '').length)) {
        best = folder;
      }
    }
    return best;
  };

  // The value of a setting, or of a section: an object of the settings
  // below it, nested by their dotted names (`yaml.format.enable` under
  // `yaml` is `{ format: { enable } }`), as VS Code's is. The editor's
  // settings win over the declared defaults.
  function valueAt(path) {
    if (path in settings) {
      return settings[path];
    }
    if (path in defaults) {
      return defaults[path];
    }
    const prefix = path + '.';
    const nested = {};
    let found = false;
    for (const key of new Set([...Object.keys(defaults), ...Object.keys(settings)])) {
      if (!key.startsWith(prefix)) {
        continue;
      }
      found = true;
      const parts = key.slice(prefix.length).split('.');
      let target = nested;
      for (const part of parts.slice(0, -1)) {
        if (typeof target[part] !== 'object' || target[part] === null) {
          target[part] = {};
        }
        target = target[part];
      }
      target[parts[parts.length - 1]] = valueAt(key);
    }
    return found ? nested : undefined;
  }

  function getConfiguration(section) {
    const prefix = section ? section + '.' : '';
    const full = (key) => prefix + key;
    const configuration = {};
    // Own properties, like VS Code's: `{ ...configuration }` copies the
    // values (an extension does this to override a few of them).
    for (const key of new Set([...Object.keys(defaults), ...Object.keys(settings)])) {
      if (key.startsWith(prefix)) {
        const [head] = key.slice(prefix.length).split('.');
        configuration[head] = valueAt(full(head));
      }
    }
    Object.assign(configuration, {
      get: (key, defaultValue) => {
        const value = valueAt(full(key));
        return value === undefined ? defaultValue : value;
      },
      has: (key) => valueAt(full(key)) !== undefined,
      inspect: (key) => {
        const name = full(key);
        return {
          key: name,
          defaultValue: defaults[name],
          globalValue: name in settings ? settings[name] : undefined,
        };
      },
      update: () => Promise.reject(new Error('updating settings is not supported')),
    });
    return configuration;
  }

  const fsPath = (uri) => {
    if (uri.scheme !== 'file') {
      throw new Error(`workspace.fs only supports file: URIs, not ${uri.scheme}:`);
    }
    return uri.fsPath;
  };
  const typeOf = (stats) =>
    (stats.isSymbolicLink() ? FileType.SymbolicLink : 0) | (stats.isDirectory() ? FileType.Directory : stats.isFile() ? FileType.File : 0) || FileType.Unknown;
  const fs = {
    async readFile(uri) {
      return new Uint8Array(await nodeFs.promises.readFile(fsPath(uri)));
    },
    async writeFile(uri, content) {
      await nodeFs.promises.writeFile(fsPath(uri), content);
    },
    async stat(uri) {
      const stats = await nodeFs.promises.stat(fsPath(uri));
      return { type: typeOf(stats), ctime: stats.ctimeMs, mtime: stats.mtimeMs, size: stats.size };
    },
    async readDirectory(uri) {
      const entries = await nodeFs.promises.readdir(fsPath(uri), { withFileTypes: true });
      return entries.map((entry) => [entry.name, typeOf(entry)]);
    },
    async createDirectory(uri) {
      await nodeFs.promises.mkdir(fsPath(uri), { recursive: true });
    },
    async delete(uri, delOptions) {
      await nodeFs.promises.rm(fsPath(uri), { recursive: !!(delOptions && delOptions.recursive), force: false });
    },
    async rename(source, target, renameOptions) {
      if (!(renameOptions && renameOptions.overwrite) && nodeFs.existsSync(fsPath(target))) {
        throw new Error(`${target.toString()} already exists`);
      }
      await nodeFs.promises.rename(fsPath(source), fsPath(target));
    },
    async copy(source, target, copyOptions) {
      await nodeFs.promises.cp(fsPath(source), fsPath(target), { recursive: true, force: !!(copyOptions && copyOptions.overwrite) });
    },
  };

  const workspace = {
    isTrusted: true,
    fs,
    getConfiguration,
    onDidChangeConfiguration: configurationChanged.event,
    // Created and disposed, never fired: nothing reports file changes to
    // the runtime yet.
    createFileSystemWatcher() {
      const created = new EventEmitter();
      const changed = new EventEmitter();
      const deleted = new EventEmitter();
      return {
        ignoreCreateEvents: false,
        ignoreChangeEvents: false,
        ignoreDeleteEvents: false,
        onDidCreate: created.event,
        onDidChange: changed.event,
        onDidDelete: deleted.event,
        dispose() {
          created.dispose();
          changed.dispose();
          deleted.dispose();
        },
      };
    },
    get textDocuments() {
      return [...documents.values()];
    },
    get workspaceFolders() {
      return folders.length ? [...folders] : undefined;
    },
    get name() {
      return folders.length ? folders[0].name : undefined;
    },
    onDidOpenTextDocument: opened.event,
    onDidChangeTextDocument: changed.event,
    onDidSaveTextDocument: saved.event,
    onDidCloseTextDocument: closed.event,
    onDidChangeWorkspaceFolders: foldersChanged.event,
    getWorkspaceFolder: folderOf,
    asRelativePath(pathOrUri, includeWorkspaceFolder) {
      const uri = typeof pathOrUri === 'string' ? Uri.file(pathOrUri) : pathOrUri.uri || pathOrUri;
      const folder = folderOf(uri);
      if (!folder) {
        return typeof pathOrUri === 'string' ? pathOrUri : uri.fsPath;
      }
      const relative = uri.path.slice(folder.uri.path.replace(/\/+$/, '').length).replace(/^\/+/, '');
      return includeWorkspaceFolder && folders.length > 1 ? `${folder.name}/${relative}` : relative;
    },
    openTextDocument(target) {
      const uri = typeof target === 'string' ? Uri.file(target) : target.uri || target;
      const document = documents.get(uri.toString());
      return document
        ? Promise.resolve(document)
        : Promise.reject(new Error(`cannot open ${uri.toString()}: only documents the editor has opened are available`));
    },
    applyEdit(edit) {
      const edit_id = nextEditId++;
      return new Promise((resolve) => {
        pendingEdits.set(edit_id, resolve);
        send({ type: 'apply_edit', edit_id, edit: edit.toWire() });
      });
    },
  };

  // What the host tells us. Returns whether it handled the message.
  function handle(message) {
    switch (message.type) {
      case 'configuration': {
        const before = settings;
        settings = message.values || {};
        const changedKeys = [...new Set([...Object.keys(before), ...Object.keys(settings)])].filter(
          (key) => JSON.stringify(before[key]) !== JSON.stringify(settings[key]),
        );
        if (changedKeys.length) {
          // `affectsConfiguration('prettier')` is true for any 'prettier.*'
          // key that changed, and `('prettier.semi')` for that key or any
          // below it.
          configurationChanged.fire({
            affectsConfiguration: (section) =>
              changedKeys.some((key) => key === section || key.startsWith(section + '.') || section.startsWith(key + '.')),
          });
        }
        return true;
      }
      case 'workspace_folders': {
        const before = folders;
        folders = message.folders.map((f) => ({ uri: Uri.parse(f.uri), name: f.name, index: f.index }));
        const same = (a, b) => a.uri.toString() === b.uri.toString();
        const added = folders.filter((f) => !before.some((b) => same(f, b)));
        const removed = before.filter((b) => !folders.some((f) => same(f, b)));
        if (added.length || removed.length) {
          foldersChanged.fire({ added, removed });
        }
        return true;
      }
      case 'document_opened': {
        const uri = Uri.parse(message.uri);
        const document = new TextDocument(uri, message.language_id, message.version, message.text);
        documents.set(uri.toString(), document);
        opened.fire(document);
        return true;
      }
      case 'document_changed': {
        const document = documents.get(Uri.parse(message.uri).toString());
        if (!document) {
          return true;
        }
        const contentChanges = [];
        let text = document._text;
        for (const change of message.changes) {
          const range = new Range(change.range.start.line, change.range.start.character, change.range.end.line, change.range.end.character);
          text = text.slice(0, change.range_offset) + change.text + text.slice(change.range_offset + change.range_length);
          contentChanges.push({ range, rangeOffset: change.range_offset, rangeLength: change.range_length, text: change.text });
        }
        document._set(text);
        document.version = message.version;
        document.isDirty = true;
        changed.fire({ document, contentChanges, reason: undefined });
        return true;
      }
      case 'document_saved': {
        const document = documents.get(Uri.parse(message.uri).toString());
        if (document) {
          document.isDirty = false;
          saved.fire(document);
        }
        return true;
      }
      case 'document_closed': {
        const key = Uri.parse(message.uri).toString();
        const document = documents.get(key);
        if (document) {
          documents.delete(key);
          document.isClosed = true;
          closed.fire(document);
        }
        return true;
      }
      case 'edit_result': {
        const resolve = pendingEdits.get(message.edit_id);
        pendingEdits.delete(message.edit_id);
        if (resolve) {
          resolve(message.applied);
        }
        return true;
      }
      default:
        return false;
    }
  }

  return { workspace, handle };
}

// The classes, for `languages.cjs` to build on.
const classes = { Disposable, EventEmitter, Uri, Position, Range, TextEdit, WorkspaceEdit };

module.exports = function createWorkspaceApi(send, options = {}) {
  const { workspace, handle } = createWorkspace(send, options);
  return {
    handle,
    api: { Disposable, EventEmitter, Uri, Position, Range, TextEdit, WorkspaceEdit, EndOfLine, FileType, workspace },
  };
};

module.exports.classes = classes;
