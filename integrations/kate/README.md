# Kate (C++, Qt)

Kate's own LSP client plugin gives the language features. Kate has no hook for a
custom request, so the questions extensions ask go through
[`osscode-lsp-proxy`](../proxy), which Kate starts in place of the server.

1. `cargo build --release -p native-osscode-lsp`.
2. Fill in `settings.json.in` (`@PROXY@`, `@LSP@`, `@RUNTIME@`, `@EXTENSIONS@`)
   and save it as `~/.config/kate/lspclient/settings.json`:

   ```sh
   sed -e "s|@PROXY@|$PWD/integrations/proxy/osscode-lsp-proxy|" \
       -e "s|@LSP@|$PWD/target/release/native-osscode-lsp|" \
       -e "s|@RUNTIME@|$PWD/runtimes/node/host.js|" \
       -e "s|@EXTENSIONS@|$HOME/.local/share/osscode/extensions|" \
       integrations/kate/settings.json.in > ~/.config/kate/lspclient/settings.json
   ```
3. In Kate, enable the **LSP Client** plugin (Settings, Configure Kate,
   Plugins) and open a file of one of the listed modes.
4. Kate asks before it runs a server command it has not seen: allow it. (It
   keeps the answer in `katerc`, under `[lspclient]`, `AllowedServerCommandLines`.)

The proxy shows the questions as `zenity` dialogs. What needs Kate itself
(saving under another name, workspace folders, a document's language, Kate's
own commands) is dismissed.

## What was checked

Kate 25.12 on Wayland starts the proxy and the server for a file, with an
isolated configuration (`XDG_CONFIG_HOME`) containing this `settings.json`, the
plugin enabled and the command line allowed. The questions themselves are
checked by `../proxy/test.sh` against the real server, with a client that knows
nothing of `osscode/ask`; Kate shows no command palette for extension commands,
so a question cannot be raised from Kate's side without an extension that asks
on its own.
