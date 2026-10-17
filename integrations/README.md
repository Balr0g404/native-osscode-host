# Editors

The host serves any editor through `native-osscode-lsp` and the protocol in
[docs/EDITOR-PROTOCOL.md](../docs/EDITOR-PROTOCOL.md). One proof of concept per
kind of editor, each with a headless test that starts a real server and a
fixture extension:

| Editor | Technology | How the questions are answered | Test |
| --- | --- | --- | --- |
| [Neovim](neovim) | C and Lua | a Lua plugin (`osscode/ask` handler over `vim.ui`) | `neovim/test.sh` |
| [Emacs](emacs) | Emacs Lisp | `osscode.el` on top of eglot | `emacs/test.sh` |
| [Kate](kate) | C++ and Qt | [`osscode-lsp-proxy`](proxy): Kate has no hook for a custom request | `proxy/test.sh` (Kate itself is started by hand) |

Each needs a built `native-osscode-lsp` (`cargo build -p native-osscode-lsp`);
the scripts find it through `cargo metadata`.
