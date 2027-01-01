'use strict';

// Decorates each TODO of the active editor, as highlighters do, and the end
// of its lines, as inline diagnostics do.

const vscode = require('vscode');

exports.activate = (context) => {
  const todo = vscode.window.createTextEditorDecorationType({
    backgroundColor: 'rgba(255, 0, 0, 0.5)',
    color: new vscode.ThemeColor('editorWarning.foreground'),
    fontWeight: 700,
    textDecoration: 'underline; position: absolute',
    overviewRulerColor: 'orange',
    overviewRulerLane: vscode.OverviewRulerLane.Right,
    rangeBehavior: vscode.DecorationRangeBehavior.ClosedClosed,
    gutterIconPath: context.asAbsolutePath('todo.svg'),
    light: { backgroundColor: '#ffeeee' },
    dark: { before: { contentText: '>', margin: '0 1ch 0 0' } },
  });
  const line = vscode.window.createTextEditorDecorationType({ isWholeLine: true });
  let last;

  function decorate(editor) {
    if (!editor) return;
    last = editor;
    const { document } = editor;
    const ranges = [];
    for (let index = 0; index < document.lineCount; index++) {
      const at = document.lineAt(index).text.indexOf('TODO');
      if (at >= 0) ranges.push(new vscode.Range(index, at, index, at + 4));
    }
    editor.setDecorations(todo, ranges);
    editor.setDecorations(
      line,
      ranges.map((range) => ({
        range: new vscode.Range(range.start.line, 0, range.start.line, Number.MAX_SAFE_INTEGER),
        hoverMessage: [new vscode.MarkdownString('**to do**'), 'by hand'],
        renderOptions: {
          after: { contentText: 'first\nsecond', color: 'gray' },
          dark: { after: { color: '#eee' } },
        },
      })),
    );
  }

  const command = (name, run) =>
    context.subscriptions.push(vscode.commands.registerCommand(`decorations.${name}`, run));

  decorate(vscode.window.activeTextEditor);
  context.subscriptions.push(vscode.window.onDidChangeActiveTextEditor(decorate));
  command('decorate', () => decorate(vscode.window.activeTextEditor));
  command('clear', () => {
    vscode.window.activeTextEditor.setDecorations(todo, []);
    vscode.window.activeTextEditor.setDecorations(line, []);
  });
  command('dispose', () => {
    todo.dispose();
    line.dispose();
    // As VS Code: nothing happens, nothing throws.
    vscode.window.activeTextEditor.setDecorations(todo, [new vscode.Range(0, 0, 0, 1)]);
    todo.dispose();
  });
  command('stale', () => last.setDecorations(todo, [new vscode.Range(0, 0, 0, 1)]));
  command('flood', () => {
    const one = { range: new vscode.Range(0, 0, 0, 1), hoverMessage: 'é'.repeat(1000) };
    vscode.window.activeTextEditor.setDecorations(todo, Array(1000).fill(one));
  });
  command('editor', () => {
    const editor = vscode.window.activeTextEditor;
    const before = editor.options.tabSize;
    editor.options = { tabSize: 8 };
    const [visible] = editor.visibleRanges;
    return {
      tabSize: [before, editor.options.tabSize],
      insertSpaces: editor.options.insertSpaces,
      visible: [visible.start.line, visible.end.line, visible.end.character],
      shown: vscode.window.visibleTextEditors.map((each) => each.document.uri.path),
    };
  });
};
