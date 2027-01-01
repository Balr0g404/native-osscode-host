
globalThis.acquireVsCodeApi = (function () {
  const host = window.parent.osscode;
  let acquired = false;
  let state = {{state}} ?? undefined;
  return () => {
    if (acquired) {
      throw new Error('An instance of the VS Code API has already been acquired');
    }
    acquired = true;
    return Object.freeze({
      postMessage(message) {
        host.post(message);
      },
      setState(newState) {
        state = newState;
        host.save(newState);
        return newState;
      },
      getState() {
        return state;
      },
    });
  };
})();
window.parent = window;
window.top = window;
window.frameElement = null;
