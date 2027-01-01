'use strict';

// Source control of a folder that has none: two changes, one of them staged
// when it is asked to be.

const vscode = require('vscode');

const heard = [];
const file = (path) => vscode.Uri.file(`/w/${path}`);

exports.activate = (context) => {
  const pen = vscode.scm.createSourceControl('pen', 'Pen', vscode.Uri.file('/w'));
  pen.inputBox.placeholder = 'Message ({0} to commit)';
  pen.acceptInputCommand = { command: 'pen.commit', title: 'Commit', arguments: [pen] };
  pen.statusBarCommands = [{ command: 'pen.pull', title: '$(sync) main', tooltip: 'Pull' }];

  const staged = pen.createResourceGroup('staged', 'Staged');
  staged.hideWhenEmpty = true;
  const changes = pen.createResourceGroup('changes', 'Changes');
  const state = (path, contextValue) => ({
    resourceUri: file(path),
    contextValue,
    command: { command: 'pen.open', title: 'Open', arguments: [path] },
    decorations: { tooltip: contextValue, strikeThrough: false },
  });
  changes.resourceStates = [state('src/a.txt', 'edited'), state('b.txt', 'new')];

  const paths = (states) => states.map(({ resourceUri }) => resourceUri.path);
  const actions = {
    heard: () => heard.splice(0),
    message: () => [pen.inputBox.value, vscode.scm.inputBox === pen.inputBox],
    template(text) {
      pen.commitTemplate = text;
    },
    count(count) {
      pen.count = count;
    },
    second: () => vscode.scm.createSourceControl('ink', 'Ink').id,
    end: () => pen.dispose(),
    push() {
      pen.actionButton = { enabled: true, command: { command: 'pen.pull', title: 'Push 1' } };
    },
    proposed() {
      const { TimelineItem, SourceControlInputBoxValidationType: type } = vscode;
      pen.inputBox.showValidationMessage('too long', type.Warning);
      return [
        new TimelineItem('first', 7).timestamp,
        type[1],
        typeof vscode.commands.registerDiffInformationCommand,
        // Not one of those this extension enables.
        typeof vscode.TabInputTextMerge,
      ];
    },
  };
  const register = vscode.commands.registerCommand;
  context.subscriptions.push(
    register('pen.run', (what, ...args) => actions[what](...args)),
    register('pen.commit', (control) => {
      heard.push(`commit ${control.id}: ${control.inputBox.value}`);
      control.inputBox.value = '';
    }),
    register('pen.pull', (control) => heard.push(`pull ${control && control.label}`)),
    register('pen.open', (path) => heard.push(`open ${path}`)),
    register('pen.stageAll', (group) => heard.push(`stage all of ${group.label}`)),
    register('pen.stage', (...states) => {
      heard.push(`stage ${paths(states)}`);
      staged.resourceStates = [...staged.resourceStates, ...states];
      changes.resourceStates = changes.resourceStates.filter((each) => !states.includes(each));
    }),
  );
};
