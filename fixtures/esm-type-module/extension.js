// An ES module only because package.json says "type": "module"; top-level
// await makes it one that require() cannot load either.
import { createRequire } from 'node:module';

const vscode = createRequire(import.meta.url)('vscode');
const greeting = await Promise.resolve('Hello type:module World!');

export function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand('esmTypeModule.sayHello', () => {
      vscode.window.showInformationMessage(greeting);
    }),
  );
}
