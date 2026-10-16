'use strict';

// The runtime talks to the host in JSON lines on stdout. An extension that
// prints (`console.log`, `process.stdout.write`) would write into that
// channel and corrupt it, so the channel is taken first and what extensions
// print goes to stderr, where the host reads it as the runtime's log.
// Returns the function that writes a protocol line.
module.exports = function protectProtocolChannel() {
  const writeProtocol = process.stdout.write.bind(process.stdout);
  process.stdout.write = (chunk, encoding, callback) => process.stderr.write(chunk, encoding, callback);
  // Deno's console does not go through `process.stdout`.
  for (const name of ['log', 'info', 'debug']) {
    console[name] = (...args) => console.error(...args);
  }
  return (line) => writeProtocol(line);
};
