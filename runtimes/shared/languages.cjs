'use strict';

// The `vscode.languages` part of the `vscode` shim (PLAN.md §29 M11), shared
// by the Node and Deno mini-hosts: diagnostics an extension reports, and the
// completion, hover, definition and document formatting providers it
// registers. The host calls providers with `provide_*` requests; each is
// answered with the matching response message.
//
// Providers see the documents `workspace.js` mirrors from the editor, so a
// request for a document the editor has not opened fails with an error.

const { Disposable, Position, Range, Uri } = require('./workspace.cjs').classes;

const DiagnosticSeverity = Object.freeze({ Error: 0, Warning: 1, Information: 2, Hint: 3, 0: 'Error', 1: 'Warning', 2: 'Information', 3: 'Hint' });
const DiagnosticTag = Object.freeze({ Unnecessary: 1, Deprecated: 2, 1: 'Unnecessary', 2: 'Deprecated' });
const CompletionItemKind = Object.freeze(
  Object.fromEntries(
    ['Text', 'Method', 'Function', 'Constructor', 'Field', 'Variable', 'Class', 'Interface', 'Module', 'Property', 'Unit', 'Value', 'Enum', 'Keyword', 'Snippet', 'Color', 'File', 'Reference', 'Folder', 'EnumMember', 'Constant', 'Struct', 'Event', 'Operator', 'TypeParameter']
      .flatMap((name, index) => [[name, index], [index, name]]),
  ),
);
const CompletionTriggerKind = Object.freeze({ Invoke: 0, TriggerCharacter: 1, TriggerForIncompleteCompletions: 2 });

class Diagnostic {
  constructor(range, message, severity = DiagnosticSeverity.Error) {
    this.range = range;
    this.message = message;
    this.severity = severity;
  }
}

