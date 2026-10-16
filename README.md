# native-osscode-host

Runtime/bridge for running VS Code extensions outside of VS Code/Electron —
without depending on Electron, Tauri, or VS Code as the GUI. See
[`PLAN.md`](./PLAN.md) for the full architecture and roadmap.

This repository currently implements **M0** through **M8** from the roadmap
(`PLAN.md` §29, §39 steps 1–16): a Rust workspace, a JSON Lines wire
protocol, a Node "mini-host" that loads a real VS Code extension, an
end-to-end Hello World scenario tested on Linux, Windows and macOS, the core
abstractions (`Platform`, `Transport`, `ExtensionRuntime`,
`RuntimeCapabilities`, `EditorHost`) the next runtimes and editors plug
into, a second runtime — Deno — running the same Hello World scenario
through those abstractions, dedicated fixtures exercising ESM entry
points, npm dependencies, `child_process`, `worker_threads`, module hooks,
and a native (N-API) addon under both runtimes so every
`RuntimeCapabilities` claim in `node.rs`/`deno.rs` is backed by a real run,
a startup/RAM comparison between the two runtimes, a real RPC protocol
(request IDs, responses, notifications, per-request timeouts,
cancellation) behind an async API, and extension manifests read without
running any JS: validated, localized and classified as VS Code does it —
installed from VSIX packages, and analyzed for compatibility before they
run. What extensions declare without code — color, file icon and product
icon themes, languages, grammars and snippets — loads natively, with no
JS runtime, and reaches the editor through `EditorHost`.

## Layout

```text
crates/
├── native-osscode-api        EditorHost API an IDE implements (commands, window, workspace, languages, declarative contributions)
├── native-osscode-compat     Compatibility analyzer: static JS analysis (Oxc), report, `compat` CLI
├── native-osscode-core       ExtensionHost (async requests + Notifications) and DeclarativeExtension loader
├── native-osscode-languages  Language declarations and configurations, detection, grammars, snippets
├── native-osscode-manifest   package.json: validation, engines.vscode, activation events, classification
├── native-osscode-platform   Platform: executables, processes, user dirs per OS
├── native-osscode-protocol   JSON Lines messages + Transport trait
├── native-osscode-runtime    ExtensionRuntime, RuntimeCapabilities, RuntimeSession, Node, Deno
├── native-osscode-theme      Color, file icon and product icon themes → editor-agnostic data, `theme-preview` CLI
├── native-osscode-testkit    TestEditor: recording EditorHost used in end-to-end tests
├── native-osscode-vsix       VSIX: validate, safely extract, install, classify
└── native-osscode-workspace  Uri, Position, Range, TextDocument, WorkspaceEdit, DocumentStore, diagnostics and provider data (M10–M11)

benchmarks/                   `compare`: Node vs Deno startup and memory (M4);
                              `corpus`: ~55 real extensions through the host (fetch them with
                              `script/fetch-corpus.py`); `lsp_latency`: what the LSP bridge adds per request

script/fetch-corpus.py        Downloads the latest VSIX of each extension in benchmarks/corpus.txt from Open VSX

runtimes/
├── node/host.js                Node mini-host: shims `vscode`, speaks JSON Lines
├── deno/host.js                Deno mini-host: same shim and wire protocol, under Deno
├── shared/workspace.cjs        `vscode.workspace` shim (Uri, Range, TextDocument, events, configuration, fs) both hosts load
├── shared/ask.cjs              Questions to the person or desktop (quick pick, dialogs, showTextDocument, openExternal)
├── shared/window.cjs           `vscode.window` shim (messages, output channels, active editor, status bar)
├── shared/environment.cjs      `vscode.env`, `vscode.extensions`, `version` and the ExtensionContext
├── shared/accepted.cjs         Calls that start an extension but are not routed to the editor yet (no-ops, listed)
├── shared/complete.cjs         The rest of the surface: terminals as headless shells, tasks, l10n, authentication, the editor's own
│                               commands, and the subsystems the editor shows nothing of (tree views, webviews, SCM, tests,
│                               debug, notebooks, chat) as working objects no one sees. Uses files.cjs, tasks.cjs, l10n.cjs,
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

Neither runtime isolates an extension yet. Deno is launched with unscoped
`--allow-read --allow-run --allow-env --allow-ffi`: only file writes and
the network are denied, and a subprocess or native code escapes even that.
Its `RuntimeCapabilities` say so (`permissions: Partial`,
`sandbox: Unsupported`) until per-extension permissions land (M21).

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npx prettier --check "runtimes/**/*.js" "fixtures/**/*.{js,mjs}"
ruff format --check . && ruff check .
```

