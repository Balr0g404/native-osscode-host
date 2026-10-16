'use strict';

// `vscode.l10n`. The host speaks English only, so `t` returns the message
// itself with its placeholders filled, which is what VS Code does when no
// translation bundle applies; `bundle` and `uri` are `undefined`, as they are
// then.

function format(message, args) {
  const text = String(message);
  if (args === undefined || args === null) return text;
  const values = Array.isArray(args) ? args : [args];
  const named = !Array.isArray(args) && typeof args === 'object' ? args : null;
  return text.replace(/\{([^{}]+)\}/g, (whole, key) => {
    const value = named ? named[key] : /^\d+$/.test(key) ? values[Number(key)] : undefined;
    return value === undefined ? whole : String(value);
  });
}

module.exports = function createL10n() {
  return {
    // t(message, ...args) | t(message, record) | t({ message, args, comment })
    t(first, ...rest) {
      if (first && typeof first === 'object') {
        return format(first.message, first.args);
      }
      if (rest.length === 1 && rest[0] && typeof rest[0] === 'object' && !Array.isArray(rest[0])) {
        return format(first, rest[0]);
      }
      return format(first, rest);
    },
    bundle: undefined,
    uri: undefined,
  };
};
