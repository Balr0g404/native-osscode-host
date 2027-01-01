#!/usr/bin/env -S deno run --allow-read
'use strict';

// Deno mini-host for the Deno alternative runtime (docs/PLAN.md §29 M3: the same
// "VS Code Hello World -> fake vscode API -> JSON Lines -> Rust TestEditor"
// scenario as the Node runtime, run under Deno instead). It shims just
// enough of the `vscode` module for `commands.registerCommand` /
// `window.showInformationMessage`, and speaks the native-osscode-protocol
// JSON Lines wire format on stdin/stdout — mirroring `runtimes/node/host.js`
// line for line where the two runtimes agree.
//
// Two differences from the Node host, both forced by Deno's module system:
// a plain `.js` file with no `package.json` next to it is ESM by default in
// Deno (Node defaults it to CommonJS), so this file uses `import` at the
// top level; and the extension itself is still loaded as CommonJS (it does
// `require('vscode')`), via `node:module`'s `createRequire` with
// `Module._load` patched the same way Node's host does it.
//
// An entry point ending in `.mjs` is loaded as ESM via dynamic `import()`
// instead of `require()` (M4). Deno's `node:module` `register()` loader
// hooks do not synthesize a virtual ES module the way Node's do (verified
// empirically), so unlike CommonJS extensions, an ESM extension cannot get
// the `vscode` shim through a patched resolver here — it reaches it the
// same way `runtimes/node/host.js` documents:
// `createRequire(import.meta.url)('vscode')` from inside the extension.

import Module, { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { pathToFileURL } from 'node:url';

const extensionDir = process.argv[2];
if (!extensionDir) {
  process.stderr.write('usage: host.js <extension-dir> [<storage-dir>]\n');
  process.exit(1);
}

// What extension code throws without catching, or rejects without handling,
// is logged and the host goes on, as VS Code's extension host does.
process.on('unhandledRejection', (reason) => {
  process.stderr.write(`unhandled rejection: ${reason && reason.stack ? reason.stack : reason}\n`);
});
process.on('uncaughtException', (error) => {
  process.stderr.write(`uncaught exception: ${error && error.stack ? error.stack : error}\n`);
});

const commands = new Map();

const writeProtocol = createRequire(import.meta.url)('../shared/stdio.cjs')();

function send(message) {
  writeProtocol(JSON.stringify(message) + '\n');
}

const { commandResult, reviveArguments } = createRequire(import.meta.url)(
  '../shared/command-result.cjs',
);
const workspaceApi = createRequire(import.meta.url)('../shared/workspace.cjs')(send, {
  extensionDir,
});

const languagesApi = createRequire(import.meta.url)('../shared/languages.cjs')(
  send,
  workspaceApi.api.workspace,
);
const windowApi = createRequire(import.meta.url)('../shared/window.cjs')(
  send,
  workspaceApi.api.workspace,
);
const environmentApi = createRequire(import.meta.url)('../shared/environment.cjs')(
  extensionDir,
  windowApi.asker,
  { storageRoot: process.argv[3], workspace: workspaceApi.api.workspace },
);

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
createRequire(import.meta.url)('../shared/accepted.cjs')(vscodeShim);

// Data classes and enums the shim has no hand-written version of.
const { trees, status, testing, debug, webviews } = createRequire(import.meta.url)(
  '../shared/complete.cjs',
).install(vscodeShim, {
  send,
  commands,
  asker: windowApi.asker,
  extensionDir,
});
createRequire(import.meta.url)('../shared/types.cjs').install(vscodeShim);

// Extensions do `require('vscode')`; there is no real `vscode` package
// outside a real VS Code process, so intercept module resolution the same
// way Node's own extension host test harness (and `runtimes/node/host.js`)
// does.
const originalLoad = Module._load;
Module._load = function patchedLoad(request, parent, isMain) {
  if (request === 'vscode') {
    return vscodeShim;
  }
  return originalLoad.call(this, request, parent, isMain);
};

const require = createRequire(import.meta.url);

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
    process.stderr.write(`deactivate() failed: ${error && error.stack ? error.stack : error}\n`);
  }
  for (const subscription of extensionContext.subscriptions.splice(0)) {
    try {
      subscription.dispose();
    } catch (error) {
      process.stderr.write(`dispose() failed: ${error && error.stack ? error.stack : error}\n`);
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
    process.stderr.write(`${message.type} failed: ${error && error.stack ? error.stack : error}\n`);
    respond(message.id, {
      type: 'error',
      message: error && error.message ? error.message : String(error),
    });
  });
});
