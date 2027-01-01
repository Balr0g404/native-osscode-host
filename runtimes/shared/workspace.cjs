'use strict';

// The `vscode.workspace` part of the `vscode` shim (docs/PLAN.md §29 M10), shared
// by the Node and Deno mini-hosts: Uri, Position, Range, TextEdit,
// WorkspaceEdit, TextDocument and the workspace events. A `.cjs` file so
// that both runtimes load it as CommonJS whatever package.json is nearby.
//
// The editor owns the documents; the host tells this module what happened
// (`document_opened`, `document_changed`, ...) and this module keeps the
// extension's view of it. Columns are UTF-16 code units, as in JavaScript
// strings, so offsets from the host index `text` directly.
//
// Also here (M12): `workspace.getConfiguration` (VS Code's built-in defaults,
// the extension's declared ones and `configurationDefaults`, under the
// editor's settings, under what the extension wrote with `update()`, which
// stays in the runtime) and `workspace.fs` over the local filesystem. File
// watchers, `findFiles` and opening files from disk are in `files.cjs`;
// saving and the workspace folders go through the editor (`complete.cjs`).

const nodeFs = require('fs');
const nodePath = require('path');
const builtinDefaults = require('./settings-defaults.cjs');
const { setWordPattern, wordAt } = require('./words.cjs');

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
        process.stderr.write(
          `event listener failed: ${error && error.stack ? error.stack : error}\n`,
        );
      }
    }
  }

  dispose() {
    this._listeners.clear();
  }
}

// ---------------------------------------------------------------- Uri

// VS Code's own URI implementation, vendored unmodified from vscode-uri 3.2.0
// (MIT, see vendor/vscode-uri): parsing, escaping, Windows drive letters and
// UNC paths behave as they do for an extension running inside VS Code.
const { URI: Uri, Utils: UriUtils } = require('./vendor/vscode-uri/index.js');
Uri.joinPath = (base, ...segments) => UriUtils.joinPath(base, ...segments);

// ------------------------ Position, Range, TextEdit, WorkspaceEdit, ...
//
// VS Code's own classes (`extHostTypes/*.ts`, MIT), bundled by
// vendor/vscode-types/build.mjs. Only what the host uses is in the bundle.
const {
  Position,
  Range,
  Selection,
  TextEdit,
  WorkspaceEdit,
  Location,
  EndOfLine,
  Diagnostic,
  DiagnosticRelatedInformation,
  DiagnosticSeverity,
  DiagnosticTag,
  SnippetString,
  FileEditType,
  SymbolInformation,
  SymbolKind,
  SymbolTag,
} = require('./vendor/vscode-types/exthost-types.cjs');

// A WorkspaceEdit as the host wants it: text edits grouped by document in
// order of first touch, then file operations. VS Code keeps one flat list of
// entries; notebook entries, and new files that are not text, have no meaning
// here and are refused rather than dropped. (A `SnippetString` passed as the text of a
// plain `replace` is not detected: it is sent as the object it is.)
function workspaceEditToWire(edit) {
  const textOf = (contents) => {
    if (contents === undefined) return undefined;
    if (contents instanceof Uint8Array) {
      try {
        return new TextDecoder('utf-8', { fatal: true }).decode(contents);
      } catch {
        // Not text.
      }
    }
    throw new Error('a file can only be created with text by this host');
  };
  const range = (r) => ({
    start: { line: r.start.line, character: r.start.character },
    end: { line: r.end.line, character: r.end.character },
  });
  const documents = new Map();
  const file_operations = [];
  for (const entry of edit._allEntries()) {
    switch (entry._type) {
      case FileEditType.Text: {
        const key = entry.uri.toString();
        let group = documents.get(key);
        if (!group) {
          group = { uri: key, edits: [] };
          documents.set(key, group);
        }
        group.edits.push({ range: range(entry.edit.range), new_text: entry.edit.newText });
        break;
      }
      case FileEditType.File: {
        const options = entry.options || {};
        if (!entry.from) {
          file_operations.push({
            kind: 'create',
            uri: entry.to.toString(),
            overwrite: !!options.overwrite,
            ignore_if_exists: !!options.ignoreIfExists,
            contents: textOf(options.contents),
          });
        } else if (!entry.to) {
          file_operations.push({
            kind: 'delete',
            uri: entry.from.toString(),
            recursive: !!options.recursive,
            ignore_if_not_exists: !!options.ignoreIfNotExists,
          });
        } else {
          file_operations.push({
            kind: 'rename',
            old_uri: entry.from.toString(),
            new_uri: entry.to.toString(),
            overwrite: !!options.overwrite,
            ignore_if_exists: !!options.ignoreIfExists,
          });
        }
        break;
      }
      default:
        throw new Error('snippet and notebook edits are not supported by this host');
    }
  }
  return { text_edits: [...documents.values()], file_operations };
}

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
        lines.push({
          start,
          text: this._text.slice(start, match.index),
          breakLength: match[0].length,
        });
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

  getWordRangeAtPosition(position, regexp) {
    const { line, character } = this.validatePosition(position);
    const word = wordAt(this._index()[line].text, character, this.languageId, regexp);
    return word ? new Range(line, word[0], line, word[1]) : undefined;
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
      rangeIncludingLineBreak:
        line < lines.length - 1
          ? new Range(line, 0, line + 1, 0)
          : new Range(line, 0, line, text.length),
      firstNonWhitespaceCharacterIndex: first,
      isEmptyOrWhitespace: first === text.length,
      _breakLength: breakLength,
    };
  }
}

