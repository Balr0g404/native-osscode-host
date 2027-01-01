'use strict';

// Plain data classes and enums of the `vscode` API that the shim does not
// implement by hand (`CodeLens`, `SymbolKind`, `ProgressLocation`, ...),
// built from `vscode-types.json` — generated from `vscode.d.ts` by
// `gen-types.py`. Language clients extend and construct these while they
// start, so they must exist; they hold data and nothing more.
//
// A generated class assigns its constructor arguments to the parameters'
// names, in order (`new CodeLens(range, command)` has `.range` and
// `.command`). That is exactly VS Code's behavior for its data classes; one
// with logic of its own (`Range`, `Uri`, `WorkspaceEdit`, ...) is written by
// hand and never replaced.

const data = require('./vscode-types.json');

// Classes are made once: every `install` hands out the same ones, so that
// what the host builds is an `instanceof` what the extension sees.
const made = new Map();

function dataClass(name, params) {
  if (made.has(name)) {
    return made.get(name);
  }
  const cls = {
    [name]: class {
      constructor(...args) {
        params.forEach((param, index) => {
          if (param.startsWith('...')) {
            this[param.slice(3)] = args.slice(index);
          } else if (args[index] !== undefined) {
            this[param] = args[index];
          }
        });
      }
    },
  }[name];
  made.set(name, cls);
  return cls;
}

// Numeric enums map both ways (`SymbolKind[0] === 'File'`), as TypeScript's.
function enumObject(members) {
  const result = {};
  for (const [name, value] of Object.entries(members)) {
    result[name] = value;
    if (typeof value === 'number') {
      result[value] = name;
    }
  }
  return Object.freeze(result);
}

// The classes VS Code lets code compiled to ES5 extend and call without `new`
// (`@es5ClassCompat` in extHostTypes.ts): `_super.call(this, ...) || this`.
const ES5_CLASSES = [
  'Breakpoint',
  'CodeAction',
  'CodeActionKind',
  'CodeLens',
  'Color',
  'ColorInformation',
  'ColorPresentation',
  'ColorTheme',
  'CompletionItem',
  'CompletionList',
  'DataBreakpoint',
  'DataTransfer',
  'DataTransferItem',
  'DebugAdapterExecutable',
  'DebugAdapterInlineImplementation',
  'DebugAdapterNamedPipeServer',
  'DebugAdapterServer',
  'Diagnostic',
  'DiagnosticRelatedInformation',
  'Disposable',
  'DocumentDropEdit',
  'DocumentHighlight',
  'DocumentLink',
  'DocumentSymbol',
  'EvaluatableExpression',
  'FileSystemError',
  'FoldingRange',
  'FunctionBreakpoint',
  'Hover',
  'InlayHint',
  'InlayHintLabelPart',
  'InlineValueContext',
  'InlineValueEvaluatableExpression',
  'InlineValueText',
  'InlineValueVariableLookup',
  'Location',
  'MarkdownString',
  'NotebookEdit',
  'ParameterInformation',
  'Position',
  'ProcessExecution',
  'Range',
  'RelativePattern',
  'Selection',
  'SelectionRange',
  'ShellExecution',
  'SignatureHelp',
  'SignatureInformation',
  'SnippetString',
  'SourceBreakpoint',
  'SymbolInformation',
  'Task',
  'TaskGroup',
  'TestMessage',
  'TestRunRequest',
  'TestTag',
  'TextEdit',
  'ThemeColor',
  'ThemeIcon',
  'TreeItem',
  'WorkspaceEdit',
];

// `es5ClassCompat` (src/vs/workbench/api/common/extHostTypes). The classes
// taken from VS Code have it already.
function es5Compatible(cls) {
  if (typeof cls !== 'function' || Object.hasOwn(cls, 'call')) {
    return;
  }
  const construct = (self, args) =>
    self === undefined || self === null
      ? Reflect.construct(cls, args)
      : Reflect.construct(cls, args, self.constructor);
  Object.assign(cls, {
    call: (self, ...args) => construct(self, args),
    apply: (self, args) => construct(self, args || []),
  });
}

// Adds to `api` every class and enum it does not have yet. Returns the
// names it added.
function install(api) {
  const added = [];
  for (const [name, params] of Object.entries(data.classes)) {
    if (!(name in api)) {
      api[name] = dataClass(name, params);
      added.push(name);
    }
  }
  for (const [name, members] of Object.entries(data.enums)) {
    if (!(name in api)) {
      api[name] = enumObject(members);
      added.push(name);
    }
  }
  ES5_CLASSES.forEach((name) => es5Compatible(api[name]));
  return added;
}

module.exports = { install };
