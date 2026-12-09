'use strict';

// The files side of `vscode.workspace` (what `workspace.cjs` leaves out):
// `findFiles`, file system watchers that fire, `openTextDocument` for files
// the editor has not opened, `encode`/`decode`, `rootPath`.
//
// Everything that walks the disk is bounded: a workspace with a million
// files is a slow answer, never a stuck or exhausted runtime.

const nodeFs = require('fs');
const nodePath = require('path');
const { Disposable, EventEmitter, Uri } = require('./workspace.cjs').classes;
const { matches, RelativePattern, toRegExp } = require('./glob.cjs');

const MAX_VISITED = 250000;
const DEFAULT_MAX_RESULTS = 20000;
const MAX_DOCUMENT_BYTES = 50 * 1024 * 1024;
const MAX_WATCHED_DIRECTORIES = 4096;

// Directories no watcher looks into: their churn is not the extension's
// business (VS Code's `files.watcherExclude` says the same).
const WATCHER_SKIPS = new Set(['.git', 'node_modules', '.hg', '.svn', 'target', '.cache']);

// Language ids by extension, for documents read from disk. The editor knows
// better when it opened the file; this is the fallback.
const LANGUAGE_BY_EXTENSION = {
  '.js': 'javascript',
  '.mjs': 'javascript',
  '.cjs': 'javascript',
  '.jsx': 'javascriptreact',
  '.ts': 'typescript',
  '.mts': 'typescript',
  '.cts': 'typescript',
  '.tsx': 'typescriptreact',
  '.json': 'json',
  '.jsonc': 'jsonc',
  '.md': 'markdown',
  '.markdown': 'markdown',
  '.html': 'html',
  '.htm': 'html',
  '.css': 'css',
  '.scss': 'scss',
  '.less': 'less',
  '.py': 'python',
  '.rs': 'rust',
  '.go': 'go',
  '.java': 'java',
  '.c': 'c',
  '.h': 'c',
  '.cpp': 'cpp',
  '.cc': 'cpp',
  '.hpp': 'cpp',
  '.cs': 'csharp',
  '.rb': 'ruby',
  '.php': 'php',
  '.sh': 'shellscript',
  '.bash': 'shellscript',
  '.yml': 'yaml',
  '.yaml': 'yaml',
  '.toml': 'toml',
  '.xml': 'xml',
  '.sql': 'sql',
  '.lua': 'lua',
  '.swift': 'swift',
  '.kt': 'kotlin',
  '.vue': 'vue',
  '.svelte': 'svelte',
  '.txt': 'plaintext',
};

const DEFAULT_FILES_EXCLUDE = [
  '**/.git',
  '**/.svn',
  '**/.hg',
  '**/CVS',
  '**/.DS_Store',
  '**/Thumbs.db',
];

