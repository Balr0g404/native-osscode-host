'use strict';

// Debugging (`vscode.debug`). Editors have debuggers' clients that speak the
// Debug Adapter Protocol; extensions have the adapters, and much to say before
// and while one runs. So a session is an address of this machine that speaks
// the protocol: the editor's client connects there, and what goes through is
// what extensions are told of (`extHostDebugService.ts` in
// src/vs/workbench/api/common, `debugConfigurationManager.ts` in
// src/vs/workbench/contrib/debug/browser).
//
// Whoever connects can run programs, and the protocol has no password: an
// address takes one connection, soon after it was asked for, and no other.

const childProcess = require('child_process');
const nodeFs = require('fs');
const net = require('net');
const nodePath = require('path');
const os = require('os');
const { randomUUID } = require('crypto');
const { killGroup, trackGroup } = require('./process-groups.cjs');
const { Disposable, EventEmitter, Uri } = require('./workspace.cjs').classes;

/** How long the editor has to connect. */
const CONNECT_DEADLINE = 30_000;
/** How long an adapter that is asked to end may take. */
const STOP_DEADLINE = 2_000;
const MAX_MESSAGE = 64 * 1024 * 1024;
/** Requests of extensions are numbered from here, out of the editor's way. */
const OWN_SEQ = 1_000_000_000;

// The events the editor handles; the others are for extensions
// (`rawDebugSession.ts`).
const KNOWN_EVENTS = new Set([
  'initialized',
  'loadedSource',
  'capabilities',
  'stopped',
  'continued',
  'thread',
  'output',
  'breakpoint',
  'exited',
  'terminated',
  'progressStart',
  'progressUpdate',
  'progressEnd',
  'invalidated',
  'memory',
  'process',
  'module',
]);

const sameType = (a, b) => String(a).toLowerCase() === String(b).toLowerCase();
const copy = (value) => JSON.parse(JSON.stringify(value));

/** JSON with comments and commas at the end of lists, as VS Code's files. */
function parseJsonc(text) {
  const tokens =
    /"(?:[^"\\]|\\.)*"|\/\/[^\n]*|\/\*[\s\S]*?\*\/|,(?=(?:\s|\/\/[^\n]*|\/\*[\s\S]*?\*\/)*[\]}])/g;
  return JSON.parse(
    text.replace(/^\uFEFF/, '').replace(tokens, (token) => (token[0] === '"' ? token : ' ')),
  );
}

/** Reads the messages of a stream: `Content-Length: n`, and JSON. */
function createReader(onMessage, onBroken) {
  let buffer = Buffer.alloc(0);
  return (chunk) => {
    buffer = buffer.length ? Buffer.concat([buffer, chunk]) : chunk;
    for (;;) {
      const end = buffer.indexOf('\r\n\r\n');
      if (end < 0) {
        if (buffer.length > 64 * 1024) onBroken(new Error('no message in what was sent'));
        return;
      }
      const length = /content-length:\s*(\d+)/i.exec(buffer.toString('latin1', 0, end));
      if (!length || Number(length[1]) > MAX_MESSAGE) {
        onBroken(new Error('a message without a length, or too long'));
        return;
      }
      const start = end + 4;
      const next = start + Number(length[1]);
      if (buffer.length < next) return;
      const text = buffer.toString('utf8', start, next);
      buffer = buffer.subarray(next);
      let message;
      try {
        message = JSON.parse(text);
      } catch (error) {
        onBroken(error);
        return;
      }
      onMessage(message);
    }
  };
}

function write(stream, message) {
  if (stream.destroyed || stream.writableEnded) return;
  const body = Buffer.from(JSON.stringify(message));
  stream.write(`Content-Length: ${body.length}\r\n\r\n`);
  stream.write(body);
}

// ---------------------------------------------------------------- adapters
// Each: `send(message)`, `stop()`, and it calls `on.message`, `on.exit` once,
// `on.error` and `on.stderr`.

function adapterOverStream(stream, on, stop) {
  let over = false;
  const exit = (code) => {
    if (over) return;
    over = true;
    on.exit(code);
  };
  stream.on(
    'data',
    createReader(on.message, (error) => {
      on.error(error);
      stop();
      exit(undefined);
    }),
  );
  return exit;
}

