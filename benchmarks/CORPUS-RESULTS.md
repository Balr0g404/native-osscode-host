# Corpus run

54 popular extensions (benchmarks/corpus.txt) from Open VSX, run on Linux x86_64 with Node v24.13.0. Regenerate with `script/fetch-corpus.py` then `cargo run --release -p native-osscode-benchmarks --bin corpus -- ~/.cache/native-osscode-corpus`. 2026-12-31.

The machine was busy during this run (load average around 7): the `ms` column is not comparable with other runs.

Two extensions do not start, neither for want of a `vscode` API:

- `foxundermoon.shell-format` 7.2.8: its package lacks the `one_ini_bg.wasm` it reads;
- `ziglang.vscode-zig` 0.7.1: it reads a libsodium constant that is not set at that point (`invalid public key given`), and its own clean-up hides that error behind the one below.

| extension | status | API | blockers | start | ms | cmds | errors | MB |
|---|---|---|---|---|---|---|---|---|
| aaron-bond.better-comments | Partial | 9/10 | 0 | ok (onStartupFinished) | 119 | 0 | 0 | 58 |
| alefragnani.Bookmarks | Partial | 32/38 | 2 | ok (onStartupFinished) | 77 | 35 | 0 | 56 |
| bierner.markdown-mermaid | Partial | 3/3 | 2 | ok (forced) | 69 | 0 | 0 | 52 |
| bmewburn.vscode-intelephense-client | Partial | 137/138 | 0 | ok (forced) | 125 | 3 | 0 | 78 |
| bradlc.vscode-tailwindcss | Partial | 134/136 | 0 | ok (onStartupFinished) | 106 | 2 | 0 | 56 |
| Catppuccin.catppuccin-vsc | Partial | 13/13 | 0 | ok (onStartupFinished) | 82 | 0 | 0 | 52 |
| Catppuccin.catppuccin-vsc-icons | Partial | 9/9 | 0 | ok (onStartupFinished) | 189 | 1 | 0 | 68 |
| charliermarsh.ruff | Partial | 95/95 | 0 | ok (forced) | 103 | 11 | 0 | 61 |
| christian-kohler.path-intellisense | Partial | 13/13 | 0 | ok (*) | 78 | 0 | 0 | 53 |
| DavidAnson.vscode-markdownlint | Partial | 40/42 | 0 | ok (forced) | 126 | 5 | 0 | 63 |
| dbaeumer.vscode-eslint | Partial | 95/95 | 0 | ok (onStartupFinished) | 117 | 6 | 0 | 57 |
| donjayamanne.githistory | Partial | 25/28 | 2 | ok (forced) | 104 | 34 | 0 | 63 |
| dracula-theme.theme-dracula | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| eamodio.gitlens | Partial | 121/145 | 6 | ok (onStartupFinished) | 7097 | 804 | 0 | 191 |
| EditorConfig.EditorConfig | Partial | 24/25 | 0 | ok (onStartupFinished) | 109 | 2 | 0 | 62 |
| esbenp.prettier-vscode | Partial | 29/29 | 0 | ok (onStartupFinished) | 144 | 3 | 0 | 65 |
| formulahendry.auto-rename-tag | Partial | 8/8 | 0 | ok (*) | 188 | 0 | 0 | 55 |
| foxundermoon.shell-format | Partial | 15/15 | 0 | error: runtime error: ENOENT: no such file or directory, open '/tmp/native-osscode-corpus-737792-17/extensions/foxundermoon.shell-format-7.2.8/dist/one_ini_bg.wasm' (forced) | 104 | 0 | 0 | 53 |
| golang.go | Partial | 185/202 | 4 | ok (forced) | 720 | 122 | 0 | 112 |
| Gruntfuggly.todo-tree | Partial | 26/28 | 1 | ok (onStartupFinished) | 106 | 0 | 1 | 59 |
| hashicorp.terraform | Partial | 165/168 | 2 | ok (forced) | 271 | 39 | 0 | 86 |
| haskell.haskell | Partial | 139/140 | 1 | ok (forced) | 117 | 8 | 0 | 60 |
| humao.rest-client | Partial | 34/36 | 1 | ok (forced) | 219 | 16 | 0 | 78 |
| jnoortheen.nix-ide | Partial | 143/144 | 0 | ok (forced) | 129 | 1 | 0 | 57 |
| llvm-vs-code-extensions.vscode-clangd | Partial | 153/156 | 1 | ok (forced) | 200 | 5 | 0 | 73 |
| mads-hartmann.bash-ide-vscode | Partial | 143/143 | 0 | ok (forced) | 620 | 0 | 0 | 70 |
| mhutchie.git-graph | Partial | 27/28 | 1 | ok (*) | 135 | 10 | 0 | 71 |
| mikestead.dotenv | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| ms-pyright.pyright | Partial | 84/84 | 0 | ok (forced) | 417 | 3 | 0 | 85 |
| ms-python.black-formatter | Partial | 144/144 | 0 | ok (forced) | 174 | 2 | 0 | 59 |
| ms-python.isort | Partial | 140/140 | 0 | ok (forced) | 111 | 2 | 0 | 58 |
| oderwat.indent-rainbow | Partial | 8/9 | 0 | ok (onStartupFinished) | 68 | 0 | 0 | 52 |
| PKief.material-icon-theme | Partial | 9/9 | 0 | ok (onStartupFinished) | 83 | 11 | 0 | 58 |
| redhat.ansible | Partial | 178/190 | 6 | ok (onStartupFinished) | 286 | 75 | 0 | 104 |
| redhat.java | Partial | 132/136 | 2 | ok (forced) | 538 | 29 | 0 | 123 |
| redhat.vscode-xml | Partial | 111/114 | 1 | ok (forced) | 1324 | 33 | 0 | 93 |
| redhat.vscode-yaml | Partial | 101/101 | 0 | ok (forced) | 298 | 2 | 0 | 93 |
| ritwickdey.LiveServer | Partial | 14/14 | 0 | ok (onStartupFinished) | 96 | 3 | 0 | 58 |
| rust-lang.rust-analyzer | Partial | 172/181 | 3 | ok (forced) | 369 | 116 | 0 | 92 |
| streetsidesoftware.code-spell-checker | Partial | 127/137 | 3 | ok (onStartupFinished) | 423 | 79 | 0 | 95 |
| stylelint.vscode-stylelint | Partial | 143/143 | 0 | ok (onStartupFinished) | 337 | 9 | 0 | 67 |
| sumneko.lua | Partial | 148/154 | 1 | ok (forced) | 216 | 9 | 0 | 72 |
| svelte.svelte-vscode | Partial | 149/152 | 0 | ok (forced) | 148 | 10 | 0 | 69 |
| tamasfe.even-better-toml | Partial | 141/141 | 0 | ok (forced) | 1316 | 5 | 0 | 69 |
| timonwong.shellcheck | Partial | 64/64 | 0 | ok (forced) | 112 | 8 | 0 | 59 |
| usernamehw.errorlens | Partial | 42/47 | 0 | ok (onStartupFinished) | 93 | 20 | 0 | 55 |
| vscjava.vscode-java-debug | Partial | 70/85 | 3 | ok (forced) | 114 | 28 | 0 | 61 |
| vscode-icons-team.vscode-icons | Partial | 12/12 | 0 | ok (onStartupFinished) | 129 | 13 | 0 | 65 |
| vscodevim.vim | Partial | 31/38 | 0 | ok (onStartupFinished) | 200 | 70 | 0 | 80 |
| Vue.volar | Partial | 155/160 | 2 | ok (forced) | 99 | 2 | 0 | 58 |
| wayou.vscode-todo-highlight | Partial | 16/21 | 0 | ok (*) | 67 | 3 | 0 | 51 |
| yzhang.markdown-all-in-one | Partial | 32/36 | 0 | ok (forced) | 240 | 32 | 0 | 80 |
| zhuangtongfa.material-theme | Partial | 10/11 | 1 | ok (onStartupFinished) | 84 | 7 | 0 | 59 |
| ziglang.vscode-zig | Partial | 166/172 | 2 | error: runtime error: Cannot read properties of undefined (reading 'getZigPath') (forced) | 160 | 0 | 0 | 69 |

54 packages; 52 started; 50 activated; 49 activated without an error shown

APIs the extensions use that the host does not provide (extensions using each):
   15  window.createTextEditorDecorationType
   15  window.createWebviewPanel
   10  window.onDidChangeTextEditorSelection
    9  window.createTreeView
    8  languages.setLanguageConfiguration
    8  workspace.onDidGrantWorkspaceTrust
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

written to a JSON file (`--json <path>`)
