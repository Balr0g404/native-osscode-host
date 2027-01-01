// The script of both webviews: says what it sees, and answers.
const vscode = acquireVsCodeApi();
const before = vscode.getState() || { loads: 0 };
vscode.setState({ loads: before.loads + 1 });

window.addEventListener('message', ({ data }) => {
  document.querySelector('#said').textContent = JSON.stringify(data);
  if (data.ask === 'bytes') {
    vscode.postMessage({ bytes: new Uint8Array([...data.bytes].reverse()) });
  } else {
    vscode.postMessage({ heard: data });
  }
});

vscode.postMessage({
  ready: true,
  loads: before.loads + 1,
  spacing: getComputedStyle(document.querySelector('#drawn')).letterSpacing,
  image: document.querySelector('img').naturalWidth > 0,
  theme: document.body.className,
  alone: window.parent === window,
});