function startExecutable(descriptor, on) {
  const { command, args = [], options = {} } = descriptor;
  // The runtime extensions name `node` is the one this runs on, if it is one.
  const isNode = command === 'node' && !process.versions.deno;
  const child = childProcess.spawn(isNode ? process.execPath : command, args, {
    cwd: options.cwd,
    env: { ...process.env, ...options.env },
    stdio: ['pipe', 'pipe', 'pipe'],
    detached: process.platform !== 'win32',
    windowsHide: true,
  });
  trackGroup(child);
  const stop = () => killGroup(child);
  const exit = adapterOverStream(child.stdout, on, stop);
  child.stderr.on('data', (chunk) => on.stderr(chunk.toString('utf8')));
  child.stdin.on('error', () => {});
  return new Promise((resolve, reject) => {
    child.once('error', (error) => {
      reject(new Error(`the debug adapter ${command} does not start: ${error.message}`));
      exit(undefined);
    });
    child.once('spawn', () => resolve({ send: (message) => write(child.stdin, message), stop }));
    child.once('close', (code) => exit(code === null ? undefined : code));
  });
}

function connectTo(where, on) {
  return new Promise((resolve, reject) => {
    const socket = net.connect(where);
    socket.once('error', (error) => {
      reject(new Error(`the debug adapter cannot be reached: ${error.message}`));
      on.error(error);
    });
    const stop = () => socket.end();
    const exit = adapterOverStream(socket, on, stop);
    socket.once('close', () => exit(undefined));
    socket.once('connect', () => resolve({ send: (message) => write(socket, message), stop }));
  });
}

function startInline({ implementation }, on) {
  let over = false;
  implementation.onDidSendMessage((message) => on.message(message));
  return {
    send: (message) => implementation.handleMessage(message),
    stop() {
      if (over) return;
      over = true;
      if (implementation.dispose) implementation.dispose();
      on.exit(0);
    },
  };
}

// An adapter's description is read by its shape: an extension may bundle the
// classes.
function startAdapter(descriptor, on) {
  if (descriptor.implementation) return startInline(descriptor, on);
  if (descriptor.port !== undefined) {
    return connectTo({ port: descriptor.port, host: descriptor.host || '127.0.0.1' }, on);
  }
  if (descriptor.path !== undefined) return connectTo({ path: descriptor.path }, on);
  return startExecutable(descriptor, on);
}

