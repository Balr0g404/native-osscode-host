'use strict';

// The `vscode.languages` part of the `vscode` shim (docs/PLAN.md §29 M11), shared
// by the Node and Deno mini-hosts: diagnostics an extension reports, and the
// completion, hover, definition and document formatting providers it
// registers. The host calls providers with `provide_*` requests; each is
// answered with the matching response message.
//
// Providers see the documents `workspace.js` mirrors from the editor, so a
// request for a document the editor has not opened fails with an error.

const {
  Disposable,
  EventEmitter,
  Position,
  Range,
  Uri,
  Location,
  Diagnostic,
  DiagnosticSeverity,
  DiagnosticTag,
  SnippetString,
  workspaceEditToWire,
} = require('./workspace.cjs').classes;

const CompletionItemKind = Object.freeze(
  Object.fromEntries(
    [
      'Text',
      'Method',
      'Function',
      'Constructor',
      'Field',
      'Variable',
      'Class',
      'Interface',
      'Module',
      'Property',
      'Unit',
      'Value',
      'Enum',
      'Keyword',
      'Snippet',
      'Color',
      'File',
      'Reference',
      'Folder',
      'EnumMember',
      'Constant',
      'Struct',
      'Event',
      'Operator',
      'TypeParameter',
    ].flatMap((name, index) => [
      [name, index],
      [index, name],
    ]),
  ),
);
const CompletionTriggerKind = Object.freeze({
  Invoke: 0,
  TriggerCharacter: 1,
  TriggerForIncompleteCompletions: 2,
});

const LanguageStatusSeverity = Object.freeze({ Information: 0, Warning: 1, Error: 2 });

// `CodeActionKind` values are dotted paths; one contains another when it is
// a prefix of it at a dot boundary.
class CodeActionKind {
  constructor(value) {
    this.value = value;
  }

  append(parts) {
    return new CodeActionKind(this.value ? `${this.value}.${parts}` : parts);
  }

  intersects(other) {
    return this.contains(other) || other.contains(this);
  }

  contains(other) {
    return this.value === other.value || other.value.startsWith(this.value + '.');
  }
}
CodeActionKind.Empty = new CodeActionKind('');
CodeActionKind.QuickFix = new CodeActionKind('quickfix');
CodeActionKind.Refactor = new CodeActionKind('refactor');
CodeActionKind.RefactorExtract = CodeActionKind.Refactor.append('extract');
CodeActionKind.RefactorInline = CodeActionKind.Refactor.append('inline');
CodeActionKind.RefactorRewrite = CodeActionKind.Refactor.append('rewrite');
CodeActionKind.Source = new CodeActionKind('source');
CodeActionKind.SourceOrganizeImports = CodeActionKind.Source.append('organizeImports');
CodeActionKind.SourceFixAll = CodeActionKind.Source.append('fixAll');

class CodeAction {
  constructor(title, kind) {
    this.title = title;
    this.kind = kind;
  }
}

class MarkdownString {
  constructor(value = '', supportThemeIcons = false) {
    this.value = value;
    this.supportThemeIcons = supportThemeIcons;
  }

