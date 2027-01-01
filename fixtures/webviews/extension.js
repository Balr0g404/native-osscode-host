'use strict';

// A panel and a view drawn in HTML, as extensions write them.

const vscode = require('vscode');

const plain = (value) =>
  JSON.parse(JSON.stringify(value, (_, v) => (v instanceof Uint8Array ? [...v] : v)));

exports.activate = (context) => {
  const media = (webview, name) =>
    webview.asWebviewUri(vscode.Uri.joinPath(context.extensionUri, 'media', name));
  const document = (webview, title) => `<!DOCTYPE html>
<html lang="en">
<head>
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${webview.cspSource}; style-src ${webview.cspSource}; script-src 'nonce-abc';">
  <link rel="stylesheet" href="${media(webview, 'page.css')}">
  <title>${title}</title>
</head>
<body class="own">
  <h1 id="drawn">${title}</h1>
  <img src="${media(webview, 'icon.svg')}" width="16">
  <p id="said"></p>
  <a id="command" href="command:webviews.followed?${encodeURIComponent('["a link"]')}">command</a>
  <a id="away" href="https://example.com/">away</a>
  <script nonce="abc" src="${media(webview, 'page.js')}"></script>
</body>
</html>`;

  const received = [];
  let panel;
  let view;
  const states = [];

  const runs = {
    received: () => received.splice(0),
    states: () => states,
    open() {
      panel = vscode.window.createWebviewPanel('demo', 'First', vscode.ViewColumn.Beside, {
        enableScripts: true,
        enableCommandUris: ['webviews.followed'],
        localResourceRoots: [vscode.Uri.joinPath(context.extensionUri, 'media')],
      });
      panel.webview.onDidReceiveMessage((message) => received.push(plain(message)));
      panel.onDidChangeViewState(() => states.push([panel.visible, panel.active]));
      panel.onDidDispose(() => states.push('disposed'));
      panel.webview.html = document(panel.webview, 'A panel');
      panel.title = 'Demo';
      // Sent at once: the document gets it when it is there.
      panel.webview.postMessage({ hello: 'é' });
      return [panel.viewColumn === undefined, panel.webview.cspSource.includes("'self'")];
    },
    bytes: () => panel.webview.postMessage({ ask: 'bytes', bytes: new Uint8Array([1, 2, 255]) }),
    // Longer than a line of the protocol, with a character cut in two.
    long() {
      panel.webview.html = `<p>${'x'.repeat(128 * 1024 - 4)}😀${'é'.repeat(900000)}</p>`;
    },
    reveal: () => panel.reveal(undefined, true),
    close: () => panel.dispose(),
    closed() {
      try {
        return panel.webview.html;
      } catch (error) {
        return error.message;
      }
    },
    say: () => view && view.webview.postMessage({ view: true }),
  };

  context.subscriptions.push(
    vscode.commands.registerCommand('webviews.run', (what) => runs[what]()),
    vscode.commands.registerCommand('webviews.followed', (what) => {
      received.push({ followed: what });
    }),
    vscode.window.registerWebviewViewProvider('webviews.view', {
      resolveWebviewView(resolved) {
        view = resolved;
        view.title = 'Drawn';
        view.webview.options = { enableScripts: true };
        view.webview.html = document(view.webview, 'A view');
        view.webview.onDidReceiveMessage((message) => received.push(plain(message)));
        view.onDidDispose(() => (view = undefined));
      },
    }),
  );
};
