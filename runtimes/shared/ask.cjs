'use strict';

// Questions the extension asks the person or the desktop (quick picks,
// dialogs, showing a document, opening a link): sent as `ask`, answered by
// the editor with `ask_answer` for the same id, possibly much later — the
// extension keeps running meanwhile. Shared by `window` and `env`.

module.exports = function createAsker(send) {
  let nextId = 1;
  const pending = new Map();

  return {
    // Resolves with the wire answer (`{ kind: 'choices', indices }`...).
    ask(ask) {
      const ask_id = nextId++;
      return new Promise((resolve) => {
        pending.set(ask_id, resolve);
        send({ type: 'ask', ask_id, ask });
      });
    },

    handle(message) {
      if (message.type !== 'ask_answer') {
        return false;
      }
      const resolve = pending.get(message.ask_id);
      pending.delete(message.ask_id);
      if (resolve) {
        resolve(message.answer);
      }
      return true;
    },
  };
};