module.exports = function addFiles(api, internals) {
  const { workspace } = api;
  const send = internals.send;

  const roots = () => (workspace.workspaceFolders || []).map((folder) => folder.uri.fsPath);

  // The patterns of `exclude`: a glob string, a RelativePattern, or (from
  // settings) an object `{ glob: boolean }`. `undefined` is the
  // `files.exclude` setting; `null` is nothing.
  function excludePatterns(exclude) {
    if (exclude === null) return [];
    if (exclude === undefined) {
      const configured = workspace.getConfiguration('files').get('exclude');
      const patterns =
        configured && typeof configured === 'object'
          ? Object.entries(configured)
              .filter(([, on]) => on === true)
              .map(([glob]) => glob)
          : [];
      return patterns.length ? patterns : DEFAULT_FILES_EXCLUDE;
    }
    return [exclude];
  }

  const isExcluded = (patterns, fsPath, root) =>
    patterns.some((pattern) => matches(pattern, fsPath, root));

  async function findFiles(include, exclude, maxResults, token) {
    const limit = Math.min(
      maxResults === undefined ? DEFAULT_MAX_RESULTS : Math.max(0, maxResults),
      DEFAULT_MAX_RESULTS,
    );
    const excluded = excludePatterns(exclude);
    const results = [];
    if (limit === 0) return results;
    const bases = include instanceof RelativePattern ? [include.baseUri.fsPath] : roots();
    let visited = 0;
    for (const root of bases) {
      const pending = [root];
      while (pending.length) {
        if (token && token.isCancellationRequested) return results;
        const directory = pending.pop();
        let entries;
        try {
          entries = await nodeFs.promises.readdir(directory, { withFileTypes: true });
        } catch {
          continue;
        }
        for (const entry of entries) {
          if (++visited > MAX_VISITED) return results;
          const path = nodePath.join(directory, entry.name);
          if (isExcluded(excluded, path, root)) continue;
          if (entry.isDirectory()) {
            pending.push(path);
          } else if (entry.isFile() || entry.isSymbolicLink()) {
            if (matches(include, path, root)) {
              results.push(Uri.file(path));
              if (results.length >= limit) return results;
            }
          }
        }
      }
    }
    return results;
  }

  // ------------------------------------------------------------ watchers

  // One real watcher per directory (non-recursive, so that the directories
  // no one cares about are not watched), added as directories appear. Lazy:
  // nothing is watched until someone listens.
  const watchedDirectories = new Map(); // directory -> { fsWatcher, listeners:Set }
  let warnedAboutLimit = false;

  function watchDirectory(directory, listener) {
    let watched = watchedDirectories.get(directory);
    if (!watched) {
      if (watchedDirectories.size >= MAX_WATCHED_DIRECTORIES) {
        if (!warnedAboutLimit) {
          warnedAboutLimit = true;
          process.stderr.write(
            `file watchers: more than ${MAX_WATCHED_DIRECTORIES} directories; the rest are not watched\n`,
          );
        }
        return null;
      }
      let fsWatcher;
      try {
        fsWatcher = nodeFs.watch(directory, { persistent: false }, (event, name) => {
          if (name)
            for (const each of [...watched.listeners])
              each(event, nodePath.join(directory, String(name)));
        });
        fsWatcher.on('error', () => {});
      } catch {
        return null;
      }
      watched = { fsWatcher, listeners: new Set() };
      watchedDirectories.set(directory, watched);
    }
    watched.listeners.add(listener);
    return () => {
      watched.listeners.delete(listener);
      if (watched.listeners.size === 0) {
        try {
          watched.fsWatcher.close();
        } catch {
          // already closed
        }
        watchedDirectories.delete(directory);
      }
    };
  }

  function createFileSystemWatcher(
    globPattern,
    ignoreCreateEvents,
    ignoreChangeEvents,
    ignoreDeleteEvents,
  ) {
    const created = new EventEmitter();
    const changed = new EventEmitter();
    const deleted = new EventEmitter();
    const unwatch = [];
    let started = false;
    let disposed = false;
    const known = new Set(); // files seen, to tell created from changed
    // A watcher that names a skipped directory (`**/node_modules/**`) wants it.
    const patternText =
      typeof globPattern === 'string' ? globPattern : String(globPattern.pattern || '');
    const skipped = (name) => WATCHER_SKIPS.has(name) && !patternText.includes(name);

    const base = globPattern instanceof RelativePattern ? [globPattern.baseUri.fsPath] : roots();
    const reallyIgnore = {
      create: !!ignoreCreateEvents,
      change: !!ignoreChangeEvents,
      delete: !!ignoreDeleteEvents,
    };

    async function addTree(root, directory) {
      const pending = [directory];
      while (pending.length) {
        const current = pending.pop();
        const stop = watchDirectory(current, (event, path) => onEvent(root, event, path));
        if (stop) unwatch.push(stop);
        let entries;
        try {
          entries = await nodeFs.promises.readdir(current, { withFileTypes: true });
        } catch {
          continue;
        }
        for (const entry of entries) {
          const path = nodePath.join(current, entry.name);
          if (entry.isDirectory()) {
            if (!skipped(entry.name)) pending.push(path);
          } else if (matches(globPattern, path, root)) {
            known.add(path);
          }
        }
      }
    }

    function onEvent(root, event, path) {
      if (disposed) return;
      let stats = null;
      try {
        stats = nodeFs.statSync(path);
      } catch {
        // gone
      }
      if (stats && stats.isDirectory()) {
        if (event === 'rename' && !skipped(nodePath.basename(path))) addTree(root, path);
        return;
      }
      if (!matches(globPattern, path, root)) return;
      const uri = Uri.file(path);
      if (!stats) {
        if (known.delete(path) && !reallyIgnore.delete) deleted.fire(uri);
      } else if (!known.has(path)) {
        known.add(path);
        if (!reallyIgnore.create) created.fire(uri);
      } else if (!reallyIgnore.change) {
        changed.fire(uri);
      }
    }

    function start() {
      if (started || disposed) return;
      started = true;
      for (const root of base) addTree(root, root);
    }

    // Listening starts the watching.
    const lazy = (emitter) => (listener, thisArg, disposables) => {
      start();
      return emitter.event(listener, thisArg, disposables);
    };

    return {
      ignoreCreateEvents: reallyIgnore.create,
      ignoreChangeEvents: reallyIgnore.change,
      ignoreDeleteEvents: reallyIgnore.delete,
      onDidCreate: lazy(created),
      onDidChange: lazy(changed),
      onDidDelete: lazy(deleted),
      dispose() {
        disposed = true;
        unwatch.splice(0).forEach((stop) => stop());
        created.dispose();
        changed.dispose();
        deleted.dispose();
      },
    };
  }

  // ----------------------------------------------------------- documents

  const untitled = { count: 0 };
  const originalOpen = workspace.openTextDocument.bind(workspace);

  // Documents the editor has open are returned as they are. Others are read
  // from disk (file: URIs) and kept open by the shim, like the ones an
  // extension's content provider makes. `{ language, content }` makes an
  // untitled document.
  workspace.openTextDocument = async function openTextDocument(target) {
    const virtual = workspace._virtualDocuments;
    if (
      target === undefined ||
      (target &&
        typeof target === 'object' &&
        !target.scheme &&
        !target.uri &&
        ('content' in target || 'language' in target))
    ) {
      const options = target || {};
      const uri = Uri.from({ scheme: 'untitled', path: `Untitled-${++untitled.count}` });
      return virtual.open(uri, options.content || '', options.language || 'plaintext');
    }
    const uri = typeof target === 'string' ? Uri.file(target) : target.uri || target;
    try {
      return await originalOpen(uri);
    } catch (error) {
      if (uri.scheme !== 'file') throw error;
      let stats;
      try {
        stats = await nodeFs.promises.stat(uri.fsPath);
      } catch {
        throw new Error(`cannot open ${uri.toString()}: file not found`);
      }
      if (!stats.isFile()) throw new Error(`cannot open ${uri.toString()}: not a file`);
      if (stats.size > MAX_DOCUMENT_BYTES)
        throw new Error(`cannot open ${uri.toString()}: larger than ${MAX_DOCUMENT_BYTES} bytes`);
      const buffer = await nodeFs.promises.readFile(uri.fsPath);
      if (buffer.includes(0)) throw new Error(`cannot open ${uri.toString()}: it is a binary file`);
      const language =
        LANGUAGE_BY_EXTENSION[nodePath.extname(uri.fsPath).toLowerCase()] || 'plaintext';
      return virtual.open(uri, buffer.toString('utf8'), language);
    }
  };

  Object.assign(workspace, {
    findFiles,
    createFileSystemWatcher,
    encode: (content) => new TextEncoder().encode(String(content)),
    decode: (content) => new TextDecoder().decode(content),
    workspaceFile: undefined,
  });
  Object.defineProperty(workspace, 'rootPath', {
    enumerable: true,
    get() {
      const folders = workspace.workspaceFolders;
      return folders && folders[0].uri.fsPath;
    },
  });
  api.RelativePattern = RelativePattern;
};

module.exports.LANGUAGE_BY_EXTENSION = LANGUAGE_BY_EXTENSION;
module.exports.toRegExp = toRegExp;
module.exports.Disposable = Disposable;
