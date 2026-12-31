'use strict';

// The runtime talks to the host in JSON lines on stdout. An extension that
// prints (`console.log`, `process.stdout.write`) would write into that
// channel and corrupt it, so the channel is taken first and what extensions
// print goes to stderr, where the host reads it as the runtime's log.
// Returns the function that writes a protocol line.
module.exports = function protectProtocolChannel() {
  const writeProtocol = process.stdout.write.bind(process.stdout);
  process.stdout.write = (chunk, encoding, callback) =>
    process.stderr.write(chunk, encoding, callback);
  // Deno's console does not go through `process.stdout`.
  for (const name of ['log', 'info', 'debug']) {
    console[name] = (...args) => console.error(...args);
  }
  keepChildrenOffTheChannel();
  return (line) => writeProtocol(line);
};

// A child process that inherits the extension's stdout would write straight
// into the protocol pipe, past the patch above. Where an extension asks a
// child to inherit (or to share fd 1), the child gets stderr instead.
function keepChildrenOffTheChannel() {
  let childProcess;
  try {
    childProcess = require('child_process');
  } catch {
    return;
  }
  const quiet = (stdio) => {
    if (stdio === 'inherit') return [0, 2, 2];
    if (Array.isArray(stdio)) {
      const copy = stdio.slice();
      if (copy[1] === 'inherit' || copy[1] === 1 || copy[1] === process.stdout) copy[1] = 2;
      return copy;
    }
    return stdio;
  };
  const wrap = (name, defaults) => {
    const original = childProcess[name];
    if (typeof original !== 'function') return;
    childProcess[name] = function (...args) {
      // The options are the last plain object among the arguments.
      let at = -1;
      for (let i = args.length - 1; i >= 1; i--) {
        if (args[i] && typeof args[i] === 'object' && !Array.isArray(args[i])) {
          at = i;
          break;
        }
      }
      if (at >= 0) {
        const options = { ...args[at] };
        if (options.stdio !== undefined) options.stdio = quiet(options.stdio);
        else if (defaults && !options.silent) options.stdio = defaults;
        args[at] = options;
      } else if (defaults) {
        // fork(module[, args]) with no options at all.
        const position = Array.isArray(args[1]) ? 2 : 1;
        args.splice(position, 0, { stdio: defaults });
      }
      return original.apply(this, args);
    };
  };
  wrap('spawn');
  wrap('spawnSync');
  wrap('execFileSync');
  wrap('execSync');
  wrap('fork', [0, 2, 2, 'ipc']);
}
