'use strict';

// API members that language clients and other extensions call while they
// start, that this host does not route to the editor yet (PLAN.md §29 M12).
//
// Calling them does not throw, so an extension starts; they just do
// nothing: a registered provider is never asked, an event never fires.
// None is listed in `SHIM_APIS` (crates/native-osscode-runtime), so the
// compatibility analyzer still reports what an extension relies on that
// the host does not provide. Anything not here and not elsewhere in the shim
// is absent, and calling it throws.

const { Disposable, EventEmitter, Range, Position } = require('./workspace.cjs').classes;

// `languages.register*Provider` calls: the names are exactly `vscode.d.ts`'s
// (a Rust test in native-osscode-compat checks every name in this file).
const PROVIDERS = [
  'registerCallHierarchyProvider', 'registerCodeLensProvider', 'registerColorProvider',
  'registerDeclarationProvider', 'registerDocumentDropEditProvider', 'registerDocumentHighlightProvider',
  'registerDocumentLinkProvider', 'registerDocumentPasteEditProvider',
  'registerDocumentRangeSemanticTokensProvider', 'registerDocumentSemanticTokensProvider',
  'registerDocumentSymbolProvider', 'registerEvaluatableExpressionProvider', 'registerFoldingRangeProvider',
  'registerImplementationProvider', 'registerInlayHintsProvider', 'registerInlineCompletionItemProvider',
  'registerInlineValuesProvider', 'registerLinkedEditingRangeProvider', 'registerOnTypeFormattingEditProvider',
  'registerReferenceProvider', 'registerRenameProvider', 'registerSelectionRangeProvider',
  'registerSignatureHelpProvider', 'registerTypeDefinitionProvider', 'registerTypeHierarchyProvider',
  'registerWorkspaceSymbolProvider',
];

const EVENTS = {
  workspace: [
    'onWillSaveTextDocument', 'onDidCreateFiles', 'onDidDeleteFiles', 'onDidRenameFiles',
    'onWillCreateFiles', 'onWillDeleteFiles', 'onWillRenameFiles', 'onDidOpenNotebookDocument',
    'onDidCloseNotebookDocument', 'onDidChangeNotebookDocument', 'onDidSaveNotebookDocument',
    'onDidGrantWorkspaceTrust',
  ],
  languages: ['onDidChangeDiagnostics'],
  window: [
    'onDidChangeVisibleTextEditors', 'onDidChangeTextEditorSelection',
    'onDidChangeTextEditorVisibleRanges', 'onDidChangeWindowState', 'onDidOpenTerminal',
    'onDidCloseTerminal',
  ],
};

class CancellationTokenSource {
  constructor() {
    this._emitter = new EventEmitter();
    this.token = {
      isCancellationRequested: false,
      onCancellationRequested: this._emitter.event,
    };
  }

  cancel() {
    if (!this.token.isCancellationRequested) {
      this.token.isCancellationRequested = true;
      this._emitter.fire(undefined);
    }
  }

  dispose() {
    this._emitter.dispose();
  }
}

class CancellationError extends Error {
  constructor() {
    super('Canceled');
    this.name = 'Canceled';
  }
}

class Selection extends Range {
  constructor(anchorOrLine, activeOrCharacter, endLine, endCharacter) {
    const anchor = typeof anchorOrLine === 'number' ? new Position(anchorOrLine, activeOrCharacter) : anchorOrLine;
    const active = typeof anchorOrLine === 'number' ? new Position(endLine, endCharacter) : activeOrCharacter;
    super(anchor, active);
    this.anchor = anchor;
    this.active = active;
  }

  get isReversed() {
    return this.anchor.isAfter(this.active);
  }
}

// Adds what `api` lacks; never replaces anything.
module.exports = function addAccepted(api) {
  const missing = (namespace, name) => !(name in api[namespace]);
  const define = (namespace, name, value) => {
    if (missing(namespace, name)) {
      api[namespace][name] = value;
    }
  };

  for (const provider of PROVIDERS) {
    define('languages', provider, () => new Disposable(() => {}));
  }
  for (const [namespace, names] of Object.entries(EVENTS)) {
    for (const name of names) {
      define(namespace, name, new EventEmitter().event);
    }
  }
  define('workspace', 'registerTextDocumentContentProvider', () => new Disposable(() => {}));
  define('workspace', 'registerFileSystemProvider', () => new Disposable(() => {}));
  define('workspace', 'notebookDocuments', []);
  define('window', 'tabGroups', {
    all: [],
    activeTabGroup: { tabs: [], isActive: true, viewColumn: 1 },
    onDidChangeTabs: new EventEmitter().event,
    onDidChangeTabGroups: new EventEmitter().event,
  });
  api.tasks = api.tasks || {};
  define('tasks', 'registerTaskProvider', () => new Disposable(() => {}));

  // Runs the task now; progress is not shown. Resolves with its result, as
  // VS Code's does.
  define('window', 'withProgress', (options, task) => {
    const source = new CancellationTokenSource();
    return Promise.resolve(task({ report() {} }, source.token));
  });

  for (const [name, value] of Object.entries({ CancellationTokenSource, CancellationError, Selection })) {
    if (!(name in api)) {
      api[name] = value;
    }
  }
};
