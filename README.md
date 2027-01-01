# native-osscode-host

[![CI](https://github.com/Balr0g404/native-osscode-host/actions/workflows/ci.yml/badge.svg)](https://github.com/Balr0g404/native-osscode-host/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust 1.93+](https://img.shields.io/badge/rust-1.93%2B-orange.svg)](rust-toolchain.toml)

Run VS Code extensions in any editor: no Electron, no Tauri, no VS Code.

`native-osscode-host` is a Rust library and an LSP server. It reads extension
manifests and VSIX packages, loads what extensions declare (themes, icon
themes, languages, grammars, snippets) natively, runs their code in Node or
Deno behind a `vscode` API shim, and hands the editor what they do: commands,
diagnostics, completion, formatting, code actions and two dozen other
language features, prompts, edits. An editor plugs in either as a Rust crate
(`EditorHost`) or, in any language, through the Language Server Protocol.

To see it at work in a real editor, look at
[Codoxa](https://github.com/Balr0g404/codoxa), a fork of Zed built as a proof of
concept of this library.

> **Status: experimental (0.x).** The API and the protocol will change.
> Extensions are **not sandboxed**: unless you limit them, they run with your
> full user rights, as in VS Code. Read [SECURITY.md](SECURITY.md) before
> running extensions you do not trust.

## What works today

- **Extensions with code.** Of 54 popular extensions from Open VSX
  (Prettier, ESLint, rust-analyzer, clangd, GitLens, Go, Java, Pyright, YAML,
  Tailwind, ...), 50 activate, 2 are declarative and 2 fail; details in
  [benchmarks/CORPUS-RESULTS.md](benchmarks/CORPUS-RESULTS.md). Prettier
  formats, and ESLint and YAML start their real language servers and report
  diagnostics, end to end in the tests. What an extension needs and does not
  get is reported before it runs (`compat`, below).
- **Declarative extensions** (color, file icon and product icon themes,
  languages, grammars, snippets) load without any JS runtime, following
  VS Code's own code, quirks included.
- **Editors:** [Neovim, Emacs and Kate](integrations/README.md) through
  `native-osscode-lsp`, each with a headless test. Any LSP client works for
  language features; [docs/EDITOR-PROTOCOL.md](docs/EDITOR-PROTOCOL.md) is
  all an editor needs to know.
- **Embedded in a Rust editor:** [Codoxa](https://github.com/Balr0g404/codoxa),
  a proof-of-concept fork of Zed, plugs the crates in directly: extensions
  view, palette, themes, formatting, language features, prompts. It is the
  worked example for `EditorHost`.
- **Registry:** search, download (SHA-256 and signature checked) and install from
  Open VSX or any server speaking its API.
- **Permissions** for each extension, on request: files, network, programs, as
  Node or Deno enforces them.
- **Linux, Windows and macOS**, all three in CI.

- **Webviews**, each served on a local address: in the editor if it has a web
  engine, in the browser otherwise, with nothing to write for an LSP client
  that supports `window/showDocument`.
- **Tests** that extensions find run from code lenses in any LSP client, with
  failures as diagnostics; an editor with a list of tests gets them all.
- **Debuggers** of extensions, for any client of the Debug Adapter Protocol: one
  command gives it the address of a session. The Neovim plugin makes them
  adapters of nvim-dap.
- **Source control** extensions, as a tree view: changes, message, commands and
  menus. VS Code's own Git extension (`vscode.git` on Open VSX) runs in it.

Not there yet: notebooks and custom editors exist only as objects nothing
displays; no sandbox of the system. [docs/PLAN.md](docs/PLAN.md)
is the design and the roadmap (§29 says where each milestone stands).

This project is not affiliated with or endorsed by Microsoft. "Visual Studio
Code" and "VS Code" are trademarks of Microsoft Corporation; this project
builds on the MIT-licensed Code-OSS sources and Open VSX, never on the
Visual Studio Marketplace.

## Quick start

Requirements: Rust 1.93 or later and a recent Node.js (CI uses Node 22;
Deno 2.x for the Deno runtime).

```bash
git clone https://github.com/Balr0g404/native-osscode-host
cd native-osscode-host
# A VS Code extension's command shows a message, with no VS Code involved:
cargo run -p native-osscode-testkit --bin test-editor
# What an extension needs, and what the host gives it:
cargo run -p native-osscode-compat --bin compat -- fixtures/vsix/esbenp.prettier-vscode-12.4.0.vsix
# Serve the extensions of a folder to an LSP client on stdin/stdout:
cargo run -p native-osscode-lsp -- --runtime runtimes/node/host.js --extensions-dir ~/.vscode/extensions
```

## Architecture

```text
editor ──LSP──▶ native-osscode-lsp ─┐
                                    ├─▶ ExtensionHost ──JSON Lines──▶ Node / Deno ──▶ extension code
editor (Rust) ──EditorHost trait ───┘        │                          (vscode API shim)
                                             └─▶ manifests, VSIX, themes, languages: native, no JS
```

## Layout

```text
crates/
├── native-osscode-api        EditorHost API an IDE implements (commands, window, workspace, languages, declarative contributions)
├── native-osscode-compat     Compatibility analyzer: static JS analysis (Oxc), report, `compat` CLI
├── native-osscode-core       ExtensionHost (async requests + Notifications) and DeclarativeExtension loader
├── native-osscode-languages  Language declarations and configurations, detection, grammars, snippets
├── native-osscode-lsp        LSP server (`native-osscode-lsp`) serving the extensions to any editor, Hub shared by sessions
├── native-osscode-manifest   package.json: validation, engines.vscode, activation events, classification
├── native-osscode-platform   Platform: executables, processes, user dirs per OS
├── native-osscode-protocol   JSON Lines messages + Transport trait
├── native-osscode-registry   Open VSX (or compatible) registries: search, release lookup, checked download, install
├── native-osscode-runtime    ExtensionRuntime, RuntimeCapabilities, RuntimeSession, Node, Deno
├── native-osscode-theme      Color, file icon and product icon themes → editor-agnostic data, `theme-preview` CLI
├── native-osscode-testkit    TestEditor: recording EditorHost used in end-to-end tests
├── native-osscode-vsix       VSIX: validate, safely extract, install, classify
├── native-osscode-webview    Serves an extension's webview on a local address, for a browser or a web engine
└── native-osscode-workspace  Uri, Position, Range, TextDocument, WorkspaceEdit, DocumentStore, diagnostics and provider data (M10–M11)

benchmarks/                   `compare`: Node vs Deno startup and memory (M4);
                              `corpus`: ~55 real extensions through the host (fetch them with
                              `script/fetch-corpus.py`); `lsp_latency`: what the LSP bridge adds per request

docs/                         PLAN.md (design and roadmap), EDITOR-PROTOCOL.md (what an editor implements)
integrations/                 Neovim, Emacs and Kate (through osscode-lsp-proxy), each with a headless test

script/fetch-corpus.py        Downloads the latest VSIX of each extension in benchmarks/corpus.txt from Open VSX

runtimes/
├── node/host.js                Node mini-host: shims `vscode`, speaks JSON Lines
├── deno/host.js                Deno mini-host: same shim and wire protocol, under Deno
├── shared/workspace.cjs        `vscode.workspace` shim (Uri, Range, TextDocument, events, configuration, fs) both hosts load
├── shared/ask.cjs              Questions to the person or desktop (quick pick, dialogs, showTextDocument, openExternal)
├── shared/window.cjs           `vscode.window` shim (messages, output channels, active editor, status bar)
├── shared/status.cjs           Status bar items and `withProgress`
├── shared/trees.cjs            `window.createTreeView`, `registerTreeDataProvider`: the items of the panels extensions fill
├── shared/testing.cjs          `tests.createTestController`: the tests extensions find, and their runs
├── shared/scm.cjs              `scm.createSourceControl`: source control, as a tree view
├── shared/proposed.cjs         The proposed APIs VS Code's Git extension needs, for the extensions that enable them
├── shared/debug.cjs            `vscode.debug`: configurations made ready, and adapters behind an address for the editor's debugger
├── shared/webviews.cjs         `window.createWebviewPanel`, `registerWebviewViewProvider`: the pages extensions draw
├── shared/environment.cjs      `vscode.env`, `vscode.extensions`, `version` and the ExtensionContext
├── shared/storage.cjs         An extension's state and folders (`globalState`, `globalStorageUri`, ...), kept between runs
├── shared/accepted.cjs         Calls that start an extension but are not routed to the editor yet (no-ops, listed)
├── shared/complete.cjs         The rest of the surface: terminals as headless shells, tasks, l10n, authentication, the editor's own
│                               commands, and the subsystems the editor shows nothing of (notebooks,
│                               chat) as working objects no one sees. Uses files.cjs, tasks.cjs, l10n.cjs,
│                               authentication.cjs, classes.cjs, glob.cjs, settings-defaults.cjs, command-result.cjs, stdio.cjs
├── shared/vendor/vscode-uri/   `vscode.Uri`: vscode-uri 3.2.0, unmodified (M13)
├── shared/vendor/vscode-types/ Position, Range, TextEdit, WorkspaceEdit, Diagnostic, ... from VS Code 1.140.0's
│                               extHostTypes, esbuild-bundled by `build.mjs` (M13). Kept to 41 KB on purpose:
│                               the whole of extHostTypes costs +10 MB RSS, VS Code's `Emitter` +1 MB, and
│                               `MarkdownString` +150 KB, so `EventEmitter`, `Disposable` and `MarkdownString`
│                               stay hand-written.
├── shared/types.cjs            Data classes and enums generated from vscode.d.ts (`gen-types.py` → `vscode-types.json`)
├── shared/features.cjs         The 23 language-feature providers beyond completion/hover/definition (M13), one table entry each
├── shared/language-types.cjs   Language classes with logic (DocumentSymbol, SemanticTokensBuilder, ...), ported from VS Code
└── shared/languages.cjs        `vscode.languages` shim (diagnostics, completion, hover, definition, formatting)

fixtures/
├── hello-world/                 A real (if minimal) VS Code extension
├── esm-hello-world/             Same, with an ESM (.mjs) entry point
├── npm-dependency/              Requires a vendored node_modules dependency
├── child-process/               Spawns and reads output from a child process
├── worker-threads/              Spawns a worker_threads.Worker
├── module-hooks/                Registers its own require.extensions hook
├── native-addon/                Requires a compiled N-API addon (build first, see below)
├── slow-command/                Commands answering fast, late, or never (timeouts/cancellation)
├── declarative-theme/           A color theme with no code at all
├── declarative-language/        A language, grammars and snippets, with VS Code's edge cases
├── eslint-project/              A workspace with ESLint installed, for the real ESLint extension (`npm ci` first)
├── workspace-docs/              Reports vscode.workspace documents, events and applyEdit (M10)
├── api-surface/                 findFiles, watchers, tasks, terminals, l10n, authentication, prompts, accepted subsystems
├── extension-storage/           Keeps values in globalState, workspaceState and secrets, and reports them
├── workspace-contains/          Activates on `workspaceContains:**/*.marker`
├── language-features/           Diagnostics and completion/hover/definition/formatting providers (M11)
├── language-ini/                VS Code's Ini language extension (see its README)
├── file-icon-theme/             VS Code's Seti file icon theme (see its README)
├── product-icon-theme/          The Fluent Icons product icon theme (see its README)
├── browser-only/                A web extension (`browser`, no `main`)
├── localized/                   Manifest strings from package.nls*.json
├── manifests/                   Unmodified manifests of 5 published extensions (see its README)
└── vsix/                        Unmodified published VSIX: Catppuccin, Prettier, YAML, ESLint (see its README)
```

## Running the demo

```bash
cargo run -p native-osscode-testkit --bin test-editor
```

This locates `node` through the `Platform`, launches `runtimes/node/host.js`
through the `NodeRuntime`, loads `fixtures/hello-world`, executes its
`helloWorld.sayHello` command, and prints the `window.showInformationMessage`
call the extension made, as received by the `TestEditor` — with no VS Code
and no Electron involved. The same scenario also runs under `DenoRuntime`
(see `crates/native-osscode-testkit/tests/deno_hello_world.rs`); requires a
`deno` binary on `PATH`.

Neither runtime is a sandbox. An extension runs with the person's full rights
unless the editor limits it (`with_permissions`, `native-osscode-lsp
--permissions`): the files it may read and write, the network, and starting
programs, as Node's permission model or Deno enforces them. One that may start
programs, as most language servers' extensions must, is not limited in fact.
Their `RuntimeCapabilities` say so (`permissions: Partial`,
`sandbox: Unsupported`). See [SECURITY.md](SECURITY.md).

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md). In short:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npx prettier --check "runtimes/**/*.{js,cjs,mjs}" "fixtures/**/*.{js,mjs,cjs}"
ruff format --check . && ruff check .
```

Tests that need Deno, the compiled native addon or `npm ci` in
`fixtures/eslint-project` skip themselves, saying why, when it is missing;
CI sets `OSSCODE_REQUIRE_ALL=1` so that none is skipped there.

The JavaScript and Python formats are set by `.prettierrc.json` and
`ruff.toml`.

The full suite needs a `node` binary and a `deno` binary on `PATH` (a recent
Node.js and Deno 2.x; neither mini-host has dependencies of its own).
CI (`.github/workflows/ci.yml`) runs the same checks on Linux, Windows, and
macOS, plus a build with the minimum Rust version.

`fixtures/native-addon` also needs to be compiled once before its tests can
pass (it is a real N-API addon, so the compiled `.node` binary is
platform/architecture/Node-ABI specific and is never committed):

```bash
cd fixtures/native-addon && npx --yes node-gyp rebuild
```

This requires a C/C++ toolchain and Python 3 (already present on
GitHub-hosted runners; on Linux, `build-essential`+`python3` or
equivalent).

## Manifests

`native-osscode-manifest` reads an extension's `package.json` without
running any of its code, and follows VS Code's own rules rather than
approximating them — its `engines.vscode` checks run VS Code's test table
(255 cases) verbatim:

- validation errors and warnings of VS Code's `validateExtensionManifest`;
- `engines.vscode` compatibility (`^`, `>=`, `x`, date-stamped pre-releases);
- `package.nls.json` / `package.nls.<locale>.json` placeholder resolution;
- activation events, including those implied by contributed commands and
  languages (other implicit sources, e.g. views, are not derived yet);
- the declarative / executable / hybrid classification of docs/PLAN.md §5.

`package.json` and message bundles are read up to 16 MiB each, never
further: a larger manifest is refused, a larger bundle ignored like an
unreadable one.

It is checked against the manifests of Prettier, ESLint, YAML, Catppuccin
and vscode-icons (`fixtures/manifests`). Known differences from VS Code:
language-pack translations are not supported; a localized command title
keeps only its translation (not VS Code's `{ value, original }` pair);
`main`/`browser` paths with backslashes are flagged as leaving the
extension folder on every OS, not just Windows; product dates are UTC
only; and a web-only extension (`browser`, no `main`) is refused by the
desktop runtimes instead of being silently skipped.

## Installing VSIX packages

`native-osscode-vsix` installs a `.vsix` the way VS Code's `install(vsix)`
does: manifest read from `extension/package.json` and validated,
`engines.vscode` checked against a product version when one is given,
`extension/` extracted into a hidden temporary folder then renamed to
`<publisher.name>-<version>`, and the result classified (declarative
extensions need no JS runtime). A VSIX is treated as untrusted, and the
installer is stricter than VS Code wherever VS Code would let a crafted
package reach outside its folder:

- `publisher` and `name` must be identifiers — VS Code joins them into the
  install path unchecked, so `"publisher": "./../x"` could delete or write
  a folder elsewhere;
- entry names that could escape are refused (as VS Code's zip library
  does), and so are two entries landing on the same file (e.g.
  `extensionpackage.json` next to `extension/package.json`, which VS Code
  extracts onto the same `package.json`) and names Windows cannot hold, on
  every OS;
- the file stays open from validation to extraction, and the extracted
  manifest must match the validated one;
- symbolic links are written as plain files, permissions go through the
  umask, the manifest read is capped at 16 MiB, entry count and extracted
  size are bounded by what is actually written;
- a replaced version is moved aside, and only removed once the new one is
  fully extracted, checked and renamed into place — it is put back if that
  last rename fails — and nothing is left behind on failure;
- an existing folder is only kept (`IfInstalled::Keep`) if it holds this
  very extension and version; anything else there is reinstalled.

## Compatibility analysis

```bash
cargo run -p native-osscode-compat --bin compat -- fixtures/hello-world
cargo run -p native-osscode-compat --bin compat -- --json some-extension.vsix
cargo run -p native-osscode-compat --bin compat -- --vscode-version 1.90.0 some-extension.vsix
```

`native-osscode-compat` says, without running an extension, what it needs
and what this host gives it today (docs/PLAN.md §12–15). Its code is parsed with
[Oxc](https://oxc.rs) from the `main` entry point through every local file
and bundled package; `vscode` API uses are found through `require`/`import`,
destructuring, aliases, bundler interop and webpack module tables, with
scope resolution, and checked against VS Code's own `vscode.d.ts` (pinned in
`crates/native-osscode-compat/vscode-api/`). The report keeps docs/PLAN.md §13's
axes separate — API coverage, runtimes, platforms (including the targets of
shipped `.node` binaries), contributions, blockers, analysis confidence —
and its status favours critical dependencies over a global score: an
extension that registers a notebook or a custom editor the host cannot
provide is `PARTIAL / BLOCKED` whatever its coverage; so is one the host
can never activate, one depending on built-in VS Code extensions, or one
using proposed APIs. Code the analysis cannot see — worker scripts, child
processes, non-JavaScript files, other extensions it depends on, a
`vscode` module only passed around — lowers its confidence, and a status
is only `COMPATIBLE` when nothing was hidden. Platforms are OS + CPU pairs
(docs/PLAN.md §31), checked against the targets of shipped `.node` binaries.

Declarative extensions — themes, icon themes, languages, grammars,
snippets — come out `COMPATIBLE`: the host loads them natively (below).
Extensions with code mostly come out `PARTIAL`: the shim covers the
`vscode` API they call (the report counts it), but the subsystems an
editor would have to draw — notebooks, chat — are only
accepted, so the report never claims more than that. Runtime
observation (§12 C) comes with the compatibility database (M20).

## Themes

```bash
cargo run -p native-osscode-theme --bin theme-preview -- fixtures/vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix
cargo run -p native-osscode-theme --bin theme-preview -- --json fixtures/declarative-theme
cargo run -p native-osscode-theme --bin theme-preview -- fixtures/file-icon-theme fixtures/product-icon-theme
```

`native-osscode-theme` loads a color theme the way VS Code does
(`colorThemeData.ts`), without Node or Deno: JSONC, the `include` chain,
`"default"` to drop an inherited color, invalid colors drawn red,
`tokenColors` inline or from a `.tmTheme` plist, and the old `settings`
format. Token rules are resolved by a port of vscode-textmate's theme trie
(scope specificity, parent scopes, `>`), tested against vscode-textmate's
own cases; the default token style is VS Code's, built from
`editor.foreground`/`editor.background`. Theme files are untrusted input:
every path they reference must stay inside the extension (symlinks and
drive letters included), and file size, `include` depth, property list
nesting, scope depth and selector count are bounded rather than left to
exhaust memory or the stack.

An `EditorTheme` is what an editor gets: ~100 slots (editor, gutter,
diagnostics, window parts, widgets, terminal ANSI colors) filled from VS
Code color ids, tree-sitter-style highlight names (`keyword`, `string`,
`function.builtin`, ...) resolved through TextMate scopes, and a coverage
count. `theme-preview` prints it with 24-bit color swatches. Catppuccin
Mocha maps 101 of its 564 color ids: the rest style VS Code surfaces an
editor may not have (notebooks, SCM graphs, chat, ...), and are listed in
`coverage.unmapped` rather than guessed at.

File icon themes follow VS Code, quirks included. VS Code turns one into
CSS and lets the browser's cascade pick an icon; `FileIconTheme` keeps the
rules VS Code would write and applies the cascade itself (most specific
selector first, the later rule on a tie — in JavaScript's property order —
each property on its own), for files, folders open or not, root folders,
parent folders, languages, and light/high-contrast variants, with glyphs
decoded as CSS does (`"\\E001"` is U+E001). It was checked against VS
Code's own style sheet code running in Chromium: no difference over 18,000
queries on Seti, Material Icon Theme and vscode-icons and 1,200 random
themes, including those VS Code fails to load (it must fail here too).
The differences left are on malformed themes and listed in
`file_icon_theme.rs`; the main one is deliberate: a path leaving the
extension fails the theme, where VS Code only warns. A query takes about
1.5 µs (Material Icon Theme, 12,000 rules), and a theme's keys cost memory
in proportion to their length, not their number of dots.

Product icon themes resolve through VS Code's icon registry (generated
from its sources: which icon each of its ~370 registered icons defaults
to), so a theme that styles `files` styles the explorer view.
The table is regenerated with
`crates/native-osscode-theme/scripts/generate_icon_registry.py`.
`NativeProductIcon` names 104 icons of an editor's own UI (views, actions,
find widget, debugging, symbols...) and `coverage()` says how many a theme
styles. Icons that extensions register themselves (`contributes.icons`)
are not in the registry yet.

## Languages, grammars and snippets

`native-osscode-languages` loads the rest of what VS Code extensions
declare for languages, again following VS Code's code rather than its
documentation (validation messages included):

- `contributes.languages` and their `language-configuration.json`
  (comments, brackets, auto-closing and surrounding pairs, word pattern,
  indentation, folding, on-enter rules — each invalid part dropped with
  the warning VS Code logs);
- `LanguageRegistry`: declarations merged across extensions as
  `languagesRegistry.ts` does (names, aliases, MIME types, primary
  declaration), and a file's language detected from its name, a
  `filenamePatterns` glob, its extension or its first line, with VS Code's
  priorities;
- `contributes.grammars`: validated, with the TextMate grammar (JSON or
  property list) handed as data to the editor's own tokenizer;
- `contributes.snippets`: snippet files parsed in their key order
  (prefix lists, body arrays, old nested layout, `.code-snippets` scopes,
  `include`/`exclude`), and the snippets a language gets.

It is checked against VS Code's own Ini extension (`fixtures/language-ini`)
and a fixture built from VS Code's edge cases
(`fixtures/declarative-language`). Known differences: regular expressions
are JavaScript ones and are kept as written for the editor to compile —
only `firstLine` is compiled here, with Rust's `regex`, and skipped if it
uses syntax that crate lacks; a syntax error fails a snippet file, where
VS Code's lenient parser keeps what it could read; and a grammar file is
read when loaded, not when a document first needs it.

## Declarative extensions in the editor

`native_osscode_core::DeclarativeExtension` loads every declarative
contribution of an installed extension and `apply` hands them to the
editor's `EditorHost::contributions()` — languages first, then grammars,
snippets and themes (translated into `EditorTheme` slots) — without
starting Node or Deno. A contribution that fails to load is reported and
the others still load. A hybrid extension (Catppuccin: themes plus code)
gets its themes this way and its code from an `ExtensionHost`. An editor
that does not override `contributions()` ignores them; `TestEditor`
records them and detects languages, which is how
`crates/native-osscode-testkit/tests/declarative.rs` installs the
Catppuccin VSIX and VS Code's Ini extension end to end.

## Benchmarks

```bash
cargo run -p native-osscode-benchmarks --bin compare
```

Launches `fixtures/hello-world` under Node and then Deno, times launch to
activation, and reads each process's RSS right after — a first measurement
(docs/PLAN.md §38: no optimization without measurement), not a target or a
claim that either runtime is faster in general.

## Async API

`ExtensionHost` requests (`activate`, `execute_command`) return plain
`Future`s that run on any executor — no tokio or other async runtime is
required, so the host fits the editor's own executor (GPUI's, for Zed).
Several requests can be in flight at once, dropping a request's future
cancels it, and each request has a timeout (`set_request_timeout`, 30 s by
default). The host is `Send + Sync` with `&self` methods throughout
(`shutdown` included), so it can live in an `Arc` shared with spawned
tasks. Nothing it does blocks the caller's executor: sending only queues
the message for a writer thread, and a runtime that stops reading its stdin
cannot freeze the editor (docs/PLAN.md §3). What the extension does arrives through the separate
`Notifications` stream, which the editor consumes on its own thread —
`Notifications::dispatch_ready(&editor)` applies what was received so far
to an `EditorHost`, at most 64 notifications per call (it returns `true`
when more may be waiting), so a flooding extension cannot hold the editor's
thread. Nothing grows without bound: a line from the runtime is capped at
1 MiB (a longer one is skipped and reported), and the queues between the
runtime, the host and the editor are bounded — when the editor falls
behind, the host stops reading the runtime, whose writes then block,
instead of buffering. `native-osscode-testkit`'s `TestHost` is a blocking
wrapper over all this for tests.

## Dependencies and licenses

`cargo deny check` (configuration in `deny.toml`, run in CI) refuses
dependencies with a known vulnerability (RustSec), from outside crates.io,
or under a license incompatible with distributing this project as MIT OR
Apache-2.0 (MIT, Apache-2.0, BSL-1.0, Unicode-3.0, Unlicense, Zlib).
[`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md) consolidates the
notices: material taken from VS Code, the test fixtures' provenance, and
the license of every Rust crate compiled into the host. Its crate part is
generated by `cargo-about` (`about.toml`, `about.hbs`; CI fails if it is
out of date):

```bash
cargo fetch
cargo about generate --offline --fail -o THIRD_PARTY_NOTICES.md about.hbs
```

## Contributing and security

Contributions are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md). Report vulnerabilities privately, as
[SECURITY.md](SECURITY.md) explains. Changes are listed in
[CHANGELOG.md](CHANGELOG.md).

## License

Licensed under either of [Apache License, Version 2.0](./LICENSE-APACHE) or
[MIT license](./LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this project by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
