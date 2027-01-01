# Corpus run

54 popular extensions (benchmarks/corpus.txt) from Open VSX, run on Linux x86_64 with Node v24.13.0. Regenerate with `script/fetch-corpus.py` then `cargo run --release -p native-osscode-benchmarks --bin corpus -- ~/.cache/native-osscode-corpus`. 2027-01-01.

Two extensions do not start, neither for want of a `vscode` API:

- `foxundermoon.shell-format` 7.2.8: its package lacks the `one_ini_bg.wasm` it reads;
- `ziglang.vscode-zig` 0.7.1: it reads a libsodium constant that is not set at that point (`invalid public key given`), and its own clean-up hides that error behind the one below.

| extension | status | API | blockers | start | ms | cmds | errors | MB |
|---|---|---|---|---|---|---|---|---|
| aaron-bond.better-comments | Partial | 10/10 | 0 | ok (onStartupFinished) | 40 | 0 | 0 | 59 |
| alefragnani.Bookmarks | Partial | 36/38 | 0 | ok (onStartupFinished) | 54 | 35 | 0 | 56 |
| bierner.markdown-mermaid | Partial | 3/3 | 2 | ok (forced) | 37 | 0 | 0 | 52 |
| bmewburn.vscode-intelephense-client | Partial | 138/138 | 0 | ok (forced) | 65 | 3 | 0 | 78 |
| bradlc.vscode-tailwindcss | Partial | 135/136 | 0 | ok (onStartupFinished) | 65 | 2 | 0 | 56 |
| Catppuccin.catppuccin-vsc | Partial | 13/13 | 0 | ok (onStartupFinished) | 43 | 0 | 0 | 53 |
| Catppuccin.catppuccin-vsc-icons | Partial | 9/9 | 0 | ok (onStartupFinished) | 112 | 1 | 0 | 67 |
| charliermarsh.ruff | Partial | 95/95 | 0 | ok (forced) | 64 | 11 | 0 | 62 |
| christian-kohler.path-intellisense | Partial | 13/13 | 0 | ok (*) | 43 | 0 | 0 | 53 |
| DavidAnson.vscode-markdownlint | Partial | 42/42 | 0 | ok (forced) | 85 | 5 | 0 | 64 |
| dbaeumer.vscode-eslint | Partial | 95/95 | 0 | ok (onStartupFinished) | 59 | 6 | 0 | 57 |
| donjayamanne.githistory | Partial | 28/28 | 0 | ok (forced) | 65 | 34 | 0 | 63 |
| dracula-theme.theme-dracula | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| eamodio.gitlens | Partial | 128/145 | 5 | ok (onStartupFinished) | 5337 | 1068 | 0 | 179 |
| EditorConfig.EditorConfig | Partial | 24/25 | 0 | ok (onStartupFinished) | 53 | 2 | 0 | 62 |
| esbenp.prettier-vscode | Partial | 29/29 | 0 | ok (onStartupFinished) | 75 | 3 | 0 | 65 |
| formulahendry.auto-rename-tag | Partial | 8/8 | 0 | ok (*) | 104 | 0 | 0 | 57 |
| foxundermoon.shell-format | Partial | 15/15 | 0 | error: runtime error: ENOENT: no such file or directory, open '…/extensions/foxundermoon.shell-format-7.2.8/dist/one_ini_bg.wasm' (forced) | 82 | 0 | 0 | 53 |
| golang.go | Partial | 191/202 | 3 | ok (forced) | 397 | 122 | 0 | 113 |
| Gruntfuggly.todo-tree | Partial | 28/28 | 0 | ok (onStartupFinished) | 58 | 0 | 1 | 58 |
| hashicorp.terraform | Partial | 167/168 | 1 | ok (forced) | 146 | 39 | 0 | 86 |
| haskell.haskell | Partial | 140/140 | 0 | ok (forced) | 66 | 8 | 0 | 61 |
| humao.rest-client | Partial | 36/36 | 0 | ok (forced) | 126 | 16 | 0 | 78 |
| jnoortheen.nix-ide | Partial | 144/144 | 0 | ok (forced) | 74 | 1 | 0 | 57 |
| llvm-vs-code-extensions.vscode-clangd | Partial | 156/156 | 0 | ok (forced) | 119 | 5 | 0 | 73 |
| mads-hartmann.bash-ide-vscode | Partial | 143/143 | 0 | ok (forced) | 276 | 0 | 0 | 70 |
| mhutchie.git-graph | Partial | 28/28 | 0 | ok (*) | 63 | 10 | 0 | 71 |
| mikestead.dotenv | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| ms-pyright.pyright | Partial | 84/84 | 0 | ok (forced) | 200 | 3 | 0 | 86 |
| ms-python.black-formatter | Partial | 144/144 | 0 | ok (forced) | 69 | 2 | 0 | 60 |
| ms-python.isort | Partial | 140/140 | 0 | ok (forced) | 65 | 2 | 0 | 58 |
| oderwat.indent-rainbow | Partial | 9/9 | 0 | ok (onStartupFinished) | 40 | 0 | 0 | 52 |
| PKief.material-icon-theme | Partial | 9/9 | 0 | ok (onStartupFinished) | 52 | 11 | 0 | 58 |
| redhat.ansible | Partial | 183/190 | 4 | ok (onStartupFinished) | 144 | 75 | 0 | 104 |
| redhat.java | Partial | 134/136 | 2 | ok (forced) | 284 | 29 | 0 | 136 |
| redhat.vscode-xml | Partial | 114/114 | 0 | ok (forced) | 657 | 33 | 0 | 93 |
| redhat.vscode-yaml | Partial | 101/101 | 0 | ok (forced) | 167 | 2 | 0 | 82 |
| ritwickdey.LiveServer | Partial | 14/14 | 0 | ok (onStartupFinished) | 39 | 3 | 0 | 58 |
| rust-lang.rust-analyzer | Partial | 177/181 | 1 | ok (forced) | 222 | 116 | 0 | 91 |
| streetsidesoftware.code-spell-checker | Partial | 134/137 | 1 | ok (onStartupFinished) | 245 | 79 | 0 | 94 |
| stylelint.vscode-stylelint | Partial | 143/143 | 0 | ok (onStartupFinished) | 193 | 9 | 0 | 67 |
| sumneko.lua | Partial | 152/154 | 1 | ok (forced) | 106 | 9 | 0 | 71 |
| svelte.svelte-vscode | Partial | 152/152 | 0 | ok (forced) | 79 | 10 | 0 | 69 |
| tamasfe.even-better-toml | Partial | 141/141 | 0 | ok (forced) | 814 | 5 | 0 | 67 |
| timonwong.shellcheck | Partial | 64/64 | 0 | ok (forced) | 56 | 8 | 0 | 59 |
| usernamehw.errorlens | Partial | 44/47 | 0 | ok (onStartupFinished) | 47 | 20 | 0 | 56 |
| vscjava.vscode-java-debug | Partial | 71/85 | 3 | ok (forced) | 63 | 28 | 0 | 61 |
| vscode-icons-team.vscode-icons | Partial | 12/12 | 0 | ok (onStartupFinished) | 75 | 13 | 0 | 64 |
| vscodevim.vim | Partial | 34/38 | 0 | ok (onStartupFinished) | 92 | 70 | 0 | 76 |
| Vue.volar | Partial | 159/160 | 1 | ok (forced) | 88 | 2 | 0 | 57 |
| wayou.vscode-todo-highlight | Partial | 17/21 | 0 | ok (*) | 37 | 3 | 0 | 52 |
| yzhang.markdown-all-in-one | Partial | 36/36 | 0 | ok (forced) | 116 | 32 | 0 | 79 |
| zhuangtongfa.material-theme | Partial | 11/11 | 0 | ok (onStartupFinished) | 52 | 7 | 0 | 59 |
| ziglang.vscode-zig | Partial | 166/172 | 2 | error: runtime error: Cannot read properties of undefined (reading 'getZigPath') (forced) | 100 | 0 | 0 | 68 |

54 packages; 52 started; 50 activated; 49 activated without an error shown

APIs the extensions use that the host does not provide (extensions using each):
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
    2  window.state
