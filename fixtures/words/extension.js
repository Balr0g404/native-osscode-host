'use strict';

// Words of a document, and language configurations.

const vscode = require('vscode');

exports.activate = (context) => {
  let registered;
  context.subscriptions.push(
    vscode.commands.registerCommand(
      'words.at',
      async (language, content, line, character, pattern, flags) => {
        const document = await vscode.workspace.openTextDocument({ language, content });
        const at = new vscode.Position(line, character);
        try {
          const range = document.getWordRangeAtPosition(at, pattern && new RegExp(pattern, flags));
          return range ? [range.start.character, document.getText(range)] : 'none';
        } catch (error) {
          return error.message;
        }
      },
    ),
    vscode.commands.registerCommand('words.configure', () => {
      registered = vscode.languages.setLanguageConfiguration('dollar', {
        comments: { lineComment: '#', blockComment: ['<!--', '-->'] },
        brackets: [['{', '}']],
        wordPattern: /\$?\w+/i,
        autoClosingPairs: [
          { open: '"', close: '"', notIn: [vscode.SyntaxTokenType.String] },
          { open: '(', close: ')' },
        ],
        indentationRules: { increaseIndentPattern: /\{$/, decreaseIndentPattern: /^\}/ },
        onEnterRules: [
          {
            beforeText: /^\/\*\*/,
            afterText: /\*\/$/,
            action: { indentAction: vscode.IndentAction.IndentOutdent, appendText: ' * ' },
          },
        ],
      });
    }),
    vscode.commands.registerCommand('words.forget', () => registered.dispose()),
    vscode.commands.registerCommand('words.endless', () => {
      try {
        vscode.languages.setLanguageConfiguration('dollar', { wordPattern: /\w*/ });
        return 'accepted';
      } catch (error) {
        return error.message;
      }
    }),
  );
};