The JavaScript and Python formats are set by `.prettierrc.json` and
`ruff.toml`.

Requires a `node` binary and a `deno` binary on `PATH` (any recent Node.js
and Deno 2.x work; neither mini-host has dependencies of its own). CI
(`.github/workflows/ci.yml`) runs the same checks on Linux, Windows, and
macOS.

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
- the declarative / executable / hybrid classification of PLAN.md §5.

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
and what this host gives it today (PLAN.md §12–15). Its code is parsed with
[Oxc](https://oxc.rs) from the `main` entry point through every local file
and bundled package; `vscode` API uses are found through `require`/`import`,
destructuring, aliases, bundler interop and webpack module tables, with
scope resolution, and checked against VS Code's own `vscode.d.ts` (pinned in
`crates/native-osscode-compat/vscode-api/`). The report keeps PLAN.md §13's
axes separate — API coverage, runtimes, platforms (including the targets of
shipped `.node` binaries), contributions, blockers, analysis confidence —
and its status favours critical dependencies over a global score: an
extension that registers a formatter or creates a WebView the host cannot
provide is `PARTIAL / BLOCKED` whatever its coverage; so is one the host
can never activate, one depending on built-in VS Code extensions, or one
using proposed APIs. Code the analysis cannot see — worker scripts, child
processes, non-JavaScript files, other extensions it depends on, a
`vscode` module only passed around — lowers its confidence, and a status
is only `COMPATIBLE` when nothing was hidden. Platforms are OS + CPU pairs
(PLAN.md §31), checked against the targets of shipped `.node` binaries.

Declarative extensions — themes, icon themes, languages, grammars,
snippets — come out `COMPATIBLE`: the host loads them natively (below).
Every real extension with code tried comes out `PARTIAL` or
`UNSUPPORTED`: the `vscode` shim only implements `commands.registerCommand`
and `window.showInformationMessage`, there is no command palette, and no
runtime resolves `import ... from 'vscode'` in an ES module (Prettier's
case) — the report says exactly which, and that is the work of M10–M12. Runtime observation (§12 C) comes
with the compatibility database (M20).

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
(PLAN.md §38: no optimization without measurement), not a target or a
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
cannot freeze the editor (PLAN.md §3). What the extension does arrives through the separate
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

License checks (PLAN.md §9): `cargo deny check licenses bans sources`
(configuration in `deny.toml`, also run in CI) only lets in licenses
compatible with distributing this project as MIT OR Apache-2.0 (MIT,
Apache-2.0, BSL-1.0, Unicode-3.0, Unlicense, Zlib).
[`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md) consolidates the
notices: material taken from VS Code, the test fixtures' provenance, and
the license of every Rust crate compiled into the host. Its crate part is
generated by `cargo-about` (`about.toml`, `about.hbs`; CI fails if it is
out of date):

```bash
cargo fetch
cargo about generate --offline --fail -o THIRD_PARTY_NOTICES.md about.hbs
```

## License

Licensed under either of [Apache License, Version 2.0](./LICENSE-APACHE) or
[MIT license](./LICENSE-MIT) at your option.
