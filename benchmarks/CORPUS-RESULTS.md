# Corpus run

54 popular extensions (benchmarks/corpus.txt) from Open VSX, run on Linux x86_64 with Node v24.13.0. Regenerate with `script/fetch-corpus.py` then `cargo run --release -p native-osscode-benchmarks --bin corpus -- ~/.cache/native-osscode-corpus`. 2027-01-01.

The machine was busy during this run (load average up to 26): the `ms` column is not comparable with other runs. `alefragnani.Bookmarks`, 2008 ms here, took 89 to 194 ms in five runs of its own right after.

Two extensions do not start, neither for want of a `vscode` API:

- `foxundermoon.shell-format` 7.2.8: its package lacks the `one_ini_bg.wasm` it reads;
- `ziglang.vscode-zig` 0.7.1: it reads a libsodium constant that is not set at that point (`invalid public key given`), and its own clean-up hides that error behind the one below.

| extension | status | API | blockers | start | ms | cmds | errors | MB |
|---|---|---|---|---|---|---|---|---|
| aaron-bond.better-comments | Partial | 10/10 | 0 | ok (onStartupFinished) | 135 | 0 | 0 | 57 |
| alefragnani.Bookmarks | Partial | 33/38 | 2 | ok (onStartupFinished) | 2008 | 35 | 0 | 55 |
| bierner.markdown-mermaid | Partial | 3/3 | 2 | ok (forced) | 86 | 0 | 0 | 51 |
| bmewburn.vscode-intelephense-client | Partial | 137/138 | 0 | ok (forced) | 210 | 3 | 0 | 77 |
| bradlc.vscode-tailwindcss | Partial | 135/136 | 0 | ok (onStartupFinished) | 138 | 2 | 0 | 55 |
| Catppuccin.catppuccin-vsc | Partial | 13/13 | 0 | ok (onStartupFinished) | 95 | 0 | 0 | 52 |
| Catppuccin.catppuccin-vsc-icons | Partial | 9/9 | 0 | ok (onStartupFinished) | 129 | 1 | 0 | 67 |
| charliermarsh.ruff | Partial | 95/95 | 0 | ok (forced) | 95 | 11 | 0 | 60 |
| christian-kohler.path-intellisense | Partial | 13/13 | 0 | ok (*) | 45 | 0 | 0 | 52 |
| DavidAnson.vscode-markdownlint | Partial | 42/42 | 0 | ok (forced) | 99 | 5 | 0 | 62 |
| dbaeumer.vscode-eslint | Partial | 95/95 | 0 | ok (onStartupFinished) | 55 | 6 | 0 | 56 |
| donjayamanne.githistory | Partial | 25/28 | 2 | ok (forced) | 81 | 34 | 0 | 63 |
| dracula-theme.theme-dracula | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| eamodio.gitlens | Partial | 124/145 | 6 | ok (onStartupFinished) | 7192 | 804 | 0 | 186 |
| EditorConfig.EditorConfig | Partial | 24/25 | 0 | ok (onStartupFinished) | 89 | 2 | 0 | 61 |
| esbenp.prettier-vscode | Partial | 29/29 | 0 | ok (onStartupFinished) | 180 | 3 | 0 | 65 |
| formulahendry.auto-rename-tag | Partial | 8/8 | 0 | ok (*) | 124 | 0 | 0 | 55 |
| foxundermoon.shell-format | Partial | 15/15 | 0 | error: runtime error: ENOENT: no such file or directory, open '/tmp/native-osscode-corpus-1167398-17/extensions/foxundermoon.shell-format-7.2.8/dist/one_ini_bg.wasm' (forced) | 81 | 0 | 0 | 53 |
| golang.go | Partial | 187/202 | 4 | ok (forced) | 1045 | 122 | 0 | 112 |
| Gruntfuggly.todo-tree | Partial | 27/28 | 1 | ok (onStartupFinished) | 83 | 0 | 1 | 57 |
| hashicorp.terraform | Partial | 165/168 | 2 | ok (forced) | 401 | 39 | 0 | 85 |
| haskell.haskell | Partial | 139/140 | 1 | ok (forced) | 210 | 8 | 0 | 60 |
| humao.rest-client | Partial | 34/36 | 1 | ok (forced) | 407 | 16 | 0 | 78 |
| jnoortheen.nix-ide | Partial | 143/144 | 0 | ok (forced) | 310 | 1 | 0 | 56 |
| llvm-vs-code-extensions.vscode-clangd | Partial | 154/156 | 1 | ok (forced) | 333 | 5 | 0 | 73 |
| mads-hartmann.bash-ide-vscode | Partial | 143/143 | 0 | ok (forced) | 1193 | 0 | 0 | 69 |
| mhutchie.git-graph | Partial | 27/28 | 1 | ok (*) | 180 | 10 | 0 | 71 |
| mikestead.dotenv | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| ms-pyright.pyright | Partial | 84/84 | 0 | ok (forced) | 485 | 3 | 0 | 85 |
| ms-python.black-formatter | Partial | 144/144 | 0 | ok (forced) | 165 | 2 | 0 | 59 |
| ms-python.isort | Partial | 140/140 | 0 | ok (forced) | 103 | 2 | 0 | 58 |
| oderwat.indent-rainbow | Partial | 9/9 | 0 | ok (onStartupFinished) | 85 | 0 | 0 | 52 |
| PKief.material-icon-theme | Partial | 9/9 | 0 | ok (onStartupFinished) | 87 | 11 | 0 | 57 |
| redhat.ansible | Partial | 178/190 | 6 | ok (onStartupFinished) | 438 | 75 | 0 | 103 |
| redhat.java | Partial | 133/136 | 2 | ok (forced) | 343 | 29 | 0 | 128 |
| redhat.vscode-xml | Partial | 112/114 | 1 | ok (forced) | 1682 | 33 | 0 | 93 |
| redhat.vscode-yaml | Partial | 101/101 | 0 | ok (forced) | 369 | 2 | 0 | 93 |
| ritwickdey.LiveServer | Partial | 14/14 | 0 | ok (onStartupFinished) | 48 | 3 | 0 | 58 |
| rust-lang.rust-analyzer | Partial | 174/181 | 3 | ok (forced) | 539 | 116 | 0 | 91 |
| streetsidesoftware.code-spell-checker | Partial | 130/137 | 3 | ok (onStartupFinished) | 444 | 79 | 0 | 94 |
| stylelint.vscode-stylelint | Partial | 143/143 | 0 | ok (onStartupFinished) | 209 | 9 | 0 | 67 |
| sumneko.lua | Partial | 150/154 | 1 | ok (forced) | 136 | 9 | 0 | 73 |
| svelte.svelte-vscode | Partial | 150/152 | 0 | ok (forced) | 174 | 10 | 0 | 69 |
| tamasfe.even-better-toml | Partial | 141/141 | 0 | ok (forced) | 2191 | 5 | 0 | 67 |
| timonwong.shellcheck | Partial | 64/64 | 0 | ok (forced) | 96 | 8 | 0 | 59 |
| usernamehw.errorlens | Partial | 44/47 | 0 | ok (onStartupFinished) | 51 | 20 | 0 | 55 |
| vscjava.vscode-java-debug | Partial | 70/85 | 3 | ok (forced) | 77 | 28 | 0 | 60 |
| vscode-icons-team.vscode-icons | Partial | 12/12 | 0 | ok (onStartupFinished) | 146 | 13 | 0 | 64 |
| vscodevim.vim | Partial | 33/38 | 0 | ok (onStartupFinished) | 271 | 70 | 0 | 75 |
| Vue.volar | Partial | 158/160 | 2 | ok (forced) | 104 | 2 | 0 | 57 |
| wayou.vscode-todo-highlight | Partial | 17/21 | 0 | ok (*) | 42 | 3 | 0 | 51 |
| yzhang.markdown-all-in-one | Partial | 34/36 | 0 | ok (forced) | 114 | 32 | 0 | 80 |
| zhuangtongfa.material-theme | Partial | 10/11 | 1 | ok (onStartupFinished) | 47 | 7 | 0 | 59 |
| ziglang.vscode-zig | Partial | 166/172 | 2 | error: runtime error: Cannot read properties of undefined (reading 'getZigPath') (forced) | 98 | 0 | 0 | 69 |

54 packages; 52 started; 50 activated; 49 activated without an error shown

APIs the extensions use that the host does not provide (extensions using each):
   15  window.createWebviewPanel
    9  window.createTreeView
    8  languages.setLanguageConfiguration
    6  window.registerTreeDataProvider
    5  commands.getCommands
    5  window.setStatusBarMessage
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