module.exports = function createDebug(send, api, { asker, extensionDir }) {
  const configurationProviders = [];
  const factories = new Map(); // by type, in lower case
  const trackerFactories = [];
  const sessions = new Map(); // by id: those that began
  let breakpoints = [];
  let active;
  const events = {
    started: new EventEmitter(),
    terminated: new EventEmitter(),
    activeChanged: new EventEmitter(),
    custom: new EventEmitter(),
    breakpoints: new EventEmitter(),
    stackItem: new EventEmitter(),
  };
  const never = () => new api.CancellationTokenSource().token;

  const declared = () => {
    try {
      const manifest = JSON.parse(
        nodeFs.readFileSync(nodePath.join(extensionDir, 'package.json'), 'utf8'),
      );
      return (manifest.contributes && manifest.contributes.debuggers) || [];
    } catch {
      return [];
    }
  };
  const debuggerOf = (type) =>
    Object.assign({}, ...declared().filter((each) => sameType(each.type, type)));

  /** The adapter a manifest names (`platformAdapterExecutable`). */
  function executableOf(type) {
    const all = debuggerOf(type);
    const here =
      { win32: all.win || all.windows, darwin: all.osx, linux: all.linux }[process.platform] || {};
    const pick = (name) => here[name] || all[name];
    const inside = (path) =>
      typeof path === 'string' && !nodePath.isAbsolute(path)
        ? nodePath.join(extensionDir, path)
        : path;
    const program = inside(pick('program'));
    // A runtime is a path when it begins with a dot.
    const runtime = pick('runtime');
    const args = pick('args') || [];
    if (runtime) {
      return new api.DebugAdapterExecutable(runtime[0] === '.' ? inside(runtime) : runtime, [
        ...(pick('runtimeArgs') || []),
        ...(program ? [program] : []),
        ...args,
      ]);
    }
    return program ? new api.DebugAdapterExecutable(program, args) : undefined;
  }

  // ------------------------------------------------------------ variables

  /** What a person gave up on: the session does not start. */
  class Cancelled extends Error {}

  async function ask(input) {
    const given = (value) => {
      if (value === undefined) throw new Cancelled();
      return value;
    };
    switch (input.type) {
      case 'promptString':
        return given(
          await api.window.showInputBox({
            prompt: input.description,
            value: input.default,
            password: input.password,
          }),
        );
      case 'pickString': {
        const items = (input.options || []).map((option) =>
          typeof option === 'string' ? { label: option, value: option } : option,
        );
        const picked = await api.window.showQuickPick(items, { placeHolder: input.description });
        return given(picked && picked.value);
      }
      case 'command':
        return given(await api.commands.executeCommand(input.command, input.args));
      default:
        throw new Error(`the input '${input.id}' has an unknown type`);
    }
  }

  /** `${...}` in the texts of a configuration (`variableResolver.ts`). */
  async function substitute(configuration, folder, inputs) {
    const asked = new Map();
    const { variables = {} } = debuggerOf(configuration.type);
    const editor = api.window.activeTextEditor;
    const file = () => {
      if (!editor) throw new Error('a variable needs an editor, and none is open');
      return editor.document.uri.fsPath;
    };
    const folderNamed = (name) => {
      const found = name
        ? (api.workspace.workspaceFolders || []).find((each) => each.name === name)
        : folder;
      if (!found) throw new Error('a variable needs a folder, and none is open');
      return found.uri.fsPath;
    };
    const relative = (path) => (folder ? nodePath.relative(folder.uri.fsPath, path) : path);
    const names = {
      workspaceFolder: folderNamed,
      workspaceRoot: folderNamed,
      workspaceFolderBasename: (name) => nodePath.basename(folderNamed(name)),
      workspaceRootFolderName: (name) => nodePath.basename(folderNamed(name)),
      cwd: () => (folder ? folder.uri.fsPath : process.cwd()),
      userHome: () => os.homedir(),
      pathSeparator: () => nodePath.sep,
      '/': () => nodePath.sep,
      file,
      relativeFile: () => relative(file()),
      relativeFileDirname: () => nodePath.dirname(relative(file())),
      fileDirname: () => nodePath.dirname(file()),
      fileDirnameBasename: () => nodePath.basename(nodePath.dirname(file())),
      fileBasename: () => nodePath.basename(file()),
      fileBasenameNoExtension: () => nodePath.parse(file()).name,
      fileExtname: () => nodePath.extname(file()),
      fileWorkspaceFolder: () => {
        const owner = editor && api.workspace.getWorkspaceFolder(editor.document.uri);
        return owner ? owner.uri.fsPath : folderNamed();
      },
      lineNumber: () => String(file() && editor.selection.active.line + 1),
      columnNumber: () => String(file() && editor.selection.active.character + 1),
      selectedText: () => file() && editor.document.getText(editor.selection),
      env: (name) => process.env[name] || '',
      config: (name) => {
        const at = name.lastIndexOf('.');
        const value = api.workspace
          .getConfiguration(at < 0 ? undefined : name.slice(0, at), folder && folder.uri)
          .get(name.slice(at + 1));
        if (value === undefined || value === null || typeof value === 'object') {
          throw new Error(`the setting '${name}' is not there, or not a text`);
        }
        return String(value);
      },
      // The command is the extension's own name for it, or any.
      command: async (name) => {
        const value = await api.commands.executeCommand(
          variables[name] || name,
          copy(configuration),
        );
        if (value === undefined || value === null) throw new Cancelled();
        return String(value);
      },
      input: async (name) => {
        const input = (inputs || []).find((each) => each.id === name);
        if (!input) throw new Error(`the input '${name}' is not defined`);
        return String(await ask(input));
      },
    };
    const valueOf = (variable) => {
      if (!asked.has(variable)) {
        const at = variable.indexOf(':');
        const name = at < 0 ? variable : variable.slice(0, at);
        const known = Object.prototype.hasOwnProperty.call(names, name);
        asked.set(
          variable,
          known ? names[name](at < 0 ? undefined : variable.slice(at + 1)) : undefined,
        );
      }
      return asked.get(variable);
    };
    const resolve = async (value) => {
      if (typeof value === 'string') {
        let result = '';
        let last = 0;
        for (const match of value.matchAll(/\$\{([^{}]+)\}/g)) {
          const replaced = await valueOf(match[1]);
          result += value.slice(last, match.index);
          result += replaced === undefined ? match[0] : replaced;
          last = match.index + match[0].length;
        }
        return result + value.slice(last);
      }
      if (Array.isArray(value)) {
        const all = [];
        for (const each of value) all.push(await resolve(each));
        return all;
      }
      if (value && typeof value === 'object') {
        const all = {};
        for (const [key, each] of Object.entries(value)) all[key] = await resolve(each);
        return all;
      }
      return value;
    };
    return resolve(configuration);
  }

  // -------------------------------------------------------- configurations

  /** A configuration ready for the adapter; `undefined`: given up. */
  async function prepare(given, folder, kind) {
    let configuration = copy(given);
    const inputs = configuration.__inputs;
    delete configuration.__inputs;
    const uses = (method, type) =>
      configurationProviders.filter(
        (each) => sameType(each.type, type) && typeof each.provider[method] === 'function',
      );
    const pass = async (method, type) => {
      for (const { provider } of uses(method, type)) {
        if (!configuration) return;
        configuration = await provider[method](folder, configuration, never());
      }
    };
    const seen = new Set();
    while (configuration && !seen.has(configuration.type || kind)) {
      const type = configuration.type || kind;
      seen.add(type);
      await pass('resolveDebugConfiguration', type);
      await pass('resolveDebugConfiguration', '*');
    }
    if (!configuration) return undefined;
    // Of this platform: over the others.
    const here = { win32: 'windows', darwin: 'osx', linux: 'linux' }[process.platform];
    configuration = { ...configuration, ...configuration[here] };
    for (const name of ['windows', 'osx', 'linux']) delete configuration[name];
    configuration = await substitute(configuration, folder, inputs);
    await pass('resolveDebugConfigurationWithSubstitutedVariables', configuration.type);
    await pass('resolveDebugConfigurationWithSubstitutedVariables', '*');
    return configuration || undefined;
  }

  const launchFile = (folder) => {
    const path = nodePath.join(folder.uri.fsPath, '.vscode', 'launch.json');
    return nodeFs.existsSync(path) ? parseJsonc(nodeFs.readFileSync(path, 'utf8')) : {};
  };

  /** The configurations of `launch.json` with this name. */
  function named(name, folder) {
    const folders = folder ? [folder] : api.workspace.workspaceFolders || [];
    for (const each of folders) {
      const { configurations = [], compounds = [], inputs } = launchFile(each);
      const compound = compounds.find((one) => one.name === name);
      const names = compound
        ? compound.configurations.map((one) => (typeof one === 'string' ? one : one.name))
        : [name];
      const found = names.map((one) => configurations.find((each) => each.name === one));
      if (found.every(Boolean)) {
        return found.map((one) => ({
          folder: each,
          configuration: inputs ? { ...one, __inputs: inputs } : one,
        }));
      }
    }
    throw new Error(`Configuration '${name}' is missing in 'launch.json'.`);
  }

  // ------------------------------------------------------------- sessions

  class Session {
    constructor(configuration, folder, parent) {
      const session = this;
      let { name } = configuration;
      this.id = randomUUID();
      this.pending = new Map(); // seq → the request an extension made
      this.nextSeq = OWN_SEQ;
      this.early = []; // for the editor, before it is there
      this.trackers = [];
      this.adapter = undefined;
      this.client = undefined;
      this.capabilities = {};
      this.over = false;
      this.configuration = configuration;
      this.api = Object.freeze({
        id: this.id,
        type: configuration.type,
        get name() {
          return name;
        },
        set name(value) {
          name = value;
        },
        parentSession: parent,
        workspaceFolder: folder,
        configuration,
        customRequest: (command, args) => session.request(command, args),
        // The editor's: this does not know how the adapter calls them.
        getDebugProtocolBreakpoint: () => Promise.resolve(undefined),
      });
    }

    track(method, ...args) {
      for (const tracker of this.trackers) {
        try {
          if (typeof tracker[method] === 'function') tracker[method](...args);
        } catch (error) {
          process.stderr.write(`debug tracker: ${(error && error.stack) || error}\n`);
        }
      }
    }

    toClient(message) {
      if (this.client) write(this.client, message);
      else this.early.push(message);
    }

    event(name, body) {
      this.nextSeq += 1;
      this.toClient({ type: 'event', seq: this.nextSeq, event: name, body });
    }

    /** What an adapter that ended before the editor came had to say. */
    lastWords() {
      const said = this.early.map((each) => (each.body && each.body.output) || '').join('');
      return `the debug adapter ended at once${said && `: ${said.trim().slice(0, 2000)}`}`;
    }

    toAdapter(message) {
      this.track('onWillReceiveMessage', message);
      this.adapter.send(message);
    }

    /** A request of an extension to the adapter. */
    request(command, args) {
      if (this.over) return Promise.reject(new Error('the debug session is over'));
      this.nextSeq += 1;
      const seq = this.nextSeq;
      return new Promise((resolve, reject) => {
        this.pending.set(seq, { resolve, reject });
        this.toAdapter({ type: 'request', seq, command, arguments: args });
      });
    }

    fromAdapter(message) {
      this.track('onDidSendMessage', message);
      if (message.type === 'response') {
        const own = this.pending.get(message.request_seq);
        if (own) {
          this.pending.delete(message.request_seq);
          if (message.success) own.resolve(message.body);
          else own.reject(new Error(message.message || `${message.command} failed`));
          return;
        }
        if (message.command === 'initialize' && message.body) this.capabilities = message.body;
      }
      if (message.type === 'event') {
        if (message.event === 'capabilities') {
          Object.assign(this.capabilities, message.body && message.body.capabilities);
        }
        if (message.event === 'terminated') this.terminated = true;
        if (!KNOWN_EVENTS.has(message.event)) {
          events.custom.fire({ session: this.api, event: message.event, body: message.body });
        }
      }
      this.toClient(message);
      if (message.type === 'response' && message.command === 'disconnect') this.end();
    }

    fromClient(message) {
      if (message.type === 'request') {
        if (message.command === 'launch' || message.command === 'attach') {
          // What the extension made of it, not what the editor has.
          const { __restart } = message.arguments || {};
          message.command = this.configuration.request === 'attach' ? 'attach' : 'launch';
          message.arguments = { ...this.configuration, __sessionId: this.id, __restart };
        } else if (message.command === 'setBreakpoints') {
          noteBreakpoints(message.arguments || {});
        }
      }
      this.toAdapter(message);
    }

    begin(socket) {
      this.client = socket;
      for (const message of this.early.splice(0)) write(socket, message);
      if (this.over) {
        socket.end();
        return;
      }
      sessions.set(this.id, this);
      events.started.fire(this.api);
      setActive(this);
      const reader = createReader(
        (message) => this.fromClient(message),
        () => socket.destroy(),
      );
      socket.on('data', reader);
      socket.on('error', () => {});
      socket.on('close', () => this.end());
    }

    /** The adapter is gone. */
    exited(code) {
      this.track('onExit', code, undefined);
      if (!this.terminated) this.event('terminated', {});
      this.terminated = true;
      this.end();
    }

    end() {
      if (this.over) return;
      this.over = true;
      for (const { reject } of this.pending.values()) {
        reject(new Error('the debug session is over'));
      }
      this.pending.clear();
      this.track('onWillStopSession');
      if (this.adapter) this.adapter.stop();
      if (this.client) this.client.end();
      if (sessions.delete(this.id)) {
        if (active === this) setActive([...sessions.values()].pop());
        events.terminated.fire(this.api);
      }
    }

    /** `stopDebugging`: asks the adapter, and does not wait long. */
    async stop() {
      const attached = this.configuration.request === 'attach';
      const asked =
        this.capabilities.supportsTerminateRequest && !attached
          ? this.request('terminate', {})
          : this.request('disconnect', { terminateDebuggee: !attached });
      let timer;
      await Promise.race([
        asked.catch(() => {}),
        new Promise((resolve) => (timer = setTimeout(resolve, STOP_DEADLINE))),
      ]);
      clearTimeout(timer);
      if (!this.terminated) this.event('terminated', {});
      this.terminated = true;
      this.end();
    }
  }

  function setActive(session) {
    if (active === session) return;
    active = session;
    events.activeChanged.fire(session && session.api);
  }

  /** The editor told the adapter the breakpoints of a file: all there are. */
  function noteBreakpoints({ source = {}, breakpoints: set = [] }) {
    if (!source.path) return;
    const uri = Uri.file(source.path);
    const isHere = (each) => each.location && each.location.uri.toString() === uri.toString();
    const keyOf = (each) =>
      JSON.stringify([
        each.location.range.start.line,
        each.condition,
        each.hitCondition,
        each.logMessage,
      ]);
    const before = new Map(breakpoints.filter(isHere).map((each) => [keyOf(each), each]));
    const now = set.map((each) => {
      const at = new api.Position((each.line || 1) - 1, each.column ? each.column - 1 : 0);
      const made = withId(
        new api.SourceBreakpoint(
          new api.Location(uri, at),
          true,
          each.condition,
          each.hitCondition,
          each.logMessage,
        ),
      );
      return before.get(keyOf(made)) || made;
    });
    change(
      now.filter((each) => !breakpoints.includes(each)),
      [...before.values()].filter((each) => !now.includes(each)),
    );
  }

  function withId(breakpoint) {
    if (!breakpoint.id) {
      Object.defineProperty(breakpoint, 'id', { value: randomUUID(), enumerable: true });
    }
    return breakpoint;
  }

  function change(added, removed) {
    if (!added.length && !removed.length) return;
    breakpoints = breakpoints.filter((each) => !removed.includes(each)).concat(added);
    events.breakpoints.fire({ added, removed, changed: [] });
  }

  async function startSession({
    configuration: given,
    debug_type: kind,
    folder: folderUri,
    parent,
  }) {
    const folders = api.workspace.workspaceFolders || [];
    const folder = folderUri
      ? folders.find((each) => each.uri.toString() === folderUri)
      : folders[0];
    let configuration;
    try {
      configuration = await prepare(given, folder, kind);
    } catch (error) {
      if (error instanceof Cancelled) return undefined;
      throw error;
    }
    if (!configuration) return undefined;
    if (!configuration.type) throw new Error("the configuration has no 'type'");
    if (!['launch', 'attach'].includes(configuration.request)) {
      throw new Error("the configuration's 'request' is neither 'launch' nor 'attach'");
    }

    const parentSession = parent && sessions.get(parent);
    const session = new Session(configuration, folder, parentSession && parentSession.api);
    const executable = executableOf(configuration.type);
    const factory = factories.get(configuration.type.toLowerCase());
    const descriptor = factory
      ? await factory.createDebugAdapterDescriptor(session.api, executable)
      : executable;
    if (!descriptor) throw new Error(`no debug adapter for the type '${configuration.type}'`);
    for (const { type, factory: each } of trackerFactories) {
      if (type !== '*' && !sameType(type, configuration.type)) continue;
      const tracker = await each.createDebugAdapterTracker(session.api);
      if (tracker) session.trackers.push(tracker);
    }
    session.track('onWillStartSession');
    session.adapter = await startAdapter(descriptor, {
      message: (message) => session.fromAdapter(message),
      exit: (code) => session.exited(code),
      error: (error) => session.track('onError', error),
      stderr: (output) => session.event('output', { category: 'stderr', output }),
    });
    if (session.over) throw new Error(session.lastWords());
    if (configuration.preLaunchTask) {
      session.event('output', {
        category: 'console',
        output: 'preLaunchTask is not run by this editor: run it first if the program needs it.\n',
      });
    }

    return new Promise((resolve, reject) => {
      const server = net.createServer({ pauseOnConnect: false });
      const late = setTimeout(() => {
        server.close();
        session.end();
      }, CONNECT_DEADLINE);
      late.unref?.();
      server.maxConnections = 1;
      server.once('connection', (socket) => {
        clearTimeout(late);
        server.close();
        session.begin(socket);
      });
      server.once('error', (error) => {
        clearTimeout(late);
        session.end();
        reject(error);
      });
      server.listen(0, '127.0.0.1', () =>
        resolve({ port: server.address().port, configuration, id: session.id }),
      );
    });
  }

  async function provideConfigurations({ debug_type: type, folder: folderUri, dynamic }) {
    const { Initial, Dynamic } = api.DebugConfigurationProviderTriggerKind;
    const wanted = dynamic ? Dynamic : Initial;
    const folder = (api.workspace.workspaceFolders || []).find(
      (each) => !folderUri || each.uri.toString() === folderUri,
    );
    const all = dynamic ? [] : [...(debuggerOf(type).initialConfigurations || [])];
    for (const { type: each, trigger, provider } of configurationProviders) {
      if (!sameType(each, type) || trigger !== wanted || !provider.provideDebugConfigurations) {
        continue;
      }
      all.push(...((await provider.provideDebugConfigurations(folder, never())) || []));
    }
    return all;
  }

  const registered = (list, entry) => {
    list.push(entry);
    return new Disposable(() => {
      const at = list.indexOf(entry);
      if (at >= 0) list.splice(at, 1);
    });
  };

  const debug = {
    get activeDebugSession() {
      return active && active.api;
    },
    activeDebugConsole: Object.freeze({
      append(value) {
        if (active) active.event('output', { category: 'console', output: String(value) });
      },
      appendLine(value) {
        this.append(`${value}\n`);
      },
    }),
    get breakpoints() {
      return breakpoints;
    },
    // What the person looks at in the debugger is the editor's.
    activeStackItem: undefined,
    onDidChangeActiveStackItem: events.stackItem.event,
    onDidStartDebugSession: events.started.event,
    onDidTerminateDebugSession: events.terminated.event,
    onDidChangeActiveDebugSession: events.activeChanged.event,
    onDidReceiveDebugSessionCustomEvent: events.custom.event,
    onDidChangeBreakpoints: events.breakpoints.event,

    registerDebugConfigurationProvider: (type, provider, trigger = 1) =>
      registered(configurationProviders, { type, provider, trigger }),
    registerDebugAdapterTrackerFactory: (type, factory) =>
      registered(trackerFactories, { type, factory }),
    registerDebugAdapterDescriptorFactory(type, factory) {
      const key = type.toLowerCase();
      if (!declared().some((each) => sameType(each.type, type))) {
        throw new Error(
          `a DebugAdapterDescriptorFactory can only be registered from the extension that defines the '${type}' debugger.`,
        );
      }
      if (factories.has(key)) {
        throw new Error(`a DebugAdapterDescriptorFactory can only be registered once per a type.`);
      }
      factories.set(key, factory);
      return new Disposable(() => factories.delete(key));
    },

    async startDebugging(folder, nameOrConfiguration, parentOrOptions) {
      const options =
        parentOrOptions && typeof parentOrOptions.customRequest === 'function'
          ? { parentSession: parentOrOptions }
          : parentOrOptions || {};
      const wanted =
        typeof nameOrConfiguration === 'string'
          ? named(nameOrConfiguration, folder)
          : [{ folder, configuration: nameOrConfiguration }];
      for (const each of wanted) {
        const answer = await asker.ask({
          kind: 'start_debugging',
          configuration: copy(each.configuration),
          folder: each.folder && each.folder.uri.toString(),
          parent: options.parentSession && options.parentSession.id,
          no_debug: !!options.noDebug,
        });
        if (answer && answer.kind === 'failed') throw new Error(answer.message);
        if (!answer || !answer.done) return false;
      }
      return true;
    },
    async stopDebugging(session) {
      const wanted = session ? [sessions.get(session.id)] : [...sessions.values()];
      await Promise.all(wanted.filter(Boolean).map((each) => each.stop()));
    },
    addBreakpoints(added) {
      const known = new Set(breakpoints.map((each) => each.id));
      const isNew = ({ id }) => !known.has(id) && known.add(id);
      change(added.map(withId).filter(isNew), []);
    },
    removeBreakpoints(removed) {
      const ids = new Set(removed.map((each) => each.id));
      change(
        [],
        breakpoints.filter((each) => ids.has(each.id)),
      );
    },
    asDebugSourceUri(source, session) {
      if (typeof source.sourceReference === 'number' && source.sourceReference > 0) {
        const query = session ? `session=${encodeURIComponent(session.id)}&` : '';
        return Uri.parse(
          `debug:${encodeURIComponent(source.path || '')}?${query}ref=${source.sourceReference}`,
        );
      }
      if (source.path) return Uri.file(source.path);
      throw new Error(
        "cannot create uri from DAP 'source' object; properties 'path' and 'sourceReference' are both missing.",
      );
    },
  };

  return {
    debug,
    requestTypes: ['start_debug_session', 'provide_debug_configurations'],
    handle(message) {
      if (message.type === 'start_debug_session') {
        return startSession(message).then((started) => ({
          type: 'debug_session',
          session: started,
        }));
      }
      if (message.type === 'provide_debug_configurations') {
        return provideConfigurations(message).then((configurations) => ({
          type: 'debug_configurations',
          configurations: copy(configurations),
        }));
      }
      return false;
    },
  };
};