  appendText(value) {
    this.value += value.replace(/[\\`*_{}[\]()#+\-.!]/g, '\\$&');
    return this;
  }

  appendMarkdown(value) {
    this.value += value;
    return this;
  }

  appendCodeblock(code, language = '') {
    this.value += `\n\`\`\`${language}\n${code}\n\`\`\`\n`;
    return this;
  }
}

class CompletionItem {
  constructor(label, kind) {
    this.label = label;
    this.kind = kind;
  }
}

class CompletionList {
  constructor(items = [], isIncomplete = false) {
    this.items = items;
    this.isIncomplete = isIncomplete;
  }
}

class Hover {
  constructor(contents, range) {
    this.contents = Array.isArray(contents) ? contents : [contents];
    this.range = range;
  }
}

class DiagnosticCollection {
  constructor(name, send, onDispose, onChange = () => {}) {
    this.name = name;
    this._send = send;
    this._onDispose = onDispose;
    this._onChange = onChange;
    this._entries = new Map(); // uri string -> [uri, diagnostics]
    this._disposed = false;
  }

  set(uriOrEntries, diagnostics) {
    if (Array.isArray(uriOrEntries)) {
      // One change for the whole batch.
      const onChange = this._onChange;
      const uris = [];
      this._onChange = (changed) => uris.push(...changed);
      try {
        for (const [uri, list] of uriOrEntries) {
          this.set(uri, list);
        }
      } finally {
        this._onChange = onChange;
        if (uris.length) onChange(uris);
      }
      return;
    }
    if (!diagnostics) {
      this.delete(uriOrEntries);
      return;
    }
    this._entries.set(uriOrEntries.toString(), [uriOrEntries, [...diagnostics]]);
    this._send({
      type: 'set_diagnostics',
      collection: this.name,
      uri: uriOrEntries.toString(),
      diagnostics: diagnostics.map(diagnosticToWire),
    });
    this._onChange([uriOrEntries]);
  }

  delete(uri) {
    if (this._entries.delete(uri.toString())) {
      this._send({ type: 'clear_diagnostics', collection: this.name, uri: uri.toString() });
      this._onChange([uri]);
    }
  }

  clear() {
    const uris = [...this._entries.values()].map(([uri]) => uri);
    this._entries.clear();
    this._send({ type: 'clear_diagnostics', collection: this.name });
    if (uris.length) this._onChange(uris);
  }

  forEach(callback, thisArg) {
    for (const [uri, diagnostics] of this._entries.values()) {
      callback.call(thisArg, uri, diagnostics, this);
    }
  }

  get(uri) {
    const entry = this._entries.get(uri.toString());
    return entry ? entry[1] : undefined;
  }

  has(uri) {
    return this._entries.has(uri.toString());
  }

  dispose() {
    if (!this._disposed) {
      this._disposed = true;
      this.clear();
      this._onDispose();
    }
  }
}

// Positions as unsigned integers: an extension can build `new Position(1.5, 0)`
// or one with NaN, which the host could not read.
const wireInt = (n) => (Number.isFinite(n) && n >= 0 ? Math.min(Math.trunc(n), 0xffffffff) : 0);

// The same document once, in the order it first appears.
function uniqueUris(uris) {
  const seen = new Set();
  return uris.filter((uri) => !seen.has(uri.toString()) && seen.add(uri.toString()));
}

function rangeToWire(range) {
  return {
    start: { line: wireInt(range.start.line), character: wireInt(range.start.character) },
    end: { line: wireInt(range.end.line), character: wireInt(range.end.character) },
  };
}

function diagnosticToWire(diagnostic) {
  const wire = {
    range: rangeToWire(diagnostic.range),
    message: diagnostic.message,
    severity: diagnostic.severity === undefined ? 0 : diagnostic.severity,
  };
  if (diagnostic.source !== undefined) {
    wire.source = String(diagnostic.source);
  }
  if (diagnostic.code !== undefined && diagnostic.code !== null) {
    wire.code = String(
      typeof diagnostic.code === 'object' ? diagnostic.code.value : diagnostic.code,
    );
  }
  if (diagnostic.tags && diagnostic.tags.length) {
    wire.tags = [...diagnostic.tags];
  }
  return wire;
}

// A string and a MarkdownString are Markdown; `{ language, value }` is a
// code block — the three forms of `MarkedString`.
function markupToWire(content) {
  if (typeof content === 'string') {
    return { value: content, markdown: true };
  }
  if (content && typeof content.language === 'string') {
    return { value: `\`\`\`${content.language}\n${content.value}\n\`\`\``, markdown: true };
  }
  return { value: content.value, markdown: true };
}

function selectorToWire(selector) {
  const filters = Array.isArray(selector) ? selector : [selector];
  return filters.map((filter) => {
    if (typeof filter === 'string') {
      return { language: filter };
    }
    const wire = {};
    if (filter.language !== undefined) wire.language = filter.language;
    if (filter.scheme !== undefined) wire.scheme = filter.scheme;
    if (filter.pattern !== undefined)
      wire.pattern = typeof filter.pattern === 'string' ? filter.pattern : filter.pattern.pattern;
    return wire;
  });
}

// `*` and `?` within a segment, `**` across them, `{a,b}` alternatives.
function globToRegExp(pattern) {
  let source = '';
  let depth = 0;
  for (let i = 0; i < pattern.length; i += 1) {
    const c = pattern[i];
    if (c === '*') {
      if (pattern[i + 1] === '*') {
        i += pattern[i + 2] === '/' ? 2 : 1;
        source += pattern[i] === '/' ? '(?:.*/)?' : '.*';
      } else {
        source += '[^/]*';
      }
    } else if (c === '?') {
      source += '[^/]';
    } else if (c === '{') {
      depth += 1;
      source += '(?:';
    } else if (c === '}' && depth > 0) {
      depth -= 1;
      source += ')';
    } else if (c === ',' && depth > 0) {
      source += '|';
    } else {
      source += c.replace(/[.+^$()|[\]\\]/g, '\\$&');
    }
  }
  return new RegExp(`^${source}$`, 'i');
}

// VS Code's `languages.match`: 0 when nothing selects the document, higher
// when the selection is more specific (an exact language beats `*`).
function matchSelector(selector, document) {
  let best = 0;
  for (const filter of Array.isArray(selector) ? selector : [selector]) {
    const wire = typeof filter === 'string' ? { language: filter } : filter;
    let score = 10;
    if (wire.language !== undefined) {
      score =
        wire.language === document.languageId
          ? Math.min(score, 10)
          : wire.language === '*'
            ? Math.min(score, 5)
            : 0;
    }
    if (score && wire.scheme !== undefined) {
      score =
        wire.scheme === document.uri.scheme ? score : wire.scheme === '*' ? Math.min(score, 5) : 0;
    }
    if (score && wire.pattern !== undefined) {
      const pattern = typeof wire.pattern === 'string' ? wire.pattern : wire.pattern.pattern;
      score = globToRegExp(pattern).test(document.uri.path) ? score : 0;
    }
    best = Math.max(best, score);
  }
  return best;
}

// Locations as providers return them: a Location, an array of them, or
// `LocationLink`s (named by `targetUri` / `targetRange`).
function locationsToWire(result) {
  const found = result ? (Array.isArray(result) ? result : [result]) : [];
  return found.map((entry) => ({
    uri: (entry.targetUri || entry.uri).toString(),
    range: rangeToWire(entry.targetSelectionRange || entry.targetRange || entry.range),
  }));
}

// The events of the providers that can say their answers changed (the
// content provider's `onDidChange` is handled with it).
const CHANGE_EVENTS = [
  'onDidChangeCodeLenses',
  'onDidChangeInlayHints',
  'onDidChangeSemanticTokens',
  'onDidChangeFoldingRanges',
  'onDidChangeInlineValues',
];

const NEVER_CANCELLED = Object.freeze({
  isCancellationRequested: false,
  onCancellationRequested: () => new Disposable(() => {}),
});

module.exports = function createLanguagesApi(send, workspace) {
  const collections = new Set();
  const diagnosticsChanged = new EventEmitter();
  const providers = new Map(); // id -> { kind, provider }
  let forgetProvider; // set once the features exist
  let nextProviderId = 1;

  function register(kind, selector, provider, triggerCharacters = [], options = undefined) {
    const provider_id = nextProviderId++;
    providers.set(provider_id, {
      kind,
      provider,
      selector: Array.isArray(selector) ? [...selector] : selector,
    });
    const message = {
      type: 'register_provider',
      provider_id,
      kind,
      selector: selectorToWire(selector),
    };
    if (triggerCharacters.length) {
      message.trigger_characters = triggerCharacters;
    }
    if (options && Object.keys(options).length) {
      message.options = options;
    }
    // Providers that can say what they answer changed: the editor asks again.
    // Several changes in one turn are one message. Subscribed before the
    // provider is announced: a provider whose event throws is not registered.
    let changePending = false;
    const subscriptions = [];
    try {
      for (const name of CHANGE_EVENTS) {
        if (typeof provider[name] === 'function') {
          subscriptions.push(
            provider[name](() => {
              if (!changePending) {
                changePending = true;
                setTimeout(() => {
                  changePending = false;
                  if (providers.has(provider_id)) send({ type: 'provider_changed', provider_id });
                }, 0);
              }
            }),
          );
        }
      }
    } catch (error) {
      providers.delete(provider_id);
      subscriptions.forEach(
        (subscription) => subscription && subscription.dispose && subscription.dispose(),
      );
      throw error;
    }
    send(message);
    const disposable = new Disposable(() => {
      providers.delete(provider_id);
      subscriptions.forEach(
        (subscription) => subscription && subscription.dispose && subscription.dispose(),
      );
      if (typeof forgetProvider === 'function') forgetProvider(provider_id);
      send({ type: 'unregister_provider', provider_id });
    });
    Object.defineProperty(disposable, 'providerId', { value: provider_id, enumerable: false });
    return disposable;
  }

  function documentFor(uri) {
    const document = workspace.textDocuments.find(
      (d) => d.uri.toString() === Uri.parse(uri).toString(),
    );
    if (!document) {
      throw new Error(`document is not open in the editor: ${uri}`);
    }
    return document;
  }

  function providerFor(id, kind) {
    const entry = providers.get(id);
    if (!entry || entry.kind !== kind) {
      throw new Error(`unknown ${kind} provider: ${id}`);
    }
    return entry.provider;
  }

  const generated = {};
  require('./types.cjs').install(generated);
  const features = require('./features.cjs')({
    register,
    providerFor,
    documentFor,
    helpers: {
      rangeToWire,
      markupToWire,
      workspaceEditToWire,
      locationsToWire,
      NEVER_CANCELLED,
      classes: generated,
    },
  });

  forgetProvider = features.forget;

  const languages = {
    ...features.api,
    createDiagnosticCollection(name = `collection-${collections.size + 1}`) {
      const collection = new DiagnosticCollection(
        name,
        send,
        () => collections.delete(collection),
        (uris) => diagnosticsChanged.fire({ uris: uniqueUris(uris) }),
      );
      collections.add(collection);
      return collection;
    },
    getDiagnostics(uri) {
      if (uri) {
        for (const collection of collections) {
          const found = collection.get(uri);
          if (found) {
            return found;
          }
        }
        return [];
      }
      return [...collections].flatMap((collection) => {
        const entries = [];
        collection.forEach((u, d) => entries.push([u, d]));
        return entries;
      });
    },
    // The providers this extension registered for a document, by kind: what
    // `vscode.execute*Provider` commands run. Not part of the public API.
    registerCompletionItemProvider: (selector, provider, ...triggerCharacters) =>
      register('completion', selector, provider, triggerCharacters),
    registerHoverProvider: (selector, provider) => register('hover', selector, provider),
    registerDefinitionProvider: (selector, provider) => register('definition', selector, provider),
    registerDocumentFormattingEditProvider: (selector, provider) =>
      register('formatting', selector, provider),
    onDidChangeDiagnostics: diagnosticsChanged.event,
    match: matchSelector,
    registerDocumentRangeFormattingEditProvider: (selector, provider) =>
      register('range_formatting', selector, provider),
    registerCodeActionsProvider: (selector, provider) =>
      register('code_actions', selector, provider),
    createLanguageStatusItem(id, selector) {
      return {
        id,
        selector,
        name: undefined,
        text: '',
        detail: undefined,
        severity: LanguageStatusSeverity.Information,
        command: undefined,
        busy: false,
        dispose() {},
      };
    },
    // The languages the editor knows are its business; extensions get the
    // ids of the documents they were told about.
    getLanguages: () =>
      Promise.resolve([...new Set(workspace.textDocuments.map((d) => d.languageId))]),
  };

  const requestTypes = [
    ...features.requestTypes,
    'provide_completion',
    'resolve_completion',
    'provide_hover',
    'provide_definition',
    'provide_formatting',
    'provide_range_formatting',
    'provide_code_actions',
  ];

  // Answers a `provide_*` request with the response message (without its
  // id), or returns undefined for any other message.
  function handle(message) {
    switch (message.type) {
      case 'provide':
        return features.provide(message);
      case 'provide_completion':
        return (async () => {
          const provider = providerFor(message.provider_id, 'completion');
          const document = documentFor(message.uri);
          const position = new Position(message.position.line, message.position.character);
          const context =
            message.trigger_character === undefined
              ? { triggerKind: CompletionTriggerKind.Invoke, triggerCharacter: undefined }
              : {
                  triggerKind: CompletionTriggerKind.TriggerCharacter,
                  triggerCharacter: message.trigger_character,
                };
          const result = await provider.provideCompletionItems(
            document,
            position,
            NEVER_CANCELLED,
            context,
          );
          const list = Array.isArray(result)
            ? { items: result, isIncomplete: false }
            : result || { items: [], isIncomplete: false };
          const canResolve = typeof provider.resolveCompletionItem === 'function';
          const items = list.items.slice(0, MAX_COMPLETION_ITEMS).map((item) => {
            const wire = completionItemToWire(item);
            if (canResolve) wire.resolve_token = rememberCompletion(message.provider_id, item);
            return wire;
          });
          return { type: 'completions', items, is_incomplete: !!list.isIncomplete };
        })();
      case 'resolve_completion':
        return (async () => {
          const provider = providerFor(message.provider_id, 'completion');
          const remembered = completionsToResolve.get(message.token);
          if (
            !remembered ||
            remembered.providerId !== message.provider_id ||
            typeof provider.resolveCompletionItem !== 'function'
          ) {
            return { type: 'completion_resolved', item: null };
          }
          let item = remembered.item;
          try {
            item = (await provider.resolveCompletionItem(item, NEVER_CANCELLED)) || item;
          } catch {
            // A resolve that throws leaves the item as it was offered.
          }
          return { type: 'completion_resolved', item: completionItemToWire(item) };
        })();
      case 'provide_hover':
        return (async () => {
          const provider = providerFor(message.provider_id, 'hover');
          const document = documentFor(message.uri);
          const result = await provider.provideHover(
            document,
            new Position(message.position.line, message.position.character),
            NEVER_CANCELLED,
          );
          if (!result) {
            return { type: 'hover_result', hover: null };
          }
          const hover = { contents: result.contents.map(markupToWire) };
          if (result.range) {
            hover.range = rangeToWire(result.range);
          }
          return { type: 'hover_result', hover };
        })();
      case 'provide_definition':
        return (async () => {
          const provider = providerFor(message.provider_id, 'definition');
          const document = documentFor(message.uri);
          const result = await provider.provideDefinition(
            document,
            new Position(message.position.line, message.position.character),
            NEVER_CANCELLED,
          );
          return { type: 'definitions', locations: locationsToWire(result) };
        })();
      case 'provide_formatting':
        return (async () => {
          const provider = providerFor(message.provider_id, 'formatting');
          const document = documentFor(message.uri);
          const options = { tabSize: message.tab_size, insertSpaces: message.insert_spaces };
          const result = await provider.provideDocumentFormattingEdits(
            document,
            options,
            NEVER_CANCELLED,
          );
          const edits = (result || []).map((edit) => ({
            range: rangeToWire(edit.range),
            new_text: edit.newText,
          }));
          return { type: 'formatting_edits', edits };
        })();
      case 'provide_range_formatting':
        return (async () => {
          const provider = providerFor(message.provider_id, 'range_formatting');
          const document = documentFor(message.uri);
          const range = new Range(
            message.range.start.line,
            message.range.start.character,
            message.range.end.line,
            message.range.end.character,
          );
          const options = { tabSize: message.tab_size, insertSpaces: message.insert_spaces };
          const result = await provider.provideDocumentRangeFormattingEdits(
            document,
            range,
            options,
            NEVER_CANCELLED,
          );
          return {
            type: 'formatting_edits',
            edits: (result || []).map((edit) => ({
              range: rangeToWire(edit.range),
              new_text: edit.newText,
            })),
          };
        })();
      case 'provide_code_actions':
        return (async () => {
          const provider = providerFor(message.provider_id, 'code_actions');
          const document = documentFor(message.uri);
          const range = new Range(
            message.range.start.line,
            message.range.start.character,
            message.range.end.line,
            message.range.end.character,
          );
          const only = (message.only || []).map((kind) => new CodeActionKind(kind));
          // Language clients answer from the diagnostics of the range: the
          // ones the extension itself reported there.
          const diagnostics = languages
            .getDiagnostics(document.uri)
            .filter((d) => d.range.intersection(range));
          const context = { diagnostics, only: only[0], triggerKind: 1 };
          const result = await provider.provideCodeActions(
            document,
            range,
            context,
            NEVER_CANCELLED,
          );
          const actions = (result || [])
            // A bare `Command` is allowed too: it has no kind or edit.
            .map((action) =>
              typeof action.command === 'string'
                ? { title: action.title, command: action }
                : action,
            )
            .filter(
              (action) =>
                only.length === 0 ||
                (action.kind && only.some((wanted) => wanted.contains(action.kind))),
            );
          return {
            type: 'code_actions',
            actions: actions.map((action) => {
              const wire = { title: action.title, is_preferred: !!action.isPreferred };
              if (action.kind) wire.kind = action.kind.value;
              if (action.edit) wire.edit = workspaceEditToWire(action.edit);
              if (action.command) {
                // Arguments cross the wire as JSON, as the extension gave them.
                wire.command = {
                  command: action.command.command,
                  title: action.command.title || action.title,
                };
                if (action.command.arguments && action.command.arguments.length) {
                  wire.command.arguments = JSON.parse(JSON.stringify(action.command.arguments));
                }
              }
              return wire;
            }),
          };
        })();
      default:
        return undefined;
    }
  }

  // `workspace.registerTextDocumentContentProvider`: virtual documents of a
  // scheme. The editor reads them with `provide` (`text_content`); the
  // extension reads them with `openTextDocument`, which makes them part of
  // `workspace.textDocuments`, refreshed when the provider says they changed.
  const contentProviders = new Map(); // scheme -> registrations, each { provider }
  const contentOf = async (uri) => {
    for (const { provider } of contentProviders.get(uri.scheme) || []) {
      const text = await provider.provideTextDocumentContent(uri, NEVER_CANCELLED);
      if (typeof text === 'string') return text;
    }
    return undefined;
  };
  workspace.registerTextDocumentContentProvider = (scheme, provider) => {
    const registration = register('text_content', { scheme }, provider);
    // One entry per registration, even for the same provider object.
    const entry = { provider };
    const entries = contentProviders.get(scheme) || [];
    entries.push(entry);
    contentProviders.set(scheme, entries);
    // Changes of one document in one turn are one message.
    const pending = new Set();
    const changes =
      typeof provider.onDidChange === 'function'
        ? provider.onDidChange((uri) => {
            if (!uri || typeof uri.toString !== 'function') return;
            const key = uri.toString();
            if (pending.has(key)) return;
            pending.add(key);
            setTimeout(async () => {
              pending.delete(key);
              try {
                send({ type: 'provider_changed', provider_id: registration.providerId, uri: key });
                if (workspace._virtualDocuments.isVirtual(uri)) {
                  const text = await contentOf(uri);
                  if (text !== undefined) workspace._virtualDocuments.update(uri, text);
                }
              } catch (error) {
                // A provider that fails leaves the document as it was.
                process.stderr.write(
                  `content provider failed for ${key}: ${error && error.stack ? error.stack : error}\n`,
                );
              }
            }, 0);
          })
        : undefined;
    return new Disposable(() => {
      if (changes) changes.dispose();
      const left = (contentProviders.get(scheme) || []).filter((e) => e !== entry);
      if (left.length) contentProviders.set(scheme, left);
      else contentProviders.delete(scheme);
      registration.dispose();
    });
  };
  const openTextDocument = workspace.openTextDocument;
  workspace.openTextDocument = async (target) => {
    const uri = typeof target === 'string' ? undefined : target && (target.uri || target);
    if (uri && typeof uri.scheme === 'string' && contentProviders.get(uri.scheme)?.length) {
      const text = await contentOf(uri);
      if (text !== undefined) return workspace._virtualDocuments.open(uri, text);
    }
    return openTextDocument(target);
  };

  Object.defineProperty(languages, '_providersFor', {
    enumerable: false,
    value(kinds, document) {
      const found = [];
      for (const entry of providers.values()) {
        if (!kinds.includes(entry.kind)) continue;
        const selector = entry.selector;
        // A workspace symbol provider has no selector; for the others an empty one selects nothing.
        const wide = entry.kind === 'workspace_symbol';
        if (wide || !document || matchSelector(selector, document) > 0) found.push(entry.provider);
      }
      return found;
    },
  });

  return {
    handle,
    requestTypes,
    api: {
      ...require('./language-types.cjs'),
      languages,
      Diagnostic,
      DiagnosticSeverity,
      DiagnosticTag,
      CompletionItem,
      CompletionItemKind,
      CompletionList,
      CompletionTriggerKind,
      CodeAction,
      CodeActionKind,
      LanguageStatusSeverity,
      Hover,
      Location,
      MarkdownString,
      SnippetString,
    },
  };
};

// The items a provider offered, kept for `resolveCompletionItem`: the editor
// resolves the ones it shows, soon after, so a bounded window is enough.
const MAX_COMPLETION_ITEMS = 10000;
const MAX_REMEMBERED_COMPLETIONS = 2000;
const completionsToResolve = new Map();
let nextCompletionToken = 1;
function rememberCompletion(providerId, item) {
  const token = nextCompletionToken++;
  completionsToResolve.set(token, { providerId, item });
  // Maps iterate in insertion order: the oldest go first.
  while (completionsToResolve.size > MAX_REMEMBERED_COMPLETIONS) {
    completionsToResolve.delete(completionsToResolve.keys().next().value);
  }
  return token;
}

function completionItemToWire(item) {
  const label = typeof item.label === 'string' ? item.label : item.label.label;
  const wire = { label };
  if (item.kind !== undefined) wire.kind = item.kind;
  const detail =
    item.detail !== undefined
      ? item.detail
      : typeof item.label === 'object'
        ? item.label.detail
        : undefined;
  if (detail !== undefined) wire.detail = detail;
  if (item.documentation !== undefined) {
    wire.documentation =
      typeof item.documentation === 'string'
        ? { value: item.documentation, markdown: false }
        : markupToWire(item.documentation);
  }
  const insertText =
    item.insertText === undefined
      ? undefined
      : typeof item.insertText === 'string'
        ? item.insertText
        : item.insertText.value;
  if (insertText !== undefined) wire.insert_text = insertText;
  // A `SnippetString` is a snippet (tab stops, placeholders), not literal text.
  if (
    item.insertText &&
    typeof item.insertText === 'object' &&
    typeof item.insertText.value === 'string'
  )
    wire.insert_snippet = true;
  if (item.filterText !== undefined) wire.filter_text = item.filterText;
  if (item.sortText !== undefined) wire.sort_text = item.sortText;
  // `range` is where the item goes: a Range, or { inserting, replacing }.
  const range = item.range && (item.range.replacing || item.range);
  if (range) {
    wire.text_edit = {
      range: rangeToWire(range),
      new_text: insertText === undefined ? label : insertText,
    };
  }
  if (Array.isArray(item.additionalTextEdits) && item.additionalTextEdits.length) {
    wire.additional_edits = item.additionalTextEdits
      .slice(0, 100)
      .map((edit) => ({ range: rangeToWire(edit.range), new_text: String(edit.newText) }));
  }
  return wire;
}

module.exports.wire = { markupToWire, rangeToWire };