// ----------------------------------------------------------- workspace

const FileType = Object.freeze({ Unknown: 0, File: 1, Directory: 2, SymbolicLink: 64 });

// What a declared setting with no `default` has, by its type, as in VS Code
// (`configurationRegistry.ts`): a string is '', an array is [], an unknown
// type is null.
function implicitDefault(type) {
  switch (Array.isArray(type) ? type[0] : type) {
    case 'boolean':
      return false;
    case 'integer':
    case 'number':
      return 0;
    case 'string':
      return '';
    case 'array':
      return [];
    case 'object':
      return {};
    default:
      return null;
  }
}

// `contributes.configuration` is one object or an array of them; each has
// `properties` keyed by the full setting name. `contributes.
// configurationDefaults` sets values of other settings, language overrides
// (`"[xml]": { ... }`) included.
function declaredDefaults(extensionDir) {
  const defaults = {};
  try {
    const manifest = JSON.parse(
      nodeFs.readFileSync(nodePath.join(extensionDir, 'package.json'), 'utf8'),
    );
    const configuration = manifest.contributes && manifest.contributes.configuration;
    for (const section of [].concat(configuration || [])) {
      for (const [key, schema] of Object.entries(section.properties || {})) {
        if (schema && typeof schema === 'object') {
          defaults[key] =
            schema.default !== undefined ? schema.default : implicitDefault(schema.type);
        }
      }
    }
    const overrides = manifest.contributes && manifest.contributes.configurationDefaults;
    if (overrides && typeof overrides === 'object') {
      for (const [key, value] of Object.entries(overrides)) {
        defaults[key] = value;
      }
    }
  } catch {
    // No readable manifest: no declared defaults.
  }
  return defaults;
}

// How long `waitUntil` promises are waited for, as in VS Code: a slow
// listener must not hold up a save or a file operation.
const WAIT_UNTIL_MS = 1000;

// Fires `emitter` with `event`, which gains `waitUntil(promise)`; resolves
// with what the promises resolved to, in order. A promise that rejects, or
// that is still pending after WAIT_UNTIL_MS, counts for nothing — the
// others still do.
async function fireWaitUntil(emitter, event) {
  const waiting = [];
  event.waitUntil = (promise) => {
    waiting.push(Promise.resolve(promise));
  };
  event.token = {
    isCancellationRequested: false,
    onCancellationRequested: () => new Disposable(() => {}),
  };
  emitter.fire(event);
  // `waitUntil` only works while the event is being fired, as in VS Code.
  event.waitUntil = () => {
    throw new Error('waitUntil can only be called synchronously while the event is fired');
  };
  if (waiting.length === 0) {
    return [];
  }
  let timer;
  const timeout = new Promise((resolve) => {
    timer = setTimeout(() => resolve(undefined), WAIT_UNTIL_MS);
  });
  const results = await Promise.all(
    waiting.map((promise) => Promise.race([promise.catch(() => undefined), timeout])),
  );
  clearTimeout(timer);
  return results;
}

// Merges several wire workspace edits into one: text edits of the same
// document go together, in order; file operations follow.
function mergeWireEdits(edits) {
  const documents = new Map();
  const file_operations = [];
  for (const edit of edits) {
    for (const group of edit.text_edits) {
      const known = documents.get(group.uri);
      if (known) {
        known.edits.push(...group.edits);
      } else {
        documents.set(group.uri, { uri: group.uri, edits: [...group.edits] });
      }
    }
    file_operations.push(...edit.file_operations);
  }
  return { text_edits: [...documents.values()], file_operations };
}