class Location {
  constructor(uri, rangeOrPosition) {
    this.uri = uri;
    this.range = rangeOrPosition instanceof Position ? new Range(rangeOrPosition, rangeOrPosition) : rangeOrPosition;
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

class SnippetString {
  constructor(value = '') {
    this.value = value;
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
  constructor(name, send, onDispose) {
    this.name = name;
    this._send = send;
    this._onDispose = onDispose;
    this._entries = new Map(); // uri string -> [uri, diagnostics]
    this._disposed = false;
  }

  set(uriOrEntries, diagnostics) {
    if (Array.isArray(uriOrEntries)) {
      for (const [uri, list] of uriOrEntries) {
        this.set(uri, list);
      }
      return;
    }
    if (!diagnostics) {
      this.delete(uriOrEntries);
      return;
    }
    this._entries.set(uriOrEntries.toString(), [uriOrEntries, [...diagnostics]]);
    this._send({ type: 'set_diagnostics', collection: this.name, uri: uriOrEntries.toString(), diagnostics: diagnostics.map(diagnosticToWire) });
  }

  delete(uri) {
    if (this._entries.delete(uri.toString())) {
      this._send({ type: 'clear_diagnostics', collection: this.name, uri: uri.toString() });
    }
  }

  clear() {
    this._entries.clear();
    this._send({ type: 'clear_diagnostics', collection: this.name });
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

function rangeToWire(range) {
  return { start: { line: range.start.line, character: range.start.character }, end: { line: range.end.line, character: range.end.character } };
}

function diagnosticToWire(diagnostic) {
  const wire = { range: rangeToWire(diagnostic.range), message: diagnostic.message, severity: diagnostic.severity === undefined ? 0 : diagnostic.severity };
  if (diagnostic.source !== undefined) {
    wire.source = String(diagnostic.source);
  }
  if (diagnostic.code !== undefined && diagnostic.code !== null) {
    wire.code = String(typeof diagnostic.code === 'object' ? diagnostic.code.value : diagnostic.code);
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
    if (filter.pattern !== undefined) wire.pattern = typeof filter.pattern === 'string' ? filter.pattern : filter.pattern.pattern;
    return wire;
  });
}

const NEVER_CANCELLED = Object.freeze({ isCancellationRequested: false, onCancellationRequested: () => new Disposable(() => {}) });

module.exports = function createLanguagesApi(send, workspace) {
  const collections = new Set();
  const providers = new Map(); // id -> { kind, provider }
  let nextProviderId = 1;

  function register(kind, selector, provider, triggerCharacters = []) {
    const provider_id = nextProviderId++;
    providers.set(provider_id, { kind, provider });
    const message = { type: 'register_provider', provider_id, kind, selector: selectorToWire(selector) };
    if (triggerCharacters.length) {
      message.trigger_characters = triggerCharacters;
    }
    send(message);
    return new Disposable(() => {
      providers.delete(provider_id);
      send({ type: 'unregister_provider', provider_id });
    });
  }

  function documentFor(uri) {
    const document = workspace.textDocuments.find((d) => d.uri.toString() === Uri.parse(uri).toString());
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

  const languages = {
    createDiagnosticCollection(name = `collection-${collections.size + 1}`) {
      const collection = new DiagnosticCollection(name, send, () => collections.delete(collection));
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
    registerCompletionItemProvider: (selector, provider, ...triggerCharacters) => register('completion', selector, provider, triggerCharacters),
    registerHoverProvider: (selector, provider) => register('hover', selector, provider),
    registerDefinitionProvider: (selector, provider) => register('definition', selector, provider),
    registerDocumentFormattingEditProvider: (selector, provider) => register('formatting', selector, provider),
    // The languages the editor knows are its business; extensions get the
    // ids of the documents they were told about.
    getLanguages: () => Promise.resolve([...new Set(workspace.textDocuments.map((d) => d.languageId))]),
  };

  const requestTypes = ['provide_completion', 'provide_hover', 'provide_definition', 'provide_formatting'];

  // Answers a `provide_*` request with the response message (without its
  // id), or returns undefined for any other message.
  function handle(message) {
    switch (message.type) {
      case 'provide_completion':
        return (async () => {
          const provider = providerFor(message.provider_id, 'completion');
          const document = documentFor(message.uri);
          const position = new Position(message.position.line, message.position.character);
          const context = message.trigger_character === undefined
            ? { triggerKind: CompletionTriggerKind.Invoke, triggerCharacter: undefined }
            : { triggerKind: CompletionTriggerKind.TriggerCharacter, triggerCharacter: message.trigger_character };
          const result = await provider.provideCompletionItems(document, position, NEVER_CANCELLED, context);
          const list = Array.isArray(result) ? { items: result, isIncomplete: false } : result || { items: [], isIncomplete: false };
          return { type: 'completions', items: list.items.map(completionItemToWire), is_incomplete: !!list.isIncomplete };
        })();
      case 'provide_hover':
        return (async () => {
          const provider = providerFor(message.provider_id, 'hover');
          const document = documentFor(message.uri);
          const result = await provider.provideHover(document, new Position(message.position.line, message.position.character), NEVER_CANCELLED);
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
          const result = await provider.provideDefinition(document, new Position(message.position.line, message.position.character), NEVER_CANCELLED);
          const found = result ? (Array.isArray(result) ? result : [result]) : [];
          // A LocationLink names its target by `targetUri` / `targetRange`.
          const locations = found.map((entry) => ({
            uri: (entry.targetUri || entry.uri).toString(),
            range: rangeToWire(entry.targetSelectionRange || entry.targetRange || entry.range),
          }));
          return { type: 'definitions', locations };
        })();
      case 'provide_formatting':
        return (async () => {
          const provider = providerFor(message.provider_id, 'formatting');
          const document = documentFor(message.uri);
          const options = { tabSize: message.tab_size, insertSpaces: message.insert_spaces };
          const result = await provider.provideDocumentFormattingEdits(document, options, NEVER_CANCELLED);
          const edits = (result || []).map((edit) => ({ range: rangeToWire(edit.range), new_text: edit.newText }));
          return { type: 'formatting_edits', edits };
        })();
      default:
        return undefined;
    }
  }

  return {
    handle,
    requestTypes,
    api: {
      languages,
      Diagnostic,
      DiagnosticSeverity,
      DiagnosticTag,
      CompletionItem,
      CompletionItemKind,
      CompletionList,
      CompletionTriggerKind,
      Hover,
      Location,
      MarkdownString,
      SnippetString,
    },
  };
};

function completionItemToWire(item) {
  const label = typeof item.label === 'string' ? item.label : item.label.label;
  const wire = { label };
  if (item.kind !== undefined) wire.kind = item.kind;
  const detail = item.detail !== undefined ? item.detail : typeof item.label === 'object' ? item.label.detail : undefined;
  if (detail !== undefined) wire.detail = detail;
  if (item.documentation !== undefined) {
    wire.documentation = typeof item.documentation === 'string' ? { value: item.documentation, markdown: false } : markupToWire(item.documentation);
  }
  const insertText = item.insertText === undefined ? undefined : typeof item.insertText === 'string' ? item.insertText : item.insertText.value;
  if (insertText !== undefined) wire.insert_text = insertText;
  if (item.filterText !== undefined) wire.filter_text = item.filterText;
  if (item.sortText !== undefined) wire.sort_text = item.sortText;
  // `range` is where the item goes: a Range, or { inserting, replacing }.
  const range = item.range && (item.range.replacing || item.range);
  if (range) {
    wire.text_edit = { range: rangeToWire(range), new_text: insertText === undefined ? label : insertText };
  }
  return wire;
}
