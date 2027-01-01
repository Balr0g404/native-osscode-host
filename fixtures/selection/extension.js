'use strict';

// Reads and moves the cursors of the active editor, as bookmarks do.

const vscode = require('vscode');

const plain = (selection) => [
  selection.anchor.line,
  selection.anchor.character,
  selection.active.line,
  selection.active.character,
];

exports.activate = (context) => {
  const events = [];
  let last;
  context.subscriptions.push(
    vscode.window.onDidChangeTextEditorSelection(({ textEditor, selections, kind }) => {
      last = textEditor;
      // Read by then, as in VS Code.
      const read = textEditor.selections.map(plain).join(' ') === selections.map(plain).join(' ');
      events.push([read, kind === undefined ? null : kind, ...selections.map(plain)]);
    }),
  );
  const command = (name, run) =>
    context.subscriptions.push(vscode.commands.registerCommand(`selection.${name}`, run));

  command('report', () => {
    const editor = vscode.window.activeTextEditor;
    return {
      selections: editor.selections.map(plain),
      main: plain(editor.selection),
      isSelection: editor.selection instanceof vscode.Selection,
      reversed: editor.selection.isReversed,
      text: editor.document.getText(editor.selection),
      events: events.splice(0),
    };
  });
  // Each argument is an assignment: a list of `[line, character, line, character]`.
  command('select', (...assignments) => {
    const editor = vscode.window.activeTextEditor;
    for (const assigned of assignments) {
      const selections = assigned.map((each) => new vscode.Selection(...each));
      if (selections.length === 1) {
        editor.selection = selections[0];
      } else {
        editor.selections = selections;
      }
    }
    editor.revealRange(editor.selection, vscode.TextEditorRevealType.InCenter);
    return editor.selections.map(plain);
  });
  command('misuse', () => {
    const editor = vscode.window.activeTextEditor;
    const refused = [];
    const attempt = (assign) => {
      try {
        assign();
      } catch (error) {
        refused.push(error.message);
      }
    };
    attempt(() => (editor.selection = new vscode.Range(0, 0, 0, 1)));
    attempt(() => (editor.selections = [new vscode.Selection(0, 0, 0, 1), {}]));
    return refused;
  });
  command('stale', () => {
    last.selection = new vscode.Selection(0, 1, 0, 1);
  });
};
