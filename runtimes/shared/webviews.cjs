'use strict';

// Webviews: panels and views an extension draws in HTML
// (`extHostWebview.ts`, `extHostWebviewPanels.ts` and `extHostWebviewView.ts`
// in src/vs/workbench/api/common). The editor shows the document and carries
// the messages; `native-osscode-webview` serves it.

const nodePath = require('path');
const { Disposable, EventEmitter, Uri } = require('./workspace.cjs').classes;

// A line of the protocol is at most 1 MiB: texts go in parts. A character is
// up to six bytes of JSON.
const PART = 128 * 1024;
const NEVER_CANCELLED = Object.freeze({
  isCancellationRequested: false,
  onCancellationRequested: new EventEmitter().event,
});

// As VS Code's: extensions write it in policies, and compare it. The server
// replaces it with its own address.
const RESOURCE_HOST = 'vscode-resource.vscode-cdn.net';
const CSP_SOURCE = "'self' https://*.vscode-cdn.net";

function asWebviewUri(uri) {
  if (uri.scheme === 'http' || uri.scheme === 'https') return uri;
  const authority = (uri.authority || '').replace(
    /[^a-zA-Z0-9]/g,
    (char) => `-${char.charCodeAt(0).toString(16).padStart(4, '0')}`,
  );
  return Uri.from({
    scheme: 'https',
    authority: `${uri.scheme}+${authority}.${RESOURCE_HOST}`,
    path: uri.path,
    query: uri.query,
    fragment: uri.fragment,
  });
}

// Bytes do not go in JSON: `page.html` of native-osscode-webview does the same.
const BYTES = '$osscode.bytes';
function encode(key, value) {
  const own = this[key];
  const view = ArrayBuffer.isView(own);
  if (!view && Object.prototype.toString.call(own) !== '[object ArrayBuffer]') return value;
  const bytes = view ? Buffer.from(own.buffer, own.byteOffset, own.byteLength) : Buffer.from(own);
  const as = !view ? 'ArrayBuffer' : Buffer.isBuffer(own) ? 'Uint8Array' : own.constructor.name;
  return { [BYTES]: bytes.toString('base64'), as };
}
function decode(key, value) {
  if (!value || typeof value !== 'object' || typeof value[BYTES] !== 'string') return value;
  const bytes = Uint8Array.from(Buffer.from(value[BYTES], 'base64'));
  const kind = globalThis[value.as];
  return value.as === 'ArrayBuffer' || !kind || !kind.BYTES_PER_ELEMENT
    ? bytes.buffer
    : new kind(bytes.buffer);
}

