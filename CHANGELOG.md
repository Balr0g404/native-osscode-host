# Changelog

All notable changes to this project are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html): while at 0.x, a
minor version may break the API or the protocol.

## [Unreleased]

### Added

- **Text editor decorations**: `window.createTextEditorDecorationType` and
  `TextEditor.setDecorations` reach the editor, through
  `EditorHost::decorations` or, over LSP, `osscode/decorationType` and
  `osscode/decorations`. Calling `setDecorations` used to throw. The Neovim
  integration draws them.
- An LSP client can say which editor is active
  (`osscode/didChangeActiveEditor`): extensions see it as
  `window.activeTextEditor`.
- `TextEditor.options` and `TextEditor.visibleRanges` (the whole document).
- **The cursor and the selection**: the editor reports them
  (`ExtensionHost::set_selections` or, over LSP, `osscode/didChangeSelection`),
  and extensions read `TextEditor.selection` and `selections` and hear
  `window.onDidChangeTextEditorSelection`. Assigning them moves the cursor
  (`Ask::Select`, the `select` question). They used to be a range that stayed
  at the start of the document. The Neovim integration does both.
- An editor that runs the `Hub` in its own process reports its editors and
  cursors with `Hub::set_editors` and `Hub::set_selections`.
- **Tree views**: `window.createTreeView` and `registerTreeDataProvider` reach
  the editor, through `EditorHost::trees` and `ExtensionHost::tree_children`
  or, over LSP, `osscode/treeView` and the messages around it. They used to be
  objects nothing displayed. `onView:` activation, implied by
  `contributes.views` (`Manifest::views`), is supported. The Neovim integration
  shows them (`:OsscodeViews`).
- **Menus of tree views, and `when` clauses**: `native-osscode-manifest` reads
  and evaluates them as VS Code does, look-around in their regular expressions
  included (`when::When`, `menus::Menus`). Over LSP, `osscode/treeMenu` gives
  the entries to show, and a view says whether it is `visible`. An editor that
  runs the `Hub` itself calls `Hub::declare` and `Hub::tree_menu`.
- **`TextDocument.getWordRangeAtPosition`**: it did not exist, and the hovers
  and completions that call it failed. Words are VS Code's, or those of the
  `wordPattern` the extension declares for the language.
- `languages.setLanguageConfiguration` reaches the editor:
  `LanguageHost::set_language_configuration` or, over LSP,
  `osscode/languageConfiguration`. Neovim takes from it how to comment a line.
- **Extensions run each other's commands**: `commands.executeCommand` of a
  command another extension has runs it there, starting that extension if need
  be; it used to fail with "not found". An error comes back as one, and a `Uri`
  given as an argument arrives as one. `getCommands` lists every extension's
  commands. Embedders get `Ask::Commands`, and may answer with
  `Answer::Failed`.
- **The status bar and progress**: `window.createStatusBarItem`,
  `setStatusBarMessage` and `withProgress` reach the editor, through
  `EditorHost::status` or, over LSP, `osscode/statusItem` and LSP's own
  `$/progress`, which can be cancelled. Nothing used to be shown. Neovim has
  the items for its status line, and `:OsscodeStatus`.
  `native_osscode_core::Notification` is no longer `Eq`.
- The `setContext` command reaches the editor (`CommandHost::set_context`).
- **Webviews**: `window.createWebviewPanel` and `registerWebviewViewProvider`
  show their pages, with their files, messages, state and command links. They
  used to be objects nothing displayed. The new crate `native-osscode-webview`
  serves each on a local address, which the LSP server has the client open in
  the browser (`window/showDocument`) or gives to an editor that has a web
  engine (`osscode/webview`). Embedders implement `EditorHost::webviews`.
- **Tests**: what `tests.createTestController` finds can be run. Nothing used
  to run it. Over LSP, each test has a code lens, a failure is a diagnostic and
  a run is a progress that can be cancelled; an editor with a list of tests
  gets them with `osscode/tests` and the messages around it. Embedders
  implement `EditorHost::testing` and call `ExtensionHost::run_tests`. What
  tests print is no longer sent to an output channel named after them.
- **Debugging**: the debuggers extensions bring run, in any editor with a client
  of the Debug Adapter Protocol. `ExtensionHost::start_debug_session` or, over
  LSP, the command `osscode.debug.start` makes a configuration ready as VS Code
  does (configuration providers, variables) and gives the address of the
  session. Extensions see the sessions, their events and breakpoints, and start
  some themselves (`Ask::StartDebugging`, `osscode/startDebugging`). `vscode.debug`
  used to accept everything and do nothing. With nvim-dap, the Neovim
  integration has an adapter for each. Under Deno, an extension that declares a
  debugger may use the network of this machine (`127.0.0.1`), and only it.
- **Source control**: what `scm.createSourceControl` lists is a tree view,
  `osscode.scm`, in any editor that shows them, with the message, the command
  that commits, and the menus `scm/title`, `scm/resourceGroup/context` and
  `scm/resourceState/context`. It used to be an object nothing displayed.
- **VS Code's own Git extension runs** (`vscode.git` and `vscode.git-base` of
  Open VSX): its changes, staging, commits and branches, in the source control
  view. The proposed APIs it needs are there for the extensions that enable them
  (`enabledApiProposals`), and for no other.
