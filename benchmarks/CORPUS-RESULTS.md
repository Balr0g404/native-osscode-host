# Corpus run

54 popular extensions (benchmarks/corpus.txt) from Open VSX, run on Linux x86_64 with Node v24.13.0. Regenerate with `script/fetch-corpus.py` then `cargo run --release -p native-osscode-benchmarks --bin corpus -- ~/.cache/native-osscode-corpus`. 2027-01-01.

Two extensions do not start, neither for want of a `vscode` API:

- `foxundermoon.shell-format` 7.2.8: its package lacks the `one_ini_bg.wasm` it reads;
- `ziglang.vscode-zig` 0.7.1: it reads a libsodium constant that is not set at that point (`invalid public key given`), and its own clean-up hides that error behind the one below.

| extension | status | API | blockers | start | ms | cmds | errors | MB |
|---|---|---|---|---|---|---|---|---|
| aaron-bond.better-comments | Partial | 10/10 | 0 | ok (onStartupFinished) | 42 | 0 | 0 | 60 |
| alefragnani.Bookmarks | Partial | 36/38 | 0 | ok (onStartupFinished) | 60 | 35 | 0 | 56 |
| bierner.markdown-mermaid | Partial | 3/3 | 2 | ok (forced) | 42 | 0 | 0 | 52 |
| bmewburn.vscode-intelephense-client | Partial | 138/138 | 0 | ok (forced) | 66 | 3 | 0 | 78 |
| bradlc.vscode-tailwindcss | Partial | 135/136 | 0 | ok (onStartupFinished) | 58 | 2 | 0 | 56 |
| Catppuccin.catppuccin-vsc | Partial | 13/13 | 0 | ok (onStartupFinished) | 42 | 0 | 0 | 53 |
| Catppuccin.catppuccin-vsc-icons | Partial | 9/9 | 0 | ok (onStartupFinished) | 106 | 1 | 0 | 69 |
| charliermarsh.ruff | Partial | 95/95 | 0 | ok (forced) | 64 | 11 | 0 | 62 |
| christian-kohler.path-intellisense | Partial | 13/13 | 0 | ok (*) | 45 | 0 | 0 | 59 |
| DavidAnson.vscode-markdownlint | Partial | 42/42 | 0 | ok (forced) | 78 | 5 | 0 | 64 |
| dbaeumer.vscode-eslint | Partial | 95/95 | 0 | ok (onStartupFinished) | 60 | 6 | 0 | 58 |
| donjayamanne.githistory | Partial | 28/28 | 0 | ok (forced) | 66 | 34 | 0 | 64 |
| dracula-theme.theme-dracula | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| eamodio.gitlens | Partial | 128/145 | 5 | ok (onStartupFinished) | 5296 | 1068 | 0 | 181 |
| EditorConfig.EditorConfig | Partial | 24/25 | 0 | ok (onStartupFinished) | 62 | 2 | 0 | 62 |
| esbenp.prettier-vscode | Partial | 29/29 | 0 | ok (onStartupFinished) | 78 | 3 | 0 | 66 |
| formulahendry.auto-rename-tag | Partial | 8/8 | 0 | ok (*) | 107 | 0 | 0 | 57 |
| foxundermoon.shell-format | Partial | 15/15 | 0 | error: runtime error: ENOENT: no such file or directory, open '…/extensions/foxundermoon.shell-format-7.2.8/dist/one_ini_bg.wasm' (forced) | 49 | 0 | 0 | 53 |
| golang.go | Partial | 201/202 | 1 | ok (forced) | 289 | 122 | 0 | 112 |
| Gruntfuggly.todo-tree | Partial | 28/28 | 0 | ok (onStartupFinished) | 60 | 0 | 1 | 58 |
| hashicorp.terraform | Partial | 167/168 | 1 | ok (forced) | 154 | 39 | 0 | 86 |
| haskell.haskell | Partial | 140/140 | 0 | ok (forced) | 66 | 8 | 0 | 61 |
| humao.rest-client | Partial | 36/36 | 0 | ok (forced) | 141 | 16 | 0 | 85 |
| jnoortheen.nix-ide | Partial | 144/144 | 0 | ok (forced) | 91 | 1 | 0 | 57 |
| llvm-vs-code-extensions.vscode-clangd | Partial | 156/156 | 0 | ok (forced) | 125 | 5 | 0 | 73 |
| mads-hartmann.bash-ide-vscode | Partial | 143/143 | 0 | ok (forced) | 254 | 0 | 0 | 70 |
| mhutchie.git-graph | Partial | 28/28 | 0 | ok (*) | 61 | 10 | 0 | 72 |
| mikestead.dotenv | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| ms-pyright.pyright | Partial | 84/84 | 0 | ok (forced) | 207 | 3 | 0 | 85 |
| ms-python.black-formatter | Partial | 144/144 | 0 | ok (forced) | 74 | 2 | 0 | 60 |
| ms-python.isort | Partial | 140/140 | 0 | ok (forced) | 70 | 2 | 0 | 58 |
| oderwat.indent-rainbow | Partial | 9/9 | 0 | ok (onStartupFinished) | 42 | 0 | 0 | 52 |
| PKief.material-icon-theme | Partial | 9/9 | 0 | ok (onStartupFinished) | 46 | 11 | 0 | 58 |
| redhat.ansible | Partial | 184/190 | 3 | ok (onStartupFinished) | 144 | 75 | 0 | 105 |
| redhat.java | Partial | 134/136 | 2 | ok (forced) | 293 | 29 | 0 | 135 |
| redhat.vscode-xml | Partial | 114/114 | 0 | ok (forced) | 590 | 33 | 0 | 93 |
| redhat.vscode-yaml | Partial | 101/101 | 0 | ok (forced) | 186 | 2 | 0 | 82 |
| ritwickdey.LiveServer | Partial | 14/14 | 0 | ok (onStartupFinished) | 39 | 3 | 0 | 59 |
| rust-lang.rust-analyzer | Partial | 181/181 | 0 | ok (forced) | 201 | 116 | 0 | 92 |
| streetsidesoftware.code-spell-checker | Partial | 134/137 | 1 | ok (onStartupFinished) | 236 | 79 | 0 | 94 |
| stylelint.vscode-stylelint | Partial | 143/143 | 0 | ok (onStartupFinished) | 196 | 9 | 0 | 68 |
| sumneko.lua | Partial | 152/154 | 1 | ok (forced) | 110 | 9 | 0 | 72 |
| svelte.svelte-vscode | Partial | 152/152 | 0 | ok (forced) | 84 | 10 | 0 | 70 |
| tamasfe.even-better-toml | Partial | 141/141 | 0 | ok (forced) | 811 | 5 | 0 | 68 |
| timonwong.shellcheck | Partial | 64/64 | 0 | ok (forced) | 65 | 8 | 0 | 59 |
| usernamehw.errorlens | Partial | 46/47 | 0 | ok (onStartupFinished) | 51 | 20 | 0 | 57 |
| vscjava.vscode-java-debug | Partial | 81/85 | 2 | ok (forced) | 62 | 28 | 0 | 61 |
| vscode-icons-team.vscode-icons | Partial | 12/12 | 0 | ok (onStartupFinished) | 81 | 13 | 0 | 64 |
| vscodevim.vim | Partial | 35/38 | 0 | ok (onStartupFinished) | 93 | 70 | 0 | 76 |
| Vue.volar | Partial | 159/160 | 1 | ok (forced) | 55 | 2 | 0 | 57 |
| wayou.vscode-todo-highlight | Partial | 17/21 | 0 | ok (*) | 42 | 3 | 0 | 52 |
| yzhang.markdown-all-in-one | Partial | 36/36 | 0 | ok (forced) | 119 | 32 | 0 | 79 |
| zhuangtongfa.material-theme | Partial | 11/11 | 0 | ok (onStartupFinished) | 46 | 7 | 0 | 60 |
| ziglang.vscode-zig | Partial | 170/172 | 0 | error: runtime error: Cannot read properties of undefined (reading 'getZigPath') (forced) | 100 | 0 | 0 | 68 |

54 packages; 52 started; 50 activated; 49 activated without an error shown

APIs the extensions use that the host does not provide (extensions using each):
    3  lm.registerMcpServerDefinitionProvider
    3  window.onDidChangeWindowState
    3  window.registerWebviewPanelSerializer
    3  workspace.workspaceFile
    2  debug.addBreakpoints
    2  debug.removeBreakpoints
    2  lm.registerTool
    2  window.activeTerminal
    2  window.onDidChangeTerminalShellIntegration
    2  window.onDidChangeTextEditorVisibleRanges
    2  window.onDidEndTerminalShellExecution
    2  window.registerCustomEditorProvider
    2  window.registerTerminalLinkProvider
    2  window.registerUriHandler
    2  window.state
    1  languages.registerDocumentDropEditProvider
    1  languages.registerDocumentPasteEditProvider
    1  lm.selectChatModels
    1  window.onDidChangeActiveTerminal
    1  window.onDidChangeTextEditorViewColumn
    1  window.onDidStartTerminalShellExecution
    1  window.registerFileDecorationProvider
    1  window.registerTerminalProfileProvider
    1  window.showNotebookDocument
    1  workspace.registerFileSystemProvider
