# Neovim

```lua
require('osscode').setup({
  server = '/path/to/native-osscode-lsp',
  runtime = '/path/to/native-osscode-host/runtimes/node/host.js',
  extensions_dir = vim.fn.expand('~/.local/share/osscode/extensions'),
  filetypes = { 'typescript', 'php', 'vue' }, -- default: every file
})
```

Add this folder to `runtimepath`. Language features come through Neovim's LSP
client. The plugin answers `osscode/ask` with `vim.ui.input`, `vim.ui.select`
and the registers, so a picker plugin that replaces those is used too, and
adds `:OsscodeCommands`, a picker over the extensions' commands.

What extensions draw over the text (highlighted words, text at the end of a
line) is shown with extmarks: colors, bold, italic, underlines, the text before
and after a range, and a sign on the lines that have an icon. Borders, margins
and images are not.

Extensions read where the cursor and the selection are, and can move them: a
block is a selection on each line, and since Neovim has one cursor, only the
first of the selections an extension makes is shown.

`:OsscodeViews` lists the panels extensions fill (bookmarks, `TODO`s...) and
opens one on the left: `<CR>` expands an item or runs its command, `x` checks
it, `m` opens its menu and `M` the panel's, `K` shows its tooltip, `q` closes
the panel. Icons are not drawn.

Webviews (the pages extensions draw) open in the browser, as do the views that
are webviews when `:OsscodeViews` opens them.

Tests that extensions find have a code lens that runs them: turn on
`vim.lsp.codelens` (`:h lsp-codelens`). Failures are diagnostics.

With [nvim-dap](https://github.com/mfussenegger/nvim-dap), the debuggers of
extensions are its adapters: `:DapContinue` runs what `.vscode/launch.json`
says, or the file you are in when its language has a debugger. Breakpoints,
stepping and variables are nvim-dap's. An adapter you configured yourself is
kept.

`require('osscode.status').text()` is what extensions put in the status bar, for
a status line, and `:OsscodeStatus` runs the command of an item. Their progress
is in `vim.lsp.status()`.

`./test.sh` starts Neovim headless against a real server and a fixture
extension (needs Neovim 0.10 or later).
