'use strict';

// What a command returned, as it goes back to the editor (a language client's
// `workspace/executeCommand`): JSON data only, and not too long. A function,
// a cycle or a huge value is dropped, not an error: the command did run.
const MAX_COMMAND_RESULT_BYTES = 256 * 1024;

module.exports = function commandResult(value) {
  if (
    value === undefined ||
    value === null ||
    typeof value === 'function' ||
    typeof value === 'symbol'
  )
    return undefined;
  try {
    const text = JSON.stringify(value);
    if (text === undefined || text.length > MAX_COMMAND_RESULT_BYTES) return undefined;
    return JSON.parse(text);
  } catch {
    return undefined;
  }
};