module.exports = function createWebviews(send, api, { extensionDir }) {
  const open = new Map(); // by key: the panels and views there are
  const providers = new Map(); // by view: { provider }
  const resolving = new Map(); // by view: the promise of the one it is given
  let nextKey = 1;

  function sendText(key, what, text) {
    let start = 0;
    do {
      let end = Math.min(start + PART, text.length);
      // Not between the two halves of a character.
      const code = text.charCodeAt(end - 1);
      if (end < text.length && code >= 0xd800 && code <= 0xdbff) end -= 1;
      const last = end === text.length;
      send({ type: 'webview_text', key, what, text: text.slice(start, end), last });
      start = end;
    } while (start < text.length);
  }

  const roots = (options) => {
    const given =
      options.localResourceRoots ||
      (api.workspace.workspaceFolders || [])
        .map((folder) => folder.uri)
        .concat(Uri.file(nodePath.resolve(extensionDir)));
    return given.filter((uri) => uri.scheme === 'file').map((uri) => uri.fsPath);
  };

  // What a panel and a view have in common. `about` gives their own part of
  // what the editor is told.
  function createWebview(initial, about) {
    const key = String(nextKey++);
    const received = new EventEmitter();
    const disposed = new EventEmitter();
    let options = initial || {};
    let html = '';
    let gone = false;
    let timer;
    const stale = { about: true, html: false };

    const check = () => {
      if (gone) throw new Error('Webview is disposed');
    };
    // What changed goes before what follows it.
    const flush = () => {
      clearTimeout(timer);
      timer = undefined;
      if (gone) return;
      if (stale.about) {
        const commands = options.enableCommandUris;
        send({
          type: 'set_webview',
          key,
          webview: {
            ...about(),
            scripts: !!options.enableScripts,
            // As in VS Code: with the scripts, unless it is said.
            forms: !!(options.enableForms ?? options.enableScripts),
            command_uris: Array.isArray(commands) ? commands.map(String) : undefined,
            all_command_uris: commands === true,
            roots: roots(options),
          },
        });
      }
      if (stale.html) sendText(key, 'html', html);
      stale.about = false;
      stale.html = false;
    };
    const changed = (what) => {
      stale[what] = true;
      if (!timer) timer = setTimeout(flush, 0);
    };
    changed('about');

    const webview = {
      get html() {
        check();
        return html;
      },
      set html(value) {
        check();
        if (html === String(value)) return;
        html = String(value);
        changed('html');
      },
      get options() {
        check();
        return options;
      },
      set options(value) {
        check();
        options = value || {};
        changed('about');
      },
      cspSource: CSP_SOURCE,
      asWebviewUri,
      async postMessage(message) {
        if (gone) return false;
        const text = JSON.stringify(message, encode);
        flush();
        sendText(key, 'message', text === undefined ? 'null' : text);
        return true;
      },
      onDidReceiveMessage: received.event,
    };
    const control = {
      key,
      webview,
      check,
      flush,
      changed: () => changed('about'),
      disposed,
      // `told`: the editor knows.
      dispose(told) {
        if (gone) return;
        clearTimeout(timer);
        gone = true;
        open.delete(key);
        disposed.fire(undefined);
        if (!told) send({ type: 'set_webview', key });
      },
      receive: (message) => received.fire(JSON.parse(message, decode)),
      stateChanged() {},
    };
    open.set(key, control);
    return control;
  }

  // An object whose `fields` tell the editor when they change.
  function withFields(target, control, fields) {
    for (const [name, initial] of Object.entries(fields)) {
      let current = initial;
      Object.defineProperty(target, name, {
        enumerable: true,
        get() {
          control.check();
          return current;
        },
        set(value) {
          control.check();
          if (current === value) return;
          current = value;
          control.changed();
        },
      });
    }
    return target;
  }

  function createWebviewPanel(viewType, title, showOptions, options) {
    const state = { visible: true, active: true };
    const stateChanged = new EventEmitter();
    const column =
      showOptions && typeof showOptions === 'object' ? showOptions.viewColumn : showOptions;
    const control = createWebview(options, () => ({
      view_type: String(viewType),
      title: String(panel.title),
    }));
    const panel = withFields(
      {
        viewType: String(viewType),
        options: options || {},
        get webview() {
          control.check();
          return control.webview;
        },
        get viewColumn() {
          control.check();
          // Negative: beside, or the active one. Not known yet.
          return typeof column === 'number' && column > 0 ? column : undefined;
        },
        get visible() {
          control.check();
          return state.visible;
        },
        get active() {
          control.check();
          return state.active;
        },
        onDidChangeViewState: stateChanged.event,
        onDidDispose: control.disposed.event,
        reveal(_column, preserveFocus) {
          control.check();
          control.flush();
          send({ type: 'reveal_webview', key: control.key, preserve_focus: !!preserveFocus });
        },
        dispose: () => control.dispose(),
      },
      control,
      { title: title === undefined ? '' : title, iconPath: undefined },
    );
    control.stateChanged = ({ visible, active }) => {
      if (state.visible === visible && state.active === active) return;
      Object.assign(state, { visible, active });
      stateChanged.fire({ webviewPanel: panel });
    };
    return panel;
  }

  async function resolveView(id) {
    const entry = providers.get(id);
    if (!entry) throw new Error(`No view provider found for '${id}'`);
    let visible = true;
    const visibility = new EventEmitter();
    const control = createWebview({}, () => ({
      view_type: id,
      title: view.title === undefined ? '' : String(view.title),
      view: id,
    }));
    const view = withFields(
      {
        viewType: id,
        webview: control.webview,
        get visible() {
          return visible;
        },
        onDidChangeVisibility: visibility.event,
        onDidDispose: control.disposed.event,
        show(preserveFocus) {
          control.check();
          control.flush();
          send({ type: 'reveal_webview', key: control.key, preserve_focus: !!preserveFocus });
        },
      },
      control,
      { title: undefined, description: undefined, badge: undefined },
    );
    control.view = id;
    control.stateChanged = (now) => {
      if (visible === now.visible) return;
      visible = now.visible;
      visibility.fire(undefined);
    };
    try {
      await entry.provider.resolveWebviewView(view, { state: undefined }, NEVER_CANCELLED);
    } catch (error) {
      control.dispose();
      throw error;
    }
    control.flush();
    return control;
  }

  // The view as it is, or made by its provider.
  function viewOf(id) {
    const known = [...open.values()].find((control) => control.view === id);
    if (resolving.has(id)) return resolving.get(id);
    if (known) return Promise.resolve(known);
    const promise = resolveView(id).finally(() => resolving.delete(id));
    resolving.set(id, promise);
    return promise;
  }

  const reveal = (control) =>
    send({ type: 'reveal_webview', key: control.key, preserve_focus: false });

  return {
    window: {
      createWebviewPanel,
      registerWebviewViewProvider(id, provider) {
        if (providers.has(id)) {
          throw new Error(`View provider for '${id}' already registered`);
        }
        providers.set(id, { provider });
        return new Disposable(() => providers.delete(id));
      },
    },
    // `<view>.focus`, a command VS Code makes for each view.
    focus(command) {
      const id = command.endsWith('.focus') ? command.slice(0, -'.focus'.length) : undefined;
      return providers.has(id) ? viewOf(id).then(reveal) : undefined;
    },
    requestTypes: ['resolve_webview_view'],
    // `true` for a notification, a promise of the response for a request.
    handle(message) {
      const control = open.get(message.key);
      switch (message.type) {
        case 'webview_message':
          if (control) control.receive(message.message);
          return true;
        case 'webview_state':
          if (control) control.stateChanged(message);
          return true;
        case 'close_webview':
          if (control) control.dispose();
          return true;
        case 'resolve_webview_view':
          return viewOf(message.view).then((view) => {
            reveal(view);
            return { type: 'command_executed' };
          });
        default:
          return false;
      }
    },
  };
};
