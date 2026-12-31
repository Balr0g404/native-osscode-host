# Corpus run

54 popular extensions (benchmarks/corpus.txt) from Open VSX, run on Linux x86_64 with Node v24.13.0. Regenerate with `script/fetch-corpus.py` then `cargo run --release -p native-osscode-benchmarks --bin corpus -- ~/.cache/native-osscode-corpus`. 2026-10-16.

Before the fixes this run drove (stdout noise, implicit setting defaults, `setContext`): 43 activated, 33 without an error shown. After:

| extension | status | API | blockers | start | ms | cmds | errors | MB |
|---|---|---|---|---|---|---|---|---|
| aaron-bond.better-comments | Partial | 9/10 | 0 | ok (onStartupFinished) | 40 | 0 | 0 | 51 |
| alefragnani.Bookmarks | Partial | 31/37 | 2 | ok (onStartupFinished) | 45 | 35 | 0 | 54 |
| bierner.markdown-mermaid | Partial | 3/3 | 2 | ok (forced) | 34 | 0 | 0 | 51 |
| bmewburn.vscode-intelephense-client | Partial | 137/138 | 0 | ok (forced) | 67 | 3 | 0 | 77 |
| bradlc.vscode-tailwindcss | Partial | 134/136 | 0 | ok (onStartupFinished) | 62 | 2 | 0 | 56 |
| Catppuccin.catppuccin-vsc | Partial | 13/13 | 0 | ok (onStartupFinished) | 35 | 0 | 0 | 52 |
| Catppuccin.catppuccin-vsc-icons | Partial | 9/9 | 0 | ok (onStartupFinished) | 115 | 1 | 0 | 68 |
| charliermarsh.ruff | Partial | 95/95 | 0 | ok (forced) | 63 | 11 | 0 | 62 |
| christian-kohler.path-intellisense | Partial | 13/13 | 0 | ok (*) | 42 | 0 | 0 | 53 |
| DavidAnson.vscode-markdownlint | Partial | 41/43 | 0 | ok (forced) | 75 | 5 | 0 | 60 |
| dbaeumer.vscode-eslint | Partial | 95/95 | 0 | ok (onStartupFinished) | 57 | 6 | 0 | 57 |
| donjayamanne.githistory | Partial | 25/28 | 2 | ok (forced) | 63 | 34 | 0 | 63 |
| dracula-theme.theme-dracula | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| eamodio.gitlens | Partial | 115/137 | 6 | ok (onStartupFinished) | 5267 | 772 | 0 | 188 |
| EditorConfig.EditorConfig | Partial | 24/25 | 0 | ok (onStartupFinished) | 55 | 2 | 0 | 62 |
| esbenp.prettier-vscode | Partial | 29/29 | 0 | ok (onStartupFinished) | 69 | 3 | 0 | 66 |
| formulahendry.auto-rename-tag | Partial | 8/8 | 0 | ok (*) | 94 | 0 | 0 | 55 |
| foxundermoon.shell-format | Partial | 15/15 | 0 | error: runtime error: ENOENT: no such file or directory, open '/tmp/native-osscode-corpus-1895011-17/extensions/foxundermoon.shell-format-7.2.8/dist/one_ini_bg.wasm' (forced) | 46 | 0 | 0 | 52 |
| golang.go | Partial | 180/197 | 4 | ok (forced) | 345 | 122 | 0 | 102 |
| Gruntfuggly.todo-tree | Partial | 26/28 | 1 | ok (onStartupFinished) | 57 | 0 | 1 | 59 |
| hashicorp.terraform | Partial | 165/168 | 2 | ok (forced) | 139 | 39 | 0 | 86 |
| haskell.haskell | Partial | 139/140 | 1 | ok (forced) | 69 | 8 | 0 | 60 |
| humao.rest-client | Partial | 34/36 | 1 | ok (forced) | 127 | 16 | 0 | 78 |
| jnoortheen.nix-ide | Partial | 143/144 | 0 | ok (forced) | 75 | 1 | 0 | 57 |
| llvm-vs-code-extensions.vscode-clangd | Partial | 153/156 | 1 | ok (forced) | 111 | 5 | 0 | 73 |
| mads-hartmann.bash-ide-vscode | Partial | 143/143 | 0 | ok (forced) | 275 | 0 | 0 | 70 |
| mhutchie.git-graph | Partial | 27/28 | 1 | ok (*) | 69 | 10 | 0 | 67 |
| mikestead.dotenv | Compatible | 0/0 | 0 | declarative: nothing to run | | | | |
| ms-pyright.pyright | Partial | 84/84 | 0 | ok (forced) | 193 | 3 | 0 | 86 |
| ms-python.black-formatter | Partial | 143/143 | 0 | ok (forced) | 61 | 2 | 0 | 57 |
| ms-python.isort | Partial | 140/140 | 0 | ok (forced) | 62 | 2 | 0 | 57 |
| oderwat.indent-rainbow | Partial | 8/9 | 0 | ok (*) | 37 | 0 | 0 | 51 |
| PKief.material-icon-theme | Partial | 9/9 | 0 | ok (onStartupFinished) | 47 | 11 | 0 | 58 |
| redhat.ansible | Partial | 184/191 | 5 | ok (forced) | 253 | 50 | 0 | 112 |
| redhat.java | Partial | 132/136 | 2 | ok (forced) | 271 | 29 | 0 | 100 |
| redhat.vscode-xml | Partial | 108/111 | 1 | ok (forced) | 631 | 18 | 0 | 91 |
| redhat.vscode-yaml | Partial | 124/124 | 0 | ok (forced) | 88 | 2 | 0 | 80 |
| ritwickdey.LiveServer | Partial | 14/14 | 0 | ok (onStartupFinished) | 45 | 3 | 0 | 52 |
| rust-lang.rust-analyzer | Partial | 172/181 | 3 | ok (forced) | 203 | 116 | 0 | 91 |
| streetsidesoftware.code-spell-checker | Partial | 178/188 | 3 | ok (onStartupFinished) | 234 | 79 | 0 | 94 |
| stylelint.vscode-stylelint | Partial | 136/136 | 0 | ok (onStartupFinished) | 182 | 9 | 0 | 75 |
| sumneko.lua | Partial | 147/152 | 1 | ok (forced) | 101 | 9 | 0 | 72 |
| svelte.svelte-vscode | Partial | 147/149 | 0 | ok (forced) | 77 | 10 | 0 | 68 |
| tamasfe.even-better-toml | Partial | 141/141 | 0 | ok (forced) | 812 | 5 | 0 | 69 |
| timonwong.shellcheck | Partial | 56/56 | 0 | ok (forced) | 175 | 6 | 0 | 101 |
| usernamehw.errorlens | Partial | 42/47 | 0 | ok (onStartupFinished) | 42 | 18 | 0 | 55 |
| vscjava.vscode-java-debug | Partial | 69/84 | 3 | ok (forced) | 54 | 28 | 0 | 60 |
| vscode-icons-team.vscode-icons | Partial | 12/12 | 0 | ok (onStartupFinished) | 79 | 13 | 0 | 64 |
| vscodevim.vim | Partial | 36/43 | 0 | ok (onStartupFinished) | 105 | 70 | 0 | 82 |
| Vue.volar | Partial | 151/155 | 2 | error: runtime error: Cannot read properties of undefined (reading 'isActive') (forced) | 50 | 0 | 0 | 58 |
| wayou.vscode-todo-highlight | Partial | 16/21 | 0 | ok (*) | 38 | 3 | 0 | 51 |
| yzhang.markdown-all-in-one | Partial | 32/36 | 0 | ok (forced) | 118 | 32 | 0 | 80 |
| zhuangtongfa.material-theme | Partial | 10/11 | 1 | ok (onStartupFinished) | 47 | 7 | 0 | 59 |
| ziglang.vscode-zig | Partial | 161/167 | 2 | error: runtime error: Cannot read properties of undefined (reading 'getZigPath') (forced) | 96 | 0 | 0 | 69 |

54 packages; 52 started; 49 activated; 48 activated without an error shown

APIs the extensions use that the host does not provide (extensions using each):
   15  window.createTextEditorDecorationType
   15  window.createWebviewPanel
   11  window.onDidChangeTextEditorSelection
    8  languages.setLanguageConfiguration
    8  window.createTreeView
    5  window.registerTreeDataProvider
    5  workspace.onDidGrantWorkspaceTrust
    4  commands.getCommands
    4  debug.onDidTerminateDebugSession
    4  debug.startDebugging
    4  tests.createTestController
    4  window.onDidChangeWindowState
    4  window.setStatusBarMessage
    3  debug.breakpoints
    3  debug.onDidStartDebugSession
    3  lm.registerMcpServerDefinitionProvider
    3  window.registerWebviewPanelSerializer
    3  window.registerWebviewViewProvider
    3  workspace.workspaceFile
    2  debug.activeDebugSession
    2  debug.addBreakpoints
    2  debug.registerDebugAdapterDescriptorFactory
    2  debug.registerDebugAdapterTrackerFactory
    2  debug.registerDebugConfigurationProvider
    2  debug.removeBreakpoints

written to a JSON file (`--json <path>`)
