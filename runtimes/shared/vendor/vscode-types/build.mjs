#!/usr/bin/env node
// Regenerates `exthost-types.cjs`: VS Code's own `extHostTypes.ts` (Position,
// Range, Selection, TextEdit, WorkspaceEdit, Diagnostic, Location, ...)
// bundled with esbuild from the pinned VS Code source, unmodified apart from
// the module substitutions below.
//
//   node build.mjs <path to a VS Code checkout at TAG> [--entry=<entry.ts>]
//
// A sparse checkout is enough:
//   git clone --depth 1 --branch 1.140.0 --filter=blob:none --sparse \
//     https://github.com/microsoft/vscode.git
//   git sparse-checkout set src/vs/base src/vs/workbench/api/common \
//     src/vs/platform src/vs/workbench/contrib/notebook/common
// (and `git sparse-checkout add --skip-checks src/vs/nls.ts`).
//
// Substitutions, each to keep the bundle small and free of the editor:
//  - `base/common/uri`: the vendored vscode-uri, so there is one `Uri` class.
//  - `extHostTypes/notebooks`: notebooks are out of scope, and the real module
//    pulls in mime tables and `path`. `WorkspaceEdit` only asks
//    `NotebookEdit.isNotebookCellEdit`, which here is always false.
//  - `notebookCommon`: only its `CellEditType` enum is read from the real
//    file; the rest of that module drags in the whole notebook stack.
import { build } from 'esbuild';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(process.argv[2] ?? '');
const entry = process.argv.find((a) => a.startsWith('--entry='))?.slice(8) ?? join(here, 'entry.ts');

const plugin = {
  name: 'exthost-substitutions',
  setup(b) {
    // Both files are loaded from a virtual namespace so that no machine path
    // ends up in the bundle's module names.
    const vendored = (path, file) => ({ path, namespace: 'vendored', pluginData: file });
    b.onResolve({ filter: /(^|\/)uri\.js$/ }, (args) =>
      !/base[\\/]common/.test(args.resolveDir) && !/base\/common\/uri/.test(args.path)
        ? undefined
        : vendored('uri-shim.cjs', join(here, 'uri-shim.cjs')));
    b.onResolve({ filter: /^vscode-uri$/ }, () => vendored('vscode-uri.js', join(here, '../vscode-uri/index.js')));
    b.onLoad({ filter: /.*/, namespace: 'vendored' }, (args) => ({
      contents: readFileSync(args.pluginData),
      loader: 'js',
    }));
    b.onResolve({ filter: /notebook\/common\/notebookCommon\.js$/ }, () => ({
      path: 'notebookCommon',
      namespace: 'virtual',
    }));
    b.onResolve({ filter: /(^|\/)notebooks\.js$/ }, () => ({ path: 'notebooks', namespace: 'virtual' }));
    b.onLoad({ filter: /^notebooks$/, namespace: 'virtual' }, () => ({
      contents: 'export class NotebookEdit { static isNotebookCellEdit(_thing: unknown): boolean { return false; } }',
      loader: 'ts',
    }));
    b.onLoad({ filter: /^notebookCommon$/, namespace: 'virtual' }, () => {
      const source = readFileSync(join(root, 'src/vs/workbench/contrib/notebook/common/notebookCommon.ts'), 'utf8');
      const match = source.match(/export (?:const )?enum CellEditType \{[\s\S]*?\n\}/);
      if (!match) throw new Error('CellEditType not found in notebookCommon.ts');
      return { contents: match[0].replace("const enum", "enum"), loader: 'ts' };
    });
  },
};

const result = await build({
  entryPoints: [entry],
  bundle: true,
  platform: 'node',
  format: 'cjs',
  target: 'node20',
  minifySyntax: true,
  minifyWhitespace: true,
  treeShaking: true,
  legalComments: 'none',
  nodePaths: [root],
  plugins: [plugin],
  outfile: join(here, 'exthost-types.cjs'),
  absWorkingDir: root,
  logLevel: 'warning',
  metafile: true,
});
if (process.env.META) { const { writeFileSync } = await import('node:fs'); writeFileSync(process.env.META, JSON.stringify(result.metafile)); }
