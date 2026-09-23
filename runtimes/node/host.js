#!/usr/bin/env node
'use strict';

// Node mini-host for the M0 proof of concept (PLAN.md §29 / §35 reference:
// "VS Code Hello World -> Node -> fake vscode API -> JSON Lines -> Rust
// TestEditor"). It loads a real VS Code extension, shims just enough of the
// `vscode` module for `commands.registerCommand` /
// `window.showInformationMessage`, and speaks the native-osscode-protocol
// JSON Lines wire format on stdin/stdout.

const Module = require('module');
const path = require('path');
const readline = require('readline');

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

function loadExtension() {
  const manifest = require(path.join(extensionDir, 'package.json'));
  const entry = path.join(extensionDir, manifest.main || './extension.js');
  extensionModule = require(entry);
}

async function handleMessage(message) {
  switch (message.type) {
    case 'activate': {
      loadExtension();
      if (extensionModule && typeof extensionModule.activate === 'function') {
        await extensionModule.activate({ subscriptions: [] });
      }
      send({ type: 'activated' });
      break;
    }
    case 'execute_command': {
      const callback = commands.get(message.command);
      if (!callback) {
        send({ type: 'error', message: `unknown command: ${message.command}` });
        break;
      }
      await callback();
      break;
    }
    case 'shutdown': {
      rl.close();
      process.exit(0);
      break;
    }
    default:
      send({ type: 'error', message: `unknown message type: ${message.type}` });
  }
}

const rl = readline.createInterface({ input: process.stdin, terminal: false });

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
    send({ type: 'error', message: error && error.message ? error.message : String(error) });
  });
});
