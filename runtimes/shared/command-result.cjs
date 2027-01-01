'use strict';

// What a command returned, as it goes back to the editor (a language client's
// `workspace/executeCommand`): JSON data only, and not too long. A function,
// a cycle or a huge value is dropped, not an error: the command did run.
const MAX_COMMAND_RESULT_BYTES = 256 * 1024;

function commandResult(value) {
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
}

// The arguments of a command that comes from the editor or from another
// extension, where a `Uri` is data again (`revive` in
// src/vs/base/common/marshalling.ts): `$mid` is 1 for a Uri.
function reviveArguments(value, Uri, depth = 0) {
  if (!value || typeof value !== 'object' || depth > 200) return value;
  if (value.$mid === 1 && typeof value.scheme === 'string') return Uri.from(value);
  for (const key of Object.keys(value)) value[key] = reviveArguments(value[key], Uri, depth + 1);
  return value;
}

module.exports = { commandResult, reviveArguments };
