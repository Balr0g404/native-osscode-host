// Real ESM entry point (`export`/`import`, no `require` in module scope).
// Reaches the `vscode` shim through `createRequire`, the same interop any
// CommonJS-only module uses from ESM — see runtimes/*/host.js for why a
// bare `import 'vscode'` is not (yet) transparently shimmed.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const vscode = require('vscode');

export function activate(context) {
  const disposable = vscode.commands.registerCommand('esmHelloWorld.sayHello', () => {
    vscode.window.showInformationMessage('Hello ESM World!');
  });
  context.subscriptions.push(disposable);
}

export function deactivate() {}
