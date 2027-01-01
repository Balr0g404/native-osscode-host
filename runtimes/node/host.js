#!/usr/bin/env node
'use strict';

// Node mini-host for the Node reference runtime (docs/PLAN.md §29 / §35 reference:
// "VS Code Hello World -> Node -> fake vscode API -> JSON Lines -> Rust
// TestEditor"). It loads a real VS Code extension, shims just enough of the
// `vscode` module for `commands.registerCommand` /
// `window.showInformationMessage`, and speaks the native-osscode-protocol
// JSON Lines wire format on stdin/stdout.
//
// An entry point ending in `.mjs` is loaded as ESM via dynamic `import()`
// instead of `require()` (M4: exercising the same ESM/npm/child_process/
// worker_threads/module-hooks fixtures under both Node and Deno). An ESM
// extension reaches the `vscode` shim the same way any other CommonJS
// consumer does: `createRequire(import.meta.url)('vscode')` — see
// `fixtures/esm-hello-world/extension.mjs`.

const Module = require('module');
const fs = require('fs');
const path = require('path');
const readline = require('readline');
const { pathToFileURL } = require('url');

const extensionDir = process.argv[2];
if (!extensionDir) {
  process.stderr.write('usage: host.js <extension-dir> [<storage-dir>]\n');
  process.exit(1);
}

// An error for the log. Node does not say in the message what it refused to an
// extension with limited permissions.
function describe(error) {
  const text = error && error.stack ? error.stack : String(error);
  const refused = error && error.code === 'ERR_ACCESS_DENIED' && error.resource;
  return refused ? `${text}\n    refused: ${refused}` : text;
}

// What extension code throws without catching, or rejects without handling,
// is logged and the host goes on, as VS Code's extension host does.
process.on('unhandledRejection', (reason) => {
  process.stderr.write(`unhandled rejection: ${describe(reason)}\n`);
});
process.on('uncaughtException', (error) => {
  process.stderr.write(`uncaught exception: ${describe(error)}\n`);
});

const commands = new Map();

const writeProtocol = require('../shared/stdio.cjs')();

function send(message) {
  writeProtocol(JSON.stringify(message) + '\n');
}

const { commandResult, reviveArguments } = require('../shared/command-result.cjs');
const workspaceApi = require('../shared/workspace.cjs')(send, { extensionDir });

const languagesApi = require('../shared/languages.cjs')(send, workspaceApi.api.workspace);
const windowApi = require('../shared/window.cjs')(send, workspaceApi.api.workspace);
const environmentApi = require('../shared/environment.cjs')(extensionDir, windowApi.asker, {
  storageRoot: process.argv[3],
  workspace: workspaceApi.api.workspace,
});

const vscodeShim = {
  ...workspaceApi.api,
  ...languagesApi.api,
  ...windowApi.api,
  ...environmentApi.api,
  commands: {
    // Commands this extension registered; the editor's own are not
    // reachable from here yet.
    executeCommand(command, ...args) {
      const callback = commands.get(command);
      if (!callback) {
        return Promise.reject(new Error(`command '${command}' not found`));
      }
      try {
        return Promise.resolve(callback(...args));
      } catch (error) {
        return Promise.reject(error);
      }
    },
    registerCommand(command, callback) {
      commands.set(command, callback);
      send({ type: 'register_command', command });
      return {
        dispose() {
          commands.delete(command);
        },
      };
    },
  },
};

// Calls that start an extension but are not routed to the editor yet.
require('../shared/accepted.cjs')(vscodeShim);

// Files, tasks, terminals, l10n, authentication and the accepted subsystems.
const { trees, status, testing, debug, webviews } = require('../shared/complete.cjs').install(
  vscodeShim,
  {
    send,
    commands,
    asker: windowApi.asker,
    extensionDir,
  },
);

// Data classes and enums the shim has no hand-written version of.
require('../shared/types.cjs').install(vscodeShim);

// An ES module extension can `import { commands } from 'vscode'` too (a
// bundler's output, e.g. Prettier's): Node's synchronous module hooks serve
// `vscode` as a virtual module re-exporting the shim, named exports included.
// Needs Node 22.15+; older versions still reach the shim through
// `createRequire(import.meta.url)('vscode')`.
const VSCODE_URL = 'native-osscode:vscode';
if (typeof Module.registerHooks === 'function') {
  globalThis.__nativeOsscodeVscode = vscodeShim;
  const names = Object.keys(vscodeShim).filter(
    (name) => /^[A-Za-z_$][\w$]*$/.test(name) && name !== 'default',
  );
  const source = [
    'const shim = globalThis.__nativeOsscodeVscode;',
    'export default shim;',
    ...names.map((name) => `export const ${name} = shim.${name};`),
  ].join('\n');
  Module.registerHooks({
    resolve(specifier, context, nextResolve) {
      if (specifier === 'vscode') {
        return { url: VSCODE_URL, format: 'module', shortCircuit: true };
      }
      return nextResolve(specifier, context);
    },
    load(url, context, nextLoad) {
      if (url === VSCODE_URL) {
        return { format: 'module', source, shortCircuit: true };
      }
      return nextLoad(url, context);
    },
  });
}

// Extensions do `require('vscode')`; there is no real `vscode` package
// outside a real VS Code process, so intercept module resolution the same
// way VS Code's own extension host test harness does.
const originalLoad = Module._load;
Module._load = function patchedLoad(request, parent, isMain) {
  if (request === 'vscode') {
    return vscodeShim;
  }
  return originalLoad.call(this, request, parent, isMain);
};

let extensionModule = null;
const extensionContext = environmentApi.createContext();

