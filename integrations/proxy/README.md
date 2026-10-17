# osscode-lsp-proxy

For an editor that speaks plain LSP and has no plugin mechanism (Kate, Helix,
Sublime Text, Zed...): the editor starts this instead of `native-osscode-lsp`,

```
osscode-lsp-proxy -- native-osscode-lsp --runtime .../host.js --extensions-dir ...
```

and gets the extensions' questions (input boxes, lists, messages with buttons,
file dialogs, the clipboard) as desktop dialogs. Python 3 and `zenity`.

It relays LSP unchanged, adds the opt-in for `osscode/ask` to `initialize`, and
answers the server's `osscode/ask` requests itself (see
[the protocol](../../docs/EDITOR-PROTOCOL.md)). `--dialogs script` answers from
`$OSSCODE_PROXY_SCRIPT` instead, for tests: `./test.sh`.
