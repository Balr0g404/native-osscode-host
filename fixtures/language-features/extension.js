'use strict';

const vscode = require('vscode');

function activate(context) {
  const { languages, commands, workspace } = vscode;
  const diagnostics = languages.createDiagnosticCollection('todo');
  context.subscriptions.push(diagnostics);

  const hover = languages.registerHoverProvider(
    { pattern: '**/*.txt' },
    {
      provideHover(document, position) {
        const range = document.getWordRangeAtPosition(position);
        const md = new vscode.MarkdownString().appendCodeblock('word', 'text');
        return new vscode.Hover([md, 'plain **markdown**'], range);
      },
    },
  );

  context.subscriptions.push(
    hover,

    languages.registerCompletionItemProvider(
      'plaintext',
      {
        provideCompletionItems(document, position, token, context) {
          const item = new vscode.CompletionItem('alpha', vscode.CompletionItemKind.Keyword);
          item.detail = `kind ${context.triggerKind}:${context.triggerCharacter || ''}`;
          item.documentation = new vscode.MarkdownString('*first*');
          item.insertText = new vscode.SnippetString('alpha($1)');
          item.range = new vscode.Range(position.translate(0, -1), position);
          return [item, { label: { label: 'beta', detail: ' (label detail)' }, sortText: 'b' }];
        },
        // Filled in when the editor shows or picks the item.
        resolveCompletionItem(item) {
          if (item.label !== 'alpha') return item;
          item.documentation = new vscode.MarkdownString('*resolved*');
          item.additionalTextEdits = [
            vscode.TextEdit.insert(new vscode.Position(0, 0), 'import alpha\n'),
          ];
          return item;
        },
      },
      '.',
      ':',
    ),

    // A second provider for the same documents: results are merged.
    languages.registerCompletionItemProvider('*', {
      provideCompletionItems() {
        return new vscode.CompletionList([new vscode.CompletionItem('gamma')], true);
      },
    }),

    // A provider that always throws: skipped, the others still answer.
    languages.registerCompletionItemProvider('plaintext', {
      provideCompletionItems() {
        throw new Error('broken provider');
      },
    }),

    languages.registerDefinitionProvider('plaintext', {
      provideDefinition(document) {
        return [
          new vscode.Location(document.uri, new vscode.Position(0, 0)),
          {
            targetUri: vscode.Uri.file('/elsewhere/other.txt'),
            targetRange: new vscode.Range(2, 0, 3, 0),
            targetSelectionRange: new vscode.Range(2, 1, 2, 4),
          },
        ];
      },
    }),

    languages.registerDocumentFormattingEditProvider('plaintext', {
      provideDocumentFormattingEdits(document, options) {
        const whole = new vscode.Range(0, 0, document.lineCount, 0);
        const indent = options.insertSpaces ? ' '.repeat(options.tabSize) : '\t';
        return [vscode.TextEdit.replace(whole, indent + document.getText().toUpperCase())];
      },
    }),

    commands.registerCommand('languageFeatures.lint', () => {
      for (const document of workspace.textDocuments) {
        const found = [];
        document
          .getText()
          .split(/\r\n|\r|\n/)
          .forEach((line, index) => {
            for (let at = line.indexOf('TODO'); at !== -1; at = line.indexOf('TODO', at + 4)) {
              const diagnostic = new vscode.Diagnostic(
                new vscode.Range(index, at, index, at + 4),
                'TODO left in the text',
                vscode.DiagnosticSeverity.Warning,
              );
              diagnostic.source = 'todo-lint';
              diagnostic.code = 42;
              diagnostic.tags = [vscode.DiagnosticTag.Unnecessary];
              found.push(diagnostic);
            }
          });
        diagnostics.set(document.uri, found);
      }
    }),
    commands.registerCommand('languageFeatures.deleteFirst', () => {
      diagnostics.delete(workspace.textDocuments[0].uri);
    }),
    commands.registerCommand('languageFeatures.clear', () => diagnostics.clear()),
    // A command's value goes back to whoever ran it.
    commands.registerCommand('languageFeatures.answer', (extra) => ({
      answer: 42,
      list: [1, 2],
      extra,
      skipped: () => 0,
    })),
    commands.registerCommand('languageFeatures.nothing', () => {}),
    // Edits the document the way an extension does: through the editor.
    commands.registerCommand('languageFeatures.insertHeader', async (text) => {
      const document = workspace.textDocuments[0];
      const edit = new vscode.WorkspaceEdit();
      edit.insert(document.uri, new vscode.Position(0, 0), String(text));
      return { applied: await workspace.applyEdit(edit) };
    }),
    // Creates, renames and deletes files around the document, through the editor.
    commands.registerCommand('languageFeatures.files', async (contents) => {
      const document = workspace.textDocuments[0].uri;
      const beside = (name) => vscode.Uri.joinPath(document, '..', name);
      const edit = new vscode.WorkspaceEdit();
      edit.createFile(beside('new.txt'), { overwrite: true, contents: Buffer.from(contents) });
      edit.insert(document, new vscode.Position(0, 0), 'moved ');
      edit.renameFile(document, beside('moved.txt'));
      edit.insert(beside('other.txt'), new vscode.Position(0, 0), 'see moved.txt ');
      edit.deleteFile(beside('old'), { recursive: true });
      return { applied: await workspace.applyEdit(edit) };
    }),
    // Asks the person three things, through the editor.
    commands.registerCommand('languageFeatures.ask', async () => {
      const name = await vscode.window.showInputBox({ prompt: 'Name?' });
      const pick = await vscode.window.showQuickPick(['alpha', 'beta'], { placeHolder: 'one' });
      const button = await vscode.window.showInformationMessage('Sure?', 'Yes', 'No');
      return {
        name: name === undefined ? null : name,
        pick: pick === undefined ? null : pick,
        button: button === undefined ? null : button,
      };
    }),
    // A plain notification: asks nothing.
    commands.registerCommand('languageFeatures.notify', () => {
      vscode.window.showInformationMessage('just so you know');
      return 'sent';
    }),
    // Runs a command nobody has: the editor says so.
    commands.registerCommand('languageFeatures.unknownCommand', async () => {
      try {
        await vscode.commands.executeCommand('no.such.command');
        return 'ran';
      } catch (error) {
        return error.message;
      }
    }),
    commands.registerCommand('languageFeatures.disposeHover', () => hover.dispose()),
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