// An extension without a (truthy) `main` has no code for a desktop runtime;
// activating it does nothing, as in VS Code. One with a `browser` entry
// instead is a web extension: VS Code's desktop host also turns it into a
// silent no-op, but this project refuses it, so that an extension that
// cannot work here says so.
async function loadExtension() {
  const manifest = require(path.join(extensionDir, 'package.json'));
  if (!manifest.main) {
    if (manifest.browser) {
      throw new Error(
        'web-only extension: it has a `browser` entry point but no `main`, which desktop runtimes need',
      );
    }
    return;
  }
  const entry = require.resolve(path.join(extensionDir, manifest.main));
  extensionModule = isEsm(entry) ? await import(pathToFileURL(entry).href) : require(entry);
}

// Node's rule: `.mjs` is ESM, `.cjs` CommonJS, and a `.js` file follows the
// `type` of the nearest package.json (a "type": "module" package may use
// top-level await, which require() cannot load).
function isEsm(entry) {
  if (entry.endsWith('.mjs')) {
    return true;
  }
  if (entry.endsWith('.cjs')) {
    return false;
  }
  const root = path.resolve(extensionDir);
  let dir = path.dirname(entry);
  for (;;) {
    const manifestPath = path.join(dir, 'package.json');
    if (fs.existsSync(manifestPath)) {
      try {
        return JSON.parse(fs.readFileSync(manifestPath, 'utf8')).type === 'module';
      } catch {
        return false;
      }
    }
    const parent = path.dirname(dir);
    if (path.resolve(dir) === root || parent === dir) {
      return false;
    }
    dir = parent;
  }
}

// Mirrors VS Code's shutdown order: `deactivate()` first, then dispose the
// context subscriptions. Failures are logged, never block the exit.
async function deactivate() {
  try {
    if (extensionModule && typeof extensionModule.deactivate === 'function') {
      await extensionModule.deactivate();
    }
  } catch (error) {
    process.stderr.write(`deactivate() failed: ${describe(error)}\n`);
  }
  for (const subscription of extensionContext.subscriptions.splice(0)) {
    try {
      subscription.dispose();
    } catch (error) {
      process.stderr.write(`dispose() failed: ${describe(error)}\n`);
    }
  }
}

// Requests still being handled, and those among them the host has given up
// on (`cancel`): a cancelled request's response is dropped. Running JS
// cannot be interrupted, so the work itself still finishes.
const inFlight = new Set();
const cancelled = new Set();

function respond(id, message) {
  inFlight.delete(id);
  if (cancelled.delete(id)) {
    return;
  }
  send({ ...message, id });
}

const REQUEST_TYPES = new Set([
  'activate',
  'execute_command',
  ...workspaceApi.requestTypes,
  ...languagesApi.requestTypes,
  ...trees.requestTypes,
  ...status.requestTypes,
  ...webviews.requestTypes,
  ...debug.requestTypes,
]);

async function handleMessage(message) {
  if (REQUEST_TYPES.has(message.type)) {
    inFlight.add(message.id);
  }
  // Notifications are handled (`true`); requests of the workspace, of
  // the tree views, of the status bar and of webviews answer with a promise of their response.
  const handled =
    workspaceApi.handle(message) ||
    windowApi.handle(message) ||
    trees.handle(message) ||
    status.handle(message) ||
    testing.handle(message) ||
    debug.handle(message) ||
    webviews.handle(message);
  if (handled) {
    if (typeof handled.then === 'function') {
      respond(message.id, await handled);
    }
    return;
  }
  // Language feature requests: the shim answers with the response message.
  const pending = languagesApi.handle(message);
  if (pending) {
    respond(message.id, await pending);
    return;
  }
  switch (message.type) {
    case 'activate': {
      await loadExtension();
      if (extensionModule && typeof extensionModule.activate === 'function') {
        await extensionModule.activate(extensionContext);
      }
      respond(message.id, { type: 'activated' });
      break;
    }
    case 'execute_command': {
      const callback = commands.get(message.command);
      if (!callback) {
        respond(message.id, { type: 'error', message: `unknown command: ${message.command}` });
        break;
      }
      const returned = await callback(...reviveArguments(message.arguments || [], vscodeShim.Uri));
      const result = commandResult(returned);
      respond(
        message.id,
        result === undefined ? { type: 'command_executed' } : { type: 'command_executed', result },
      );
      break;
    }
    case 'cancel': {
      // `id` names the request to drop. One already answered is ignored.
      if (inFlight.has(message.id)) {
        cancelled.add(message.id);
      }
      break;
    }
    case 'shutdown': {
      // Exits through the 'close' handler below.
      rl.close();
      break;
    }
    default:
      respond(message.id, { type: 'error', message: `unknown message type: ${message.type}` });
  }
}

const rl = readline.createInterface({ input: process.stdin, terminal: false });

// Single exit path: an explicit `shutdown` and the host closing our stdin
// (e.g. it crashed) both end here.
rl.on('close', () => {
  deactivate().finally(() => process.exit(0));
});

rl.on('line', (line) => {
  const trimmed = line.trim();
  if (!trimmed) {
    return;
  }
  let message;
  try {
    message = JSON.parse(trimmed);
  } catch (error) {
    send({ type: 'error', message: `invalid json: ${error.message}` });
    return;
  }
  handleMessage(message).catch((error) => {
    // The wire carries the message; the stack goes to stderr, for whoever
    // runs the extension to read.
    process.stderr.write(`${message.type} failed: ${describe(error)}\n`);
    respond(message.id, {
      type: 'error',
      message: error && error.message ? error.message : String(error),
    });
  });
});
