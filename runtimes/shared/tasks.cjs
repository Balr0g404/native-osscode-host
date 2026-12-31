'use strict';

const { killGroup, trackGroup } = require('./process-groups.cjs');

// `vscode.tasks`: task providers, `fetchTasks`, and `executeTask` for real.
// A shell or process execution is run as a child process of the runtime (an
// extension could spawn one itself), its output goes to an output channel
// named after the task, and the start and end events fire. A custom
// execution runs its `Pseudoterminal`. There is no terminal panel: the
// output channel is where the output goes.

const childProcess = require('child_process');
const { Disposable, EventEmitter } = require('./workspace.cjs').classes;
const { ShellExecution, ProcessExecution, CustomExecution } = require('./classes.cjs');

const MAX_RUNNING = 16;
const MAX_FETCHED = 10000;
const KILL_AFTER_MS = 3000;
const NEVER = Object.freeze({
  isCancellationRequested: false,
  onCancellationRequested: new EventEmitter().event,
});

// The shell a ShellExecution runs in when it names none: sh, or on Windows
// the system's command interpreter (ComSpec, cmd.exe), as VS Code falls back
// to.
const WINDOWS = process.platform === 'win32';
const DEFAULT_SHELL = WINDOWS ? process.env.ComSpec || 'cmd.exe' : '/bin/sh';
const isCmd = (shell) => /(^|[\\/])cmd(\.exe)?$/i.test(shell);

// Quotes one shell argument the way its `ShellQuoting` asks (strings are
// quoted the "strong" way: nothing in them is interpreted).
function quoteArgument(argument, cmd) {
  const value = typeof argument === 'string' ? argument : String(argument.value);
  const quoting = typeof argument === 'string' ? 2 : argument.quoting;
  if (cmd) {
    // cmd.exe: `^` escapes, double quotes are the only quotes it knows, and
    // a quoted built-in (`"echo"`) is not found: quoted only when needed.
    if (/^[A-Za-z0-9_\-.,:/\\@+=]+$/.test(value)) return value;
    if (quoting === 1) return value.replace(/([&|<>^()%!"\s])/g, '^$1');
    return `"${value.replace(/"/g, '""')}"`;
  }
  if (quoting === 1) return value.replace(/([^A-Za-z0-9_\-.,:/@%+=])/g, '\\$1');
  if (quoting === 3) return `"${value.replace(/(["\\$`])/g, '\\$1')}"`;
  return `'${value.replace(/'/g, "'\\''")}'`;
}

module.exports = function createTasks({ send, workspace }) {
  const providers = new Map(); // type -> Set of providers
  const running = new Map(); // execution -> { kill }
  const started = new EventEmitter();
  const ended = new EventEmitter();
  const processStarted = new EventEmitter();
  const processEnded = new EventEmitter();

  const cwdOf = (task, options) => {
    if (options && options.cwd) return options.cwd;
    if (task.scope && task.scope.uri) return task.scope.uri.fsPath;
    const folders = workspace.workspaceFolders;
    return folders ? folders[0].uri.fsPath : process.cwd();
  };

  async function fetchTasks(filter) {
    const found = [];
    for (const [type, set] of providers) {
      if (filter && filter.type && filter.type !== type) continue;
      for (const provider of set) {
        try {
          const tasks = await provider.provideTasks(NEVER);
          if (Array.isArray(tasks)) found.push(...tasks);
        } catch (error) {
          process.stderr.write(
            `task provider '${type}' failed: ${error && error.message ? error.message : error}\n`,
          );
        }
        if (found.length >= MAX_FETCHED) return found.slice(0, MAX_FETCHED);
      }
    }
    return found;
  }

  function spawnFor(task, execution) {
    const options = execution.options || {};
    const spawnOptions = {
      cwd: cwdOf(task, options),
      env: { ...process.env, ...(options.env || {}) },
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: process.platform !== 'win32',
    };
    if (execution instanceof ProcessExecution) {
      return childProcess.spawn(
        execution.process,
        (execution.args || []).map(String),
        spawnOptions,
      );
    }
    const shell = options.executable || DEFAULT_SHELL;
    const cmd = isCmd(shell);
    const quote = (argument) => quoteArgument(argument, cmd);
    const line =
      execution.commandLine !== undefined
        ? execution.commandLine
        : [quote(execution.command), ...(execution.args || []).map(quote)].join(' ');
    if (cmd && !options.shellArgs) {
      // As Node does for `shell: true`: cmd reads the line verbatim, its
      // quotes included, so it is passed without Windows argument quoting.
      return childProcess.spawn(shell, ['/d', '/s', '/c', `"${line}"`], {
        ...spawnOptions,
        windowsVerbatimArguments: true,
      });
    }
    return childProcess.spawn(shell, [...(options.shellArgs || ['-c']), line], spawnOptions);
  }

  function executeTask(task) {
    if (running.size >= MAX_RUNNING) {
      return Promise.reject(new Error(`too many tasks are running (${MAX_RUNNING})`));
    }
    const execution = {
      task,
      terminate: () => running.get(execution) && running.get(execution).kill(),
    };
    const channel = `Task - ${task.name}`;
    const write = (text) => send({ type: 'append_output', channel, text: String(text) });
    const finish = (exitCode) => {
      if (!running.delete(execution)) return;
      processEnded.fire({ execution, exitCode });
      ended.fire({ execution });
    };
    const body = task.execution;
    started.fire({ execution });
    if (body instanceof ShellExecution || body instanceof ProcessExecution) {
      let child;
      try {
        child = spawnFor(task, body);
        trackGroup(child);
      } catch (error) {
        write(`${error.message}\n`);
        running.set(execution, { kill() {} });
        setImmediate(() => finish(undefined));
        return Promise.resolve(execution);
      }
      let killTimer;
      running.set(execution, {
        kill() {
          killGroup(child, 'SIGTERM');
          killTimer = setTimeout(() => killGroup(child, 'SIGKILL'), KILL_AFTER_MS);
          killTimer.unref();
        },
      });
      child.stdout.on('data', write);
      child.stderr.on('data', write);
      child.on('spawn', () => processStarted.fire({ execution, processId: child.pid }));
      child.on('error', (error) => {
        write(`${error.message}\n`);
        finish(undefined);
      });
      child.on('close', (code) => {
        clearTimeout(killTimer);
        finish(code === null ? undefined : code);
      });
    } else if (body instanceof CustomExecution) {
      let terminal;
      running.set(execution, { kill: () => terminal && terminal.close && terminal.close() });
      Promise.resolve(body.callback(task.definition))
        .then((pty) => {
          terminal = pty;
          if (pty.onDidWrite) pty.onDidWrite(write);
          if (pty.onDidClose) pty.onDidClose((code) => finish(code));
          pty.open(undefined);
        })
        .catch((error) => {
          write(`${error && error.message ? error.message : error}\n`);
          finish(undefined);
        });
    } else {
      running.set(execution, { kill() {} });
      setImmediate(() => finish(undefined));
    }
    return Promise.resolve(execution);
  }

  return {
    registerTaskProvider(type, provider) {
      if (!providers.has(type)) providers.set(type, new Set());
      providers.get(type).add(provider);
      return new Disposable(() => providers.get(type) && providers.get(type).delete(provider));
    },
    fetchTasks,
    executeTask,
    get taskExecutions() {
      return [...running.keys()];
    },
    onDidStartTask: started.event,
    onDidEndTask: ended.event,
    onDidStartTaskProcess: processStarted.event,
    onDidEndTaskProcess: processEnded.event,
  };
};
