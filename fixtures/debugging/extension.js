'use strict';

const net = require('net');
const vscode = require('vscode');
const { Adapter, serve } = require('./adapter.js');

const heard = [];
const note = (what) => heard.push(what);

class Inline {
  constructor() {
    const sent = new vscode.EventEmitter();
    this.onDidSendMessage = sent.event;
    this.adapter = new Adapter((message) => sent.fire(message));
  }

  handleMessage(message) {
    this.adapter.handle(message);
  }

  dispose() {
    note('inline disposed');
  }
}

const described = (breakpoint) => [
  breakpoint.location.uri.path,
  breakpoint.location.range.start.line,
  breakpoint.condition,
];

const actions = {
  heard: () => heard.splice(0),
  async start([configuration, options]) {
    const folder = (vscode.workspace.workspaceFolders || [])[0];
    return vscode.debug.startDebugging(folder, configuration, options);
  },
  async startChild([configuration]) {
    return vscode.debug.startDebugging(undefined, configuration, vscode.debug.activeDebugSession);
  },
  active() {
    const session = vscode.debug.activeDebugSession;
    return (
      session && {
        id: session.id,
        type: session.type,
        name: session.name,
        parent: session.parentSession && session.parentSession.id,
        program: session.configuration.program,
      }
    );
  },
  custom: async ([args]) => {
    try {
      return await vscode.debug.activeDebugSession.customRequest('steps/echo', args);
    } catch (error) {
      return { error: error.message };
    }
  },
  stop: () => vscode.debug.stopDebugging(),
  print: ([text]) => vscode.debug.activeDebugConsole.appendLine(text),
  breakpoints: () => vscode.debug.breakpoints.map(described),
  addBreakpoint() {
    const at = new vscode.Location(vscode.Uri.file('/w/own.txt'), new vscode.Position(4, 0));
    const breakpoint = new vscode.SourceBreakpoint(at, true, 'x > 1');
    vscode.debug.addBreakpoints([breakpoint, breakpoint]);
    const during = vscode.debug.breakpoints.length;
    vscode.debug.removeBreakpoints([breakpoint]);
    return [during, vscode.debug.breakpoints.length, typeof breakpoint.id];
  },
  sources: () => [
    vscode.debug.asDebugSourceUri({ path: '/w/a.txt' }).toString(),
    vscode.debug.asDebugSourceUri({ path: 'a b', sourceReference: 7 }).toString(),
  ],
  stranger() {
    try {
      vscode.debug.registerDebugAdapterDescriptorFactory('other', {});
    } catch (error) {
      return error.message;
    }
    return undefined;
  },
};

exports.activate = (context) => {
  const { debug } = vscode;
  context.subscriptions.push(
    vscode.commands.registerCommand('debugging.run', async (what, ...args) => actions[what](args)),
    vscode.commands.registerCommand('debugging.pick', (configuration) =>
      configuration.cancel ? undefined : `picked for ${configuration.name}`,
    ),

    debug.registerDebugConfigurationProvider('steps', {
      resolveDebugConfiguration(folder, configuration) {
        if (configuration.cancel === 'early') return undefined;
        if (!configuration.type) {
          const editor = vscode.window.activeTextEditor;
          return {
            type: 'steps',
            request: 'launch',
            name: 'Current file',
            program: editor && editor.document.uri.path,
          };
        }
        return { ...configuration, resolved: folder ? folder.name : null };
      },
      resolveDebugConfigurationWithSubstitutedVariables: (folder, configuration) => ({
        ...configuration,
        seen: configuration.program,
      }),
      provideDebugConfigurations: () => [{ type: 'steps', request: 'launch', name: 'Provided' }],
    }),
    debug.registerDebugConfigurationProvider(
      'steps',
      { provideDebugConfigurations: () => [{ type: 'steps', request: 'attach', name: 'Found' }] },
      vscode.DebugConfigurationProviderTriggerKind.Dynamic,
    ),

    debug.registerDebugAdapterDescriptorFactory('inline', {
      createDebugAdapterDescriptor: () => new vscode.DebugAdapterInlineImplementation(new Inline()),
    }),
    debug.registerDebugAdapterDescriptorFactory('server', {
      createDebugAdapterDescriptor: () =>
        new Promise((resolve) => {
          const server = net.createServer((socket) => {
            server.close();
            serve(socket, socket, () => socket.end());
          });
          server.listen(0, '127.0.0.1', () =>
            resolve(new vscode.DebugAdapterServer(server.address().port)),
          );
        }),
    }),
    debug.registerDebugAdapterTrackerFactory('*', {
      createDebugAdapterTracker: (session) => ({
        onWillStartSession: () => note(`will start ${session.type}`),
        onWillReceiveMessage: (message) => note(`> ${message.command}`),
        onDidSendMessage: (message) =>
          note(message.type === 'event' ? `< ${message.event}` : `< ${message.command}`),
        onWillStopSession: () => note('will stop'),
        onExit: (code) => note(`exit ${code}`),
      }),
    }),

    debug.onDidStartDebugSession((session) => note(`started ${session.name}`)),
    debug.onDidTerminateDebugSession((session) => note(`terminated ${session.name}`)),
    debug.onDidChangeActiveDebugSession((session) => note(`active ${session && session.name}`)),
    debug.onDidReceiveDebugSessionCustomEvent(({ event, body }) =>
      note(`custom ${event} ${body.program}`),
    ),
    debug.onDidChangeBreakpoints(({ added, removed }) =>
      note(`breakpoints +${added.length} -${removed.length}`),
    ),
  );
};
