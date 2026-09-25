#!/usr/bin/env node
'use strict';

// Node mini-host for the Node reference runtime (PLAN.md §29 / §35 reference:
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
const path = require('path');
const readline = require('readline');
const { pathToFileURL } = require('url');

const extensionDir = process.argv[2];
if (!extensionDir) {
  process.stderr.write('usage: host.js <extension-dir>\n');
  process.exit(1);
}

const commands = new Map();

function send(message) {
  process.stdout.write(JSON.stringify(message) + '\n');
}

const vscodeShim = {
  commands: {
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
  window: {
    showInformationMessage(message) {
      send({ type: 'show_information_message', message });
      return Promise.resolve(undefined);
    },
  },
};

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
const extensionContext = { subscriptions: [] };

async function loadExtension() {
  const manifest = require(path.join(extensionDir, 'package.json'));
  const entry = path.join(extensionDir, manifest.main || './extension.js');
  extensionModule = entry.endsWith('.mjs')
    ? await import(pathToFileURL(entry).href)
    : require(entry);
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

async function handleMessage(message) {
  switch (message.type) {
    case 'activate': {
      await loadExtension();
      if (extensionModule && typeof extensionModule.activate === 'function') {
        await extensionModule.activate(extensionContext);
      }
      send({ type: 'activated', id: message.id });
      break;
    }
    case 'execute_command': {
      const callback = commands.get(message.command);
      if (!callback) {
        send({ type: 'error', id: message.id, message: `unknown command: ${message.command}` });
        break;
      }
      await callback();
      send({ type: 'command_executed', id: message.id });
      break;
    }
    case 'shutdown': {
      // Exits through the 'close' handler below.
      rl.close();
      break;
    }
    default:
      send({ type: 'error', message: `unknown message type: ${message.type}` });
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
    send({
      type: 'error',
      id: message.id,
      message: error && error.message ? error.message : String(error),
    });
  });
});
