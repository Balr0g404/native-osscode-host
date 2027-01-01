# Corpus run

54 popular extensions (benchmarks/corpus.txt) from Open VSX, run on Linux x86_64 with Node v24.13.0. Regenerate with `script/fetch-corpus.py` then `cargo run --release -p native-osscode-benchmarks --bin corpus -- ~/.cache/native-osscode-corpus`. 2027-01-01.

Two extensions do not start, neither for want of a `vscode` API:

- `foxundermoon.shell-format` 7.2.8: its package lacks the `one_ini_bg.wasm` it reads;
- `ziglang.vscode-zig` 0.7.1: it reads a libsodium constant that is not set at that point (`invalid public key given`), and its own clean-up hides that error behind the one below.

| extension | status | API | blockers | start | ms | cmds | errors | MB |
|---|---|---|---|---|---|---|---|---|
| aaron-bond.better-comments | Partial | 10/10 | 0 | ok (onStartupFinished) | 37 | 0 | 0 | 59 |
| alefragnani.Bookmarks | Partial | 35/38 | 1 | ok (onStartupFinished) | 48 | 35 | 0 | 55 |
| bierner.markdown-mermaid | Partial | 3/3 | 2 | ok (forced) | 41 | 0 | 0 | 52 |
| bmewburn.vscode-intelephense-client | Partial | 138/138 | 0 | ok (forced) | 71 | 3 | 0 | 77 |
| bradlc.vscode-tailwindcss | Partial | 135/136 | 0 | ok (onStartupFinished) | 61 | 2 | 0 | 56 |
| Catppuccin.catppuccin-vsc | Partial | 13/13 | 0 | ok (onStartupFinished) | 38 | 0 | 0 | 53 |
| Catppuccin.catppuccin-vsc-icons | Partial | 9/9 | 0 | ok (onStartupFinished) | 108 | 1 | 0 | 68 |
| charliermarsh.ruff | Partial | 95/95 | 0 | ok (forced) | 65 | 11 | 0 | 62 |
| christian-kohler.path-intellisense | Partial | 13/13 | 0 | ok (*) | 48 | 0 | 0 | 59 |
| DavidAnson.vscode-markdownlint | Partial | 42/42 | 0 | ok (forced) | 77 | 5 | 0 | 63 |
| dbaeumer.vscode-eslint | Partial | 95/95 | 0 | ok (onStartupFinished) | 63 | 6 | 0 | 57 |
| donjayamanne.githistory | Partial | 27/28 | 1 | ok (forced) | 63 | 34 | 0 | 69 |
| dracula-theme.theme-dracula | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| eamodio.gitlens | Partial | 126/145 | 5 | ok (onStartupFinished) | 5336 | 804 | 0 | 191 |
| EditorConfig.EditorConfig | Partial | 24/25 | 0 | ok (onStartupFinished) | 50 | 2 | 0 | 62 |
| esbenp.prettier-vscode | Partial | 29/29 | 0 | ok (onStartupFinished) | 76 | 3 | 0 | 65 |
| formulahendry.auto-rename-tag | Partial | 8/8 | 0 | ok (*) | 106 | 0 | 0 | 56 |
| foxundermoon.shell-format | Partial | 15/15 | 0 | error: runtime error: ENOENT: no such file or directory, open '…/extensions/foxundermoon.shell-format-7.2.8/dist/one_ini_bg.wasm' (forced) | 50 | 0 | 0 | 53 |
| golang.go | Partial | 190/202 | 3 | ok (forced) | 292 | 122 | 0 | 112 |
| Gruntfuggly.todo-tree | Partial | 28/28 | 0 | ok (onStartupFinished) | 59 | 0 | 1 | 58 |
| hashicorp.terraform | Partial | 167/168 | 1 | ok (forced) | 154 | 39 | 0 | 87 |
| haskell.haskell | Partial | 139/140 | 1 | ok (forced) | 64 | 8 | 0 | 60 |
| humao.rest-client | Partial | 35/36 | 1 | ok (forced) | 127 | 16 | 0 | 84 |
| jnoortheen.nix-ide | Partial | 144/144 | 0 | ok (forced) | 70 | 1 | 0 | 57 |
| llvm-vs-code-extensions.vscode-clangd | Partial | 156/156 | 0 | ok (forced) | 120 | 5 | 0 | 73 |
| mads-hartmann.bash-ide-vscode | Partial | 143/143 | 0 | ok (forced) | 246 | 0 | 0 | 70 |
| mhutchie.git-graph | Partial | 27/28 | 1 | ok (*) | 67 | 10 | 0 | 71 |
| mikestead.dotenv | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| ms-pyright.pyright | Partial | 84/84 | 0 | ok (forced) | 209 | 3 | 0 | 87 |
| ms-python.black-formatter | Partial | 144/144 | 0 | ok (forced) | 65 | 2 | 0 | 60 |
| ms-python.isort | Partial | 140/140 | 0 | ok (forced) | 57 | 2 | 0 | 58 |
| oderwat.indent-rainbow | Partial | 9/9 | 0 | ok (onStartupFinished) | 42 | 0 | 0 | 52 |
| PKief.material-icon-theme | Partial | 9/9 | 0 | ok (onStartupFinished) | 47 | 11 | 0 | 56 |
| redhat.ansible | Partial | 182/190 | 5 | ok (onStartupFinished) | 149 | 75 | 0 | 104 |
| redhat.java | Partial | 133/136 | 2 | ok (forced) | 305 | 29 | 0 | 135 |
| redhat.vscode-xml | Partial | 113/114 | 1 | ok (forced) | 586 | 33 | 0 | 93 |
| redhat.vscode-yaml | Partial | 101/101 | 0 | ok (forced) | 180 | 2 | 0 | 93 |
| ritwickdey.LiveServer | Partial | 14/14 | 0 | ok (onStartupFinished) | 42 | 3 | 0 | 58 |
| rust-lang.rust-analyzer | Partial | 176/181 | 2 | ok (forced) | 214 | 116 | 0 | 91 |
| streetsidesoftware.code-spell-checker | Partial | 132/137 | 2 | ok (onStartupFinished) | 236 | 79 | 0 | 94 |
| stylelint.vscode-stylelint | Partial | 143/143 | 0 | ok (onStartupFinished) | 190 | 9 | 0 | 67 |
| sumneko.lua | Partial | 151/154 | 1 | ok (forced) | 120 | 9 | 0 | 72 |
| svelte.svelte-vscode | Partial | 152/152 | 0 | ok (forced) | 84 | 10 | 0 | 69 |
| tamasfe.even-better-toml | Partial | 141/141 | 0 | ok (forced) | 850 | 5 | 0 | 68 |
| timonwong.shellcheck | Partial | 64/64 | 0 | ok (forced) | 65 | 8 | 0 | 59 |
| usernamehw.errorlens | Partial | 44/47 | 0 | ok (onStartupFinished) | 53 | 20 | 0 | 55 |
| vscjava.vscode-java-debug | Partial | 71/85 | 3 | ok (forced) | 67 | 28 | 0 | 61 |
| vscode-icons-team.vscode-icons | Partial | 12/12 | 0 | ok (onStartupFinished) | 83 | 13 | 0 | 64 |
| vscodevim.vim | Partial | 34/38 | 0 | ok (onStartupFinished) | 94 | 70 | 0 | 81 |
| Vue.volar | Partial | 158/160 | 2 | ok (forced) | 60 | 2 | 0 | 57 |
| wayou.vscode-todo-highlight | Partial | 17/21 | 0 | ok (*) | 38 | 3 | 0 | 52 |
| yzhang.markdown-all-in-one | Partial | 36/36 | 0 | ok (forced) | 108 | 32 | 0 | 79 |
| zhuangtongfa.material-theme | Partial | 10/11 | 1 | ok (onStartupFinished) | 45 | 7 | 0 | 60 |
| ziglang.vscode-zig | Partial | 166/172 | 2 | error: runtime error: Cannot read properties of undefined (reading 'getZigPath') (forced) | 94 | 0 | 0 | 68 |

54 packages; 52 started; 50 activated; 49 activated without an error shown

APIs the extensions use that the host does not provide (extensions using each):
   15  window.createWebviewPanel
    4  debug.onDidTerminateDebugSession
    4  debug.startDebugging
    4  tests.createTestController
    3  debug.breakpoints
    3  debug.onDidStartDebugSession
    3  lm.registerMcpServerDefinitionProvider
    3  window.onDidChangeWindowState
    3  window.registerWebviewPanelSerializer
    3  workspace.workspaceFile
    2  debug.activeDebugSession
    2  debug.addBreakpoints
    2  debug.registerDebugAdapterDescriptorFactory
    2  debug.registerDebugAdapterTrackerFactory
    2  debug.registerDebugConfigurationProvider
    2  debug.removeBreakpoints
    2  debug.stopDebugging
    2  lm.registerTool
    2  window.activeTerminal
    2  window.onDidChangeTerminalShellIntegration
    2  window.onDidChangeTextEditorVisibleRanges
    2  window.onDidEndTerminalShellExecution
    2  window.registerCustomEditorProvider
    2  window.registerTerminalLinkProvider
    2  window.registerUriHandler