- **Signatures of Open VSX are checked**: an extension is not installed unless
  it has the signature the registry publishes for it. `Installed::signing_key`
  says with which key, and `install_signed` can refuse what has no signature.
  `Installed::signature_checked` used to be always `false`.
- **Permissions for each extension**: the files it may read and write, the
  network, and starting programs (`with_permissions` on `NodeRuntime` and
  `DenoRuntime`, `native-osscode-lsp --permissions <file>`). Node or Deno
  enforces them; an extension whose limits cannot be enforced is not started.
  This is not a sandbox: see [SECURITY.md](SECURITY.md).
- `native-osscode-lsp --deno` runs the extensions with Deno. `ServerConfig` has
  two more fields, `runtime` and `permissions`.

### Fixed

- LSP: the edits, actions and renames of extensions that create, rename or
  delete files are sent to the clients that make them
  (`workspace.workspaceEdit.resourceOperations`). They used to be dropped for
  all. The contents given to `WorkspaceEdit.createFile` are no longer lost.
- An extension folder can be given by a relative path (`--extension`,
  `ExtensionHost::launch`): the extension did not start.
- `workspace.fs.readFile` gives a `Buffer`, as VS Code does. Extensions that
  call its `toString()`, as the Go extension on `go.mod`, got numbers.
- `vscode.diff` opens the changed file in an editor that compares none; it was
  an error.
- Neovim: showing a document that is already in the window no longer reads it
  again, nor fails when it has unsaved changes, and its selection is right on
  lines with characters of more than one byte.
- LSP: a document the client shows before it opens it, or opens again, is the
  extensions' active editor once it is open. They used to have none.
- Extensions whose classes were compiled to ES5 can extend `TreeItem`,
  `CodeLens`, `ThemeIcon` and the other classes VS Code allows it for. They
  used to fail with "cannot be invoked without 'new'".
- The command `<view>.focus` shows a tree view.
- The compatibility report no longer lists
  `workspace.onDidGrantWorkspaceTrust` as missing: the host already fired it.

## [0.1.0] - 2026-12-31

First public release.

### Added

- **Extension runtimes**: Node (reference) and Deno mini-hosts behind a
  `vscode` API shim, over a JSON Lines protocol with request IDs, timeouts and
  cancellation, driven by an async, executor-agnostic `ExtensionHost`.
- **`vscode` API**: commands, workspace and documents, configuration,
  diagnostics, completion, hover, definition, formatting and 23 other
  language-feature providers, `execute*Provider` commands, prompts (input
  boxes, quick picks, messages with buttons, dialogs), the clipboard, file
  watchers, `findFiles`, tasks, headless terminals, `l10n`,
  `authentication`, Workspace Trust; tree views, WebViews, SCM, testing,
  debugging, notebooks and chat as accepted objects nothing displays.
- **Extension state**: `globalState`, `workspaceState` and the storage folders
  are kept from one run to the next, in the person's data directory or where
  the editor says (`with_storage`, `native-osscode-lsp --storage-dir`).
  `secrets` last one session.
- **Manifests** read and validated as VS Code does (`engines.vscode`,
  localization, activation events, declarative / executable / hybrid
  classification), including `workspaceContains:` activation.
- **VSIX** install, stricter than VS Code against crafted packages.
- **Compatibility analyzer** (`compat`): static analysis of an extension's
  code with Oxc against VS Code's `vscode.d.ts`, with blockers and confidence.
- **Declarative extensions** without a JS runtime: color, file icon and
  product icon themes (`theme-preview`), languages, grammars, snippets.
- **Registry**: Open VSX, or any server speaking its API: search, details,
  SHA-256-checked download and install.
- **LSP server** (`native-osscode-lsp`) serving the extensions' language
  features to any LSP editor, with the `osscode/ask` extension for prompts, a
  `Hub` shared by several sessions, and a socket relay; integrations for
  Neovim, Emacs and Kate.
- **Benchmarks**: Node vs Deno startup and memory, LSP latency, and a corpus
  of 54 real extensions.

### Fixed

- Formatting and the other language features no longer fail with "unknown
  provider" when an extension replaces its provider while a request is on its
  way, as Prettier does when the active editor changes.

### Security

- Extension storage is no longer at a fixed path in the shared temporary
  directory, where another user of the machine could plant files.
- `vscode.workspace.isTrusted` is no longer always `true`: the editor states
  it (`ExtensionHost::set_workspace_trusted`, `native-osscode-lsp
  --untrusted`), and `onDidGrantWorkspaceTrust` fires when trust is granted.
- `serde_json` updated to 1.0.157 (RUSTSEC-2026-0650: stack overflow when
  parsing untrusted input, which LSP clients and runtimes send) and `zip` to
  9.9 (RUSTSEC-2026-0367 and others; the host's own extraction was not
  affected, as it masks permission bits and never creates symbolic links).
- CI fails on any RustSec advisory affecting a dependency.

[Unreleased]: https://github.com/Balr0g404/native-osscode-host/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/Balr0g404/native-osscode-host/releases/tag/v0.1.0