function createWorkspace(send, options) {
  // VS Code's own settings underneath the extension's declared ones.
  const defaults = {
    ...builtinDefaults,
    ...(options.extensionDir ? declaredDefaults(options.extensionDir) : {}),
  };
  let settings = {};
  // What the extension wrote with `update()`: the highest layer, kept here.
  const written = {};
  const configurationChanged = new EventEmitter();
  const documents = new Map(); // uri string -> TextDocument
  let folders = [];
  const pendingEdits = new Map();
  let nextEditId = 1;

  const opened = new EventEmitter();
  const changed = new EventEmitter();
  const saved = new EventEmitter();
  const closed = new EventEmitter();
  const willSave = new EventEmitter();
  const filesCreated = new EventEmitter();
  const filesDeleted = new EventEmitter();
  const filesRenamed = new EventEmitter();
  const willCreateFiles = new EventEmitter();
  const willDeleteFiles = new EventEmitter();
  const willRenameFiles = new EventEmitter();
  const foldersChanged = new EventEmitter();
  // Workspace Trust: the editor says whether the person trusts the folder
  // (`workspace_trust`). Trusted until told otherwise, as before the editor
  // could say it; as in VS Code, trust can be granted during a session but
  // only withdrawn by a restart, so a `false` after a `true` is ignored.
  let trusted = true;
  let trustStated = false;
  const trustGranted = new EventEmitter();

  const folderOf = (uri) => {
    const path = uri.path;
    let best;
    for (const folder of folders) {
      const root = folder.uri.path.replace(/\/+$/, '');
      const inside =
        folder.uri.scheme === uri.scheme &&
        folder.uri.authority === uri.authority &&
        (path === root || path.startsWith(root + '/'));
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
    if (path in written) {
      return written[path];
    }
    if (path in settings) {
      return settings[path];
    }
    if (path in defaults) {
      return defaults[path];
    }
    const prefix = path + '.';
    const nested = {};
    let found = false;
    for (const key of new Set([
      ...Object.keys(defaults),
      ...Object.keys(settings),
      ...Object.keys(written),
    ])) {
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

  // `getConfiguration(section, scope)`; a scope with a language id (a
  // document, or `{ languageId }`) reads that language's `[lang]` overrides
  // first.
  function getConfiguration(section, scope) {
    const prefix = section ? section + '.' : '';
    const full = (key) => prefix + key;
    const language = scope && (scope.languageId || (scope.document && scope.document.languageId));
    const overridden = (name) => {
      if (!language) {
        return undefined;
      }
      const table = valueAt('[' + language + ']');
      return table && typeof table === 'object' ? table[name] : undefined;
    };
    const read = (name) => {
      const override = overridden(name);
      return override !== undefined ? override : valueAt(name);
    };
    const configuration = {};
    // Own properties, like VS Code's: `{ ...configuration }` copies the
    // values (an extension does this to override a few of them).
    for (const key of new Set([
      ...Object.keys(defaults),
      ...Object.keys(settings),
      ...Object.keys(written),
    ])) {
      if (key.startsWith(prefix)) {
        const [head] = key.slice(prefix.length).split('.');
        configuration[head] = valueAt(full(head));
      }
    }
    Object.assign(configuration, {
      get: (key, defaultValue) => {
        const value = read(full(key));
        return value === undefined ? defaultValue : value;
      },
      has: (key) => read(full(key)) !== undefined,
      inspect: (key) => {
        const name = full(key);
        const user =
          name in written ? written[name] : name in settings ? settings[name] : undefined;
        return { key: name, defaultValue: defaults[name], globalValue: user };
      },
      // Kept in the runtime, over the editor's settings and the declared
      // defaults: the extension reads back what it wrote, and listeners hear
      // of it. The editor's own settings file is not rewritten.
      update: (key, value) => {
        const name = full(key);
        if (value === undefined) {
          delete written[name];
        } else {
          written[name] = value;
        }
        configurationChanged.fire({
          affectsConfiguration: (asked) =>
            name === asked || name.startsWith(asked + '.') || asked.startsWith(name + '.'),
        });
        return Promise.resolve();
      },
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
    (stats.isSymbolicLink() ? FileType.SymbolicLink : 0) |
      (stats.isDirectory() ? FileType.Directory : stats.isFile() ? FileType.File : 0) ||
    FileType.Unknown;
  const fs = {
    async readFile(uri) {
      // A `Buffer`, as in VS Code: extensions call its `toString()`.
      return nodeFs.promises.readFile(fsPath(uri));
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
      await nodeFs.promises.rm(fsPath(uri), {
        recursive: !!(delOptions && delOptions.recursive),
        force: false,
      });
    },
    async rename(source, target, renameOptions) {
      if (!(renameOptions && renameOptions.overwrite) && nodeFs.existsSync(fsPath(target))) {
        throw new Error(`${target.toString()} already exists`);
      }
      await nodeFs.promises.rename(fsPath(source), fsPath(target));
    },
    async copy(source, target, copyOptions) {
      await nodeFs.promises.cp(fsPath(source), fsPath(target), {
        recursive: true,
        force: !!(copyOptions && copyOptions.overwrite),
      });
    },
  };

  const workspace = {
    get isTrusted() {
      return trusted;
    },
    onDidGrantWorkspaceTrust: trustGranted.event,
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
    onWillSaveTextDocument: willSave.event,
    onDidCreateFiles: filesCreated.event,
    onDidDeleteFiles: filesDeleted.event,
    onDidRenameFiles: filesRenamed.event,
    onWillCreateFiles: willCreateFiles.event,
    onWillDeleteFiles: willDeleteFiles.event,
    onWillRenameFiles: willRenameFiles.event,
    onDidChangeWorkspaceFolders: foldersChanged.event,
    getWorkspaceFolder: folderOf,
    asRelativePath(pathOrUri, includeWorkspaceFolder) {
      const uri = typeof pathOrUri === 'string' ? Uri.file(pathOrUri) : pathOrUri.uri || pathOrUri;
      const folder = folderOf(uri);
      if (!folder) {
        return typeof pathOrUri === 'string' ? pathOrUri : uri.fsPath;
      }
      const relative = uri.path
        .slice(folder.uri.path.replace(/\/+$/, '').length)
        .replace(/^\/+/, '');
      return includeWorkspaceFolder && folders.length > 1 ? `${folder.name}/${relative}` : relative;
    },
    openTextDocument(target) {
      const uri = typeof target === 'string' ? Uri.file(target) : target.uri || target;
      const document = documents.get(uri.toString());
      return document
        ? Promise.resolve(document)
        : Promise.reject(
            new Error(
              `cannot open ${uri.toString()}: only documents the editor has opened are available`,
            ),
          );
    },
    applyEdit(edit) {
      const edit_id = nextEditId++;
      return new Promise((resolve) => {
        pendingEdits.set(edit_id, resolve);
        send({ type: 'apply_edit', edit_id, edit: workspaceEditToWire(edit) });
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
              changedKeys.some(
                (key) =>
                  key === section || key.startsWith(section + '.') || section.startsWith(key + '.'),
              ),
          });
        }
        return true;
      }
      case 'workspace_trust': {
        if (!trustStated) {
          trustStated = true;
          trusted = message.trusted === true;
        } else if (!trusted && message.trusted === true) {
          trusted = true;
          trustGranted.fire();
        }
        return true;
      }
      case 'workspace_folders': {
        const before = folders;
        folders = message.folders.map((f) => ({
          uri: Uri.parse(f.uri),
          name: f.name,
          index: f.index,
        }));
        const same = (a, b) => a.uri.toString() === b.uri.toString();
        const added = folders.filter((f) => !before.some((b) => same(f, b)));
        const removed = before.filter((b) => !folders.some((f) => same(f, b)));
        if (added.length || removed.length) {
          foldersChanged.fire({ added, removed });
        }
        return true;
      }
      case 'word_patterns': {
        for (const { language, pattern, flags } of message.patterns) {
          try {
            setWordPattern(language, new RegExp(pattern, flags));
          } catch {
            // Not one JavaScript reads: the language keeps the usual words.
          }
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
          const range = new Range(
            change.range.start.line,
            change.range.start.character,
            change.range.end.line,
            change.range.end.character,
          );
          text =
            text.slice(0, change.range_offset) +
            change.text +
            text.slice(change.range_offset + change.range_length);
          contentChanges.push({
            range,
            rangeOffset: change.range_offset,
            rangeLength: change.range_length,
            text: change.text,
          });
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
      case 'files_changed': {
        const files = message.files.map((file) => ({
          oldUri: file.old_uri && Uri.parse(file.old_uri),
          newUri: Uri.parse(file.uri),
        }));
        if (message.operation === 'rename') {
          filesRenamed.fire({ files: files.map(({ oldUri, newUri }) => ({ oldUri, newUri })) });
        } else {
          (message.operation === 'create' ? filesCreated : filesDeleted).fire({
            files: files.map((file) => file.newUri),
          });
        }
        return true;
      }
      case 'will_change_files':
        return (async () => {
          const files = message.files.map((file) => ({
            oldUri: file.old_uri && Uri.parse(file.old_uri),
            newUri: Uri.parse(file.uri),
          }));
          const rename = message.operation === 'rename';
          const emitter = rename
            ? willRenameFiles
            : message.operation === 'create'
              ? willCreateFiles
              : willDeleteFiles;
          const event = {
            files: rename
              ? files.map(({ oldUri, newUri }) => ({ oldUri, newUri }))
              : files.map((file) => file.newUri),
          };
          const results = await fireWaitUntil(emitter, event);
          const edits = results
            .filter((result) => result && typeof result._allEntries === 'function')
            .map(workspaceEditToWire);
          return {
            type: 'will_files_edit',
            edit: edits.length ? mergeWireEdits(edits) : undefined,
          };
        })();
      case 'will_save':
        return (async () => {
          const document = documents.get(Uri.parse(message.uri).toString());
          if (!document) {
            return { type: 'will_save_edits', edits: [] };
          }
          const results = await fireWaitUntil(willSave, { document, reason: message.reason });
          const edits = results
            .filter(Array.isArray)
            .flat()
            .filter((edit) => edit && edit.range)
            .map((edit) => ({
              range: {
                start: { line: edit.range.start.line, character: edit.range.start.character },
                end: { line: edit.range.end.line, character: edit.range.end.character },
              },
              new_text: edit.newText,
            }));
          return { type: 'will_save_edits', edits };
        })();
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

  // Documents the extension's content providers make up (`virtual:` and the
  // like): kept in `documents` like the editor's, but the shim owns them. At
  // most MAX_VIRTUAL stay open; the oldest are closed to make room.
  const MAX_VIRTUAL = 256;
  const virtual = new Map(); // uri string -> the document the shim made
  // Whether `key` is still the shim's own document: the editor may have
  // opened (or closed and reopened) a document with the same uri since.
  const owned = (key) => virtual.has(key) && documents.get(key) === virtual.get(key);
  Object.defineProperty(workspace, '_virtualDocuments', {
    enumerable: false,
    value: {
      open(uri, text, languageId = 'plaintext') {
        const key = uri.toString();
        const known = documents.get(key);
        if (known) {
          this.update(uri, text);
          return known;
        }
        for (const old of [...virtual.keys()]) {
          if (!owned(old)) virtual.delete(old);
        }
        while (virtual.size >= MAX_VIRTUAL) {
          const [oldest, gone] = virtual.entries().next().value;
          virtual.delete(oldest);
          documents.delete(oldest);
          gone.isClosed = true;
          closed.fire(gone);
        }
        const document = new TextDocument(uri, languageId, 1, text);
        documents.set(key, document);
        virtual.set(key, document);
        opened.fire(document);
        return document;
      },
      // The new text replaces the old one as a whole. Does nothing to a
      // document the editor owns.
      update(uri, text) {
        const key = uri.toString();
        const document = documents.get(key);
        if (!document || !owned(key) || document._text === text) {
          return;
        }
        const old = document._text;
        const range = new Range(document.positionAt(0), document.positionAt(old.length));
        document._set(text);
        document.version += 1;
        changed.fire({
          document,
          contentChanges: [{ range, rangeOffset: 0, rangeLength: old.length, text }],
          reason: undefined,
        });
      },
      isVirtual: (uri) => owned(uri.toString()),
    },
  });

  const requestTypes = ['will_change_files', 'will_save'];
  return { workspace, handle, requestTypes };
}

// The classes, for `languages.cjs` to build on.
const classes = {
  Disposable,
  EventEmitter,
  Uri,
  Position,
  Range,
  Selection,
  TextEdit,
  WorkspaceEdit,
  Location,
  Diagnostic,
  DiagnosticSeverity,
  DiagnosticTag,
  SnippetString,
  workspaceEditToWire,
};

module.exports = function createWorkspaceApi(send, options = {}) {
  const { workspace, handle, requestTypes } = createWorkspace(send, options);
  return {
    handle,
    requestTypes,
    api: {
      Disposable,
      EventEmitter,
      Uri,
      Position,
      Range,
      Selection,
      TextEdit,
      WorkspaceEdit,
      Location,
      SymbolInformation,
      SymbolKind,
      SymbolTag,
      EndOfLine,
      FileType,
      workspace,
    },
  };
};

module.exports.classes = classes;
