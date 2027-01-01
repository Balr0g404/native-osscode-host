'use strict';

// A debug adapter that "debugs" nothing: it says what it was told. Alone, it
// speaks over its input and output; the extension also runs it by itself.

class Adapter {
  constructor(send) {
    this.send = (message) => send({ seq: 0, ...message });
  }

  event(event, body) {
    this.send({ type: 'event', event, body });
  }

  handle(message) {
    if (message.type !== 'request') return;
    const { command, arguments: args = {} } = message;
    const answer = (body, error) =>
      this.send({
        type: 'response',
        request_seq: message.seq,
        command,
        success: !error,
        message: error,
        body,
      });
    switch (command) {
      case 'initialize':
        answer({ supportsConfigurationDoneRequest: true, supportsTerminateRequest: true });
        this.event('initialized');
        break;
      case 'launch':
      case 'attach':
        this.event('output', { category: 'stdout', output: JSON.stringify({ command, args }) });
        this.event('steps/launched', { program: args.program });
        answer();
        break;
      case 'setBreakpoints':
        answer({
          breakpoints: (args.breakpoints || []).map(({ line }) => ({ verified: true, line })),
        });
        break;
      case 'configurationDone':
        answer();
        this.event('stopped', { reason: 'entry', threadId: 1 });
        break;
      case 'steps/echo':
        if (args.fail) answer(undefined, 'asked to fail');
        else answer({ echo: args });
        break;
      case 'terminate':
        answer();
        this.event('terminated');
        break;
      case 'disconnect':
        answer();
        this.over();
        break;
      default:
        answer();
    }
  }

  over() {}
}

function serve(input, output, over) {
  const adapter = new Adapter((message) => {
    const body = JSON.stringify(message);
    output.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
  });
  adapter.over = over;
  let buffer = Buffer.alloc(0);
  input.on('data', (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    for (;;) {
      const end = buffer.indexOf('\r\n\r\n');
      if (end < 0) return;
      const length = Number(/Content-Length: (\d+)/.exec(buffer.toString('latin1', 0, end))[1]);
      if (buffer.length < end + 4 + length) return;
      const body = buffer.toString('utf8', end + 4, end + 4 + length);
      buffer = buffer.subarray(end + 4 + length);
      adapter.handle(JSON.parse(body));
    }
  });
}

module.exports = { Adapter, serve };

if (process.argv[2] === '--stdio') {
  serve(process.stdin, process.stdout, () => process.exit(0));
}
