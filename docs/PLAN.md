# Plan — native IDE + VS Code extension runtime

This is the design document and roadmap of `native-osscode-host`. Code
comments refer to its sections (`§12`) and milestones (`M7`). Section
numbers are stable: new material is appended, never renumbered. The
current state of each milestone is in [§29](#29-roadmap).

## 1. Goal

Build two separate projects.

### A. `native-osscode-host`

A standalone runtime/bridge that lets a native editor run and/or interpret
VS Code extensions without depending on Electron, Tauri or VS Code as the
user interface.

```text
VS Code extension
        │
        ▼
Manifest + Compatibility Analyzer
        │
   ┌────┼───────────────┐
   ▼    ▼               ▼
Native  Node/Deno/Edge  Hybrid
loader  runtime         handling
        │
        ▼
native-osscode-host
        │
        ▼
EditorHost API
        │
   ┌────┴────┐
   ▼         ▼
  Zed     other IDE
```

### B. Native IDE

The first complete client of `native-osscode-host`, initially based on a
fork of Zed:

* Rust;
* GPUI;
* GPU rendering;
* low memory use;
* excellent responsiveness;
* VS Code extension compatibility;
* Linux, Windows and macOS;
* no Electron;
* no Tauri;
* no WebView as the foundation of the UI.

---

# 2. Target platforms

Supported from the start:

```text
Linux
Windows
macOS
```

Linux is the main development platform at first, but no architectural
choice may rule out Windows or macOS.

Abstract away:

```text
IPC
process spawning
process lifecycle
paths
temporary directories
user directories
environment
signals
permissions
executable discovery
```

Never assume:

* Bash;
* `/home/...`;
* `/tmp`;
* `/` as the separator;
* x86_64 only.

---

# 3. Core performance principle

The extension runtime must never be on the critical path:

```text
Keyboard
  ↓
Rust buffer
  ↓
GPUI
  ↓
GPU
  ↓
Screen

       └── async → Extensions
```

A slow or stuck extension must not slow down:

* typing;
* scrolling;
* navigation;
* rendering;
* buffers.

---

# 4. Overall architecture

```text
┌───────────────────────────────┐
│        Rust IDE / Zed         │
│ buffers / Git / LSP / DAP     │
│ terminal / workspace / UI     │
└──────────────┬────────────────┘
               │
         EditorHost API
               │
┌──────────────▼───────────────────────┐
│          native-osscode-host         │
│                                      │
│ Manifest Analyzer                    │
│ Compatibility Analyzer               │
│ Declarative Extension Loader         │
│ VSIX                                 │
│ protocol / types / lifecycle         │
│ capabilities / runtime manager       │
│ platform abstraction                 │
└──────────────┬───────────────────────┘
               │
      ExtensionRuntime
               │
      ┌────────┼────────┐
      ▼        ▼        ▼
    Node      Deno    Edge.js
```

---

# 5. Kinds of extensions

Every extension is classified before activation.

## Declarative

No JS runtime needed.

Examples:

```text
Color Themes
File Icon Themes
Product Icon Themes
TextMate grammars
Snippets
Language declarations
some configuration
```

Pipeline:

```text
VSIX
 ↓
Manifest
 ↓
Native loader
 ↓
IDE
```

Benefits:

* no runtime memory;
* no JS activation;
* high compatibility;
* excellent performance.

## Executable

Needs:

```text
main / browser
```

and therefore:

```text
Node
Deno
or Edge.js
```

## Hybrid

Combines declarative contributions and executable code.

The declarative parts should stay native as much as possible.

---

# 6. Role of the runtimes

## Node

Reference runtime:

* maximum compatibility;
* behaviour close to VS Code;
* debugging oracle;
* permanent fallback;
* can reuse components of Code-OSS.

## Deno

First alternative runtime:

* V8;
* good Node compatibility;
* CommonJS / ESM / npm;
* Node-API;
* native permissions;
* good performance;
* sandboxing.

May become the preferred runtime if tests justify it.

## Edge.js

Experimental runtime:

* Node compatibility as a goal;
* WASM/WASIX sandbox;
* strong isolation;
* potentially low overhead.

Integrated only if mature enough and cross-platform.

## Bun

Not planned.

---

# 7. Runtime compatibility per OS

Each runtime implements:

```rust
trait ExtensionRuntime
```

and declares its capabilities.

CI matrix:

```text
             Linux   Windows   macOS

Node           ✓        ✓        ✓
Deno           ✓        ✓        ✓
Edge.js        ?        ?        ?
```

A platform is declared supported only once automated tests cover it.

---

# 8. Project separation and licenses

## `native-osscode-host`

License:

```text
MIT OR Apache-2.0
```

Independent of Zed and reusable by other editors.

## `native-osscode-zed`

Separate adapter:

```text
GPL-3.0-or-later
```

Mapping:

```text
EditorHost API
      ↕
Zed internals
```

## Zed-based IDE

```text
GPL-3.0-or-later
```

with:

* a new name;
* a new logo;
* a new identity;
* respect for Zed's licenses and trademarks.

## GPUI

Apache-2.0.

In the long run, the Zed fork could be replaced by an editor core of our
own.

---

# 9. Licenses of the building blocks

```text
Code-OSS       MIT
Node           MIT + third-party licenses
Deno           MIT
Edge.js        MIT
GPUI           Apache-2.0
```

Plan for:

```text
licenses/
├── node/
├── deno/
├── edgejs/
├── code-oss/
└── third-party/
```

CI:

```text
cargo-deny
cargo-about
```

---

# 10. Marketplace and extensions

Abstraction:

```text
ExtensionRegistry
├── Open VSX
├── local VSIX
├── private registry
└── configurable endpoint
```

Open VSX by default.

The Microsoft Marketplace is not required.

Always tell apart:

```text
technical compatibility
≠
legal permission
```

Each extension keeps its own license.

---

# 11. Structure of `native-osscode-host`

The initial sketch (crates are created only when needed, and some were
named differently in the end; the README lists the current ones):

```text
native-osscode-host/
├── crates/
│   ├── native-osscode-core
│   ├── native-osscode-protocol
│   ├── native-osscode-types
│   ├── native-osscode-runtime
│   ├── native-osscode-platform
│   ├── native-osscode-vsix
│   ├── native-osscode-gallery
│   ├── native-osscode-api
│   ├── native-osscode-compat
│   ├── native-osscode-theme
│   └── native-osscode-testkit
│
├── runtimes/
│   ├── node
│   ├── deno
│   └── edge
│
├── fixtures/
├── tests/
└── benchmarks/
```

---

# 12. `native-osscode-compat`

The central subsystem that analyzes an extension before running it.

Sources:

## A. Manifest

Analyze:

```text
engines.vscode
main
browser
activationEvents
contributes.*
extensionDependencies
extensionPack
extensionKind
capabilities
```

## B. Static analysis of the JS

Detect in particular:

```text
vscode.commands.*
vscode.workspace.*
vscode.window.*
vscode.languages.*
vscode.debug.*
Node APIs
worker_threads
child_process
native modules
WebViews
```

Use a JS/TS parser such as Oxc or SWC.

## C. Runtime observation

During tests or execution:

```text
APIs actually called
runtime used
errors
unsupported calls
platform
```

---

# 13. Compatibility model

Never present a percentage as a probability that the extension works.

Show separately:

```text
API coverage
Runtime compatibility
Platform compatibility
UI compatibility
Blocking capabilities
Analysis confidence
Observed compatibility
```

Example:

```text
Prettier

API coverage       96 %
Node               Supported
Deno               Likely supported
Linux              Tested
Windows            Tested
macOS              Tested

Status:
LIKELY COMPATIBLE

Confidence:
HIGH
```

States:

```text
Compatible
Likely compatible
Partial
Unsupported
Unknown
```

---

# 14. Blockers

Some features can block an extension even with high coverage.

Example:

```text
API coverage: 94 %

Required:
vscode.window.createWebviewPanel

WebView support:
unsupported

Status:
PARTIAL / BLOCKED
```

The engine must therefore weigh critical dependencies over a naive global
score.

---

# 15. Compatibility database

Build up, over time, a versioned database:

```text
publisher.extension
version
├── APIs used
├── Node
├── Deno
├── Edge
├── Linux
├── Windows
├── macOS
├── IDE version
├── test results
└── validation date
```

It can be distributed separately from the runtime.

---

# 16. `native-osscode-theme`

Native handling of appearance extensions.

## Color Themes

Support:

```text
workbench colors
TextMate tokenColors
semanticTokenColors
```

Mapping:

```text
VS Code Theme Color
        ↓
EditorTheme abstraction
        ↓
Zed / other IDE
```

Compatibility can be computed exactly:

```text
312 / 326 color IDs mapped
95.7 % coverage
```

Colors for surfaces our IDE does not have can simply stay unmapped.

## File Icon Themes

Support:

```text
file names
file extensions
folder names
languages
expanded folders
light/dark variants
SVG
font glyphs
```

## Product Icon Themes

Mapping:

```text
VS Code product icon ID
        ↓
NativeProductIcon
        ↓
IDE UI
```

Coverage depends on the features the IDE actually has.

---

# 17. Extensions that modify the workbench directly

Extensions based on:

```text
Custom CSS
DOM injection
Electron workbench internals
patching VS Code files
```

will be:

```text
UNSUPPORTED
```

The project must never reproduce VS Code's DOM or Chromium architecture.

---

# 18. Declarative Extension Loader

The bridge must load natively, without a runtime:

```text
themes
icon themes
grammars
snippets
language definitions
some configuration
```

Example:

```text
Theme VSIX
 ↓
VSIX parser
 ↓
Compatibility Analyzer
 ↓
Declarative Loader
 ↓
Theme Translator
 ↓
GPUI
```

Runtime:

```text
0 MB
```

---

# 19. `native-osscode-platform`

Abstract away:

```text
IPC
process spawning
termination
paths
temp dirs
user dirs
environment
signals
permissions
executable discovery
```

The rest of the project should ignore which OS it runs on as much as
possible.

---

# 20. `EditorHost`

A generic API:

```rust
pub trait EditorHost {
    fn commands(&self) -> &dyn CommandHost;
    fn workspace(&self) -> &dyn WorkspaceHost;
    fn documents(&self) -> &dyn DocumentHost;
    fn window(&self) -> &dyn WindowHost;
    fn languages(&self) -> &dyn LanguageHost;
}
```

No Zed-specific or OS-specific types.

`EditorHost` is the Rust binding of this API. The reference API does not
depend on the editor's language: see M23.

---

# 21. Protocol

First proof of concept:

```text
stdin/stdout
+
JSON Lines
```

Then possibly:

```text
Linux/macOS → Unix socket
Windows     → Named Pipe
```

behind:

```rust
trait Transport
```

Possible later optimizations:

* MessagePack;
* CBOR;
* Protobuf;
* a custom binary format;
* shared memory.

Only after benchmarks.

---

# 22. Memory management

Indicative goals:

```text
Core IDE cold start      < 150–200 MB
Idle workspace           < 250 MB
Extension host idle      < 100 MB ideally
IDE + light extensions   < 400 MB target
```

Measured separately on the three OSes.

Profile:

```text
Editor Core
Extension Runtime
Extensions
Language Servers
Terminal
Other processes
```

Declarative extensions should ideally add almost no runtime cost.

---

# 23. Lazy loading

At startup:

```text
IDE
├── Rust core
└── JS runtime: absent
```

Manifests are read without running any JS.

The runtime starts only when an `activationEvent` or an executable part
needs it.

---

# 24. Lifecycle

Eventually:

* activation on demand;
* shutdown when idle;
* restart after a crash;
* isolation of groups of extensions;
* RAM/CPU measurement;
* resource limits.

---

# 25. Security

The threat model and what is enforced today are in
[SECURITY.md](../SECURITY.md).

## Deno

Permissions:

```text
filesystem
network
environment
process execution
FFI
```

## Edge.js

Possible isolation:

```text
WASM/WASIX
```

The same policy on the three OSes as far as possible.

---

# 26. WebViews

The IDE never uses a WebView as its foundation.

Extensions that need a WebView get one the IDE can show without having a web
engine: `native-osscode-webview` serves it on a local address.

```text
extension
   ↓
local address, one per WebView
   ↓
the editor's web engine, or the person's browser
```

Not done yet: custom editors, serializers (`registerWebviewPanelSerializer`),
and the editor's theme (the pages have VS Code's default dark colors).

---

# 27. API compatibility

Main capabilities:

```text
Commands
Workspace
Documents
Languages
Diagnostics
Terminal
Debug
SCM
Themes
Icons
Grammars
Snippets
WebView
Notebook
Authentication
```

Each capability is:

```text
supported
partial
unsupported
```

---

# 28. Test corpus

Over time:

```text
Hello World
Color Theme
File Icon Theme
Product Icon Theme
Grammar
Snippets
Prettier
ESLint
YAML
Python
GitLens
```

Matrix:

```text
              Linux             Windows           macOS
              Node Deno Edge    Node Deno Edge    Node Deno Edge

Hello World    ✓    ✓    ?      ✓    ✓    ?      ✓    ✓    ?
Prettier       ✓    ?    ?      ?    ?    ?      ?    ?    ?
```

Declarative extensions are tested without a runtime.

The corpus run over ~55 popular Open VSX extensions is in
[benchmarks/CORPUS-RESULTS.md](../benchmarks/CORPUS-RESULTS.md).

---

# 29. Roadmap

Where each milestone stands:

| Milestone | State |
| --- | --- |
| M0–M9 | Done |
| M10 Workspace / Documents | Done |
| M11 Languages / Diagnostics | Done |
| M12 First real extensions (Prettier, ESLint, YAML) | Done on Linux; Windows and macOS through CI |
| M13 Code-OSS Extension Host | In part: `vscode-uri` and VS Code's `extHostTypes` are reused, the rest of the shim is our own |
| M14 Edge.js evaluation | Not started |
| M15–M18 Zed adapter, Extension Manager | In part, in [Codoxa](https://github.com/Balr0g404/codoxa), a proof of concept |
| M19 Registry | Done: Open VSX or any server speaking its API; the registry's signature is checked |
| M20 Compatibility Database | Not started |
| M21 Permissions / sandbox | In part: an extension can be limited (files, network, programs) as Node or Deno enforces it; no sandbox of the system, and full rights by default |
| M22 Runtime selection | Not started |
| M23 Other IDEs | In progress: LSP server plus Neovim, Emacs and Kate proofs of concept |

## M0 — Node / Linux proof of concept

```text
VS Code Hello World
        ↓
Node
        ↓
fake vscode API
        ↓
JSON Lines
        ↓
Rust TestEditor
```

Support:

```text
commands.registerCommand
window.showInformationMessage
```

---

## M1 — Industrialization + cross-platform

Add:

* automated tests;
* logs;
* errors;
* lifecycle;
* CI;
* fmt;
* clippy;
* license checks.

Then validate the same proof of concept on:

```text
Linux
Windows
macOS
```

---

## M2 — Core abstractions

Create:

```text
Platform
Transport
ExtensionRuntime
RuntimeCapabilities
EditorHost
```

---

## M3 — Deno

The same Hello World under Deno on:

```text
Linux
Windows
macOS
```

---

## M4 — Node / Deno benchmarks

Compare:

* startup;
* RAM;
* CommonJS;
* ESM;
* npm;
* child_process;
* workers;
* Node-API;
* module hooks.

---

## M5 — Real RPC

Add:

```text
request IDs
responses
notifications
timeouts
errors
cancellation
```

---

## M6 — Manifest

Support:

```text
package.json
main
browser
activationEvents
contributes
engines.vscode
extensionDependencies
extensionKind
```

---

## M7 — VSIX

```text
VSIX
 ↓
parse
 ↓
validate
 ↓
extract
 ↓
install
 ↓
classify
```

---

## M8 — Compatibility Analyzer

Create `native-osscode-compat`.

Support:

```text
manifest analysis
static JS analysis
API coverage
runtime requirements
platform requirements
blockers
confidence
compatibility report
```

---

## M9 — Declarative extensions

Create the native loaders for:

```text
Color Themes
File Icon Themes
Product Icon Themes
Grammars
Snippets
Language declarations
```

Create `native-osscode-theme`.

First visible result:

> install a VS Code theme in the IDE without starting Node or Deno.

---

## M10 — Workspace / Documents

Support:

```text
vscode.workspace
Uri
Position
Range
TextDocument
TextEditor
WorkspaceEdit
```

Events:

```text
open
change
save
close
```

Watch out for:

```text
Windows drive letters
UNC paths
case sensitivity
symlinks
Unicode
```

---

## M11 — Languages / Diagnostics

Add:

```text
Diagnostic
DiagnosticCollection
Completion
Hover
Definition
Formatting
```

---

## M12 — First real extension

Target:

```text
Prettier
```

Pipeline:

```text
VSIX
 ↓
Compatibility Analyzer
 ↓
runtime selection
 ↓
native-osscode-host
 ↓
TestEditor
 ↓
document formatted
```

Then:

```text
ESLint
YAML
```

Validated on the three OSes.

---

## M13 — Code-OSS Extension Host

Study and reuse the relevant MIT components.

Goals:

* better fidelity;
* better compatibility;
* no needless home-grown code.

---

## M14 — Edge.js evaluation

Test:

* Linux;
* Windows;
* macOS;
* Node compatibility;
* RAM;
* startup;
* WASIX sandbox.

Integrated only if it brings a real benefit.

---

## M15 — Zed adapter

Create:

```text
native-osscode-zed
GPL-3.0-or-later
```

Mappings:

```text
WindowHost    → Zed UI
DocumentHost  → Zed Buffer
CommandHost   → Zed Actions
WorkspaceHost → Zed Workspace
ThemeHost     → Zed / GPUI theme system
```

---

## M16 — Hello World in the IDE

```text
Command Palette
      ↓
VS Code extension
      ↓
runtime
      ↓
native-osscode-host
      ↓
Zed adapter
      ↓
GPUI notification
```

Validated on Linux / Windows / macOS.

---

## M17 — Themes and appearance in the IDE

Validate for real:

```text
Color Themes
File Icon Themes
Product Icon Themes
Grammars
Snippets
```

Show the mapping rate in the Extension Manager.

---

## M18 — Extension Manager

Show:

```text
Installed
Enabled
Disabled
Extension type
Runtime
Permissions
API coverage
Compatibility status
Confidence
Blocking capabilities
Memory
Tested platforms
```

Example:

```text
Catppuccin

Type:
Declarative Theme

Runtime:
None

Workbench colors:
94 %

Syntax tokens:
100 %

Status:
Compatible
```

---

## M19 — Registry

Add:

```text
Open VSX
local VSIX
private registry
custom endpoint
```

---

## M20 — Compatibility Database

Persistent and shareable:

```text
extension
version
runtime
platform
API coverage
observed calls
known blockers
test results
IDE version
```

---

## M21 — Permissions / sandbox

Deno:

```text
filesystem
network
process
environment
FFI
```

Edge:

```text
WASM/WASIX
```

---

## M22 — Runtime selection

A possible policy:

```text
Declarative → Native loader
Node        → maximum compatibility
Deno        → preferred secure runtime
Edge.js     → sandboxed Node alternative
```

The final choice depends on the benchmarks and the compatibility database.

---

## M23 — Integration in other IDEs

Goal: check that `native-osscode-host` really is reusable by editors built
on different technologies, without changing the core or the `EditorHost`
API.

Initial candidates (their extension technologies to be confirmed when the
milestone starts):

```text
IDE             Editor extensions               Likely adapter
Sublime Text    Python plugins                  Python package + daemon
Geany           C plugins (GTK, Scintilla)      C plugin
Kate            C++ plugins (KTextEditor, Qt)   C++ plugin
```

To consider next: Lapce (Rust), Neovim (Lua / RPC), Helix, Emacs.

### Principle

`native-osscode-host` is a bridge: it exposes an API any IDE can use,
whatever its technology (§1, §42: "editor-agnostic"). The reference API is
therefore language-independent: it is a protocol. The Rust trait
`EditorHost` (§20) is only its native, in-process binding for an IDE
written in Rust.

What exists: the protocol of §21 connects the host to the extension
runtimes. Its editor-side counterpart — what an IDE receives
(notifications, prompts, applyEdit) and what it sends (documents, folders,
events, provider requests) — is the methods and notifications of
`ExtensionHost` / `EditorHost`; M23 exposes them as a neutral contract.
Today that contract is LSP plus the `osscode/ask` extension described in
[EDITOR-PROTOCOL.md](EDITOR-PROTOCOL.md), served by `native-osscode-lsp`.

Work to do:

* specify this editor ↔ host protocol (messages, versions, errors), from
  what `EditorHost` and `ExtensionHost` already do;
* serve it over a transport (socket / Named Pipe, §21) from a
  `native-osscode-host` process;
* keep `EditorHost` as the Rust binding, one implementation among others
  of the same contract;
* consider, only if an IDE requires it, a C library (cdylib) to embed in
  its process.

Evaluation criteria: added memory (important for light editors such as
Geany), latency, simplicity of the adapter, isolation of a runtime crash,
stability and versioning of the contract.

### Steps per IDE

* Hello World: a VS Code extension command triggers a notification in the
  IDE;
* documents, diagnostics, formatting (M10–M11);
* declarative themes and grammars, converted to the IDE's own format where
  that makes sense;
* an `EditorHost` × IDE coverage matrix: what is supported, partial,
  impossible.

### Licenses

Each adapter is a separate project. Its license must be compatible with
the target editor's; the core stays `MIT OR Apache-2.0` (§8). An adapter
for a proprietary editor imposes no license on the core.

### Out of scope

* full feature parity with VS Code;
* a dependency of the core on any particular IDE.

Validated on the platforms where the IDE exists, with the matching CI
(§7).

---

# 30. Cross-platform distribution

Plan for:

```text
Linux
├── deb
├── rpm
├── AppImage, maybe
└── tar

Windows
├── MSI/MSIX
└── portable archive

macOS
├── dmg
└── app bundle
```

The runtimes needed must be bundleable with the application.

---

# 31. CPU architectures

Targets:

```text
Linux x86_64
Linux ARM64

Windows x86_64
Windows ARM64 eventually

macOS Apple Silicon
macOS x86_64 if relevant
```

---

# 32. Cross-platform CI

From M1:

```text
Linux
Windows
macOS
```

Minimal pipeline:

```text
cargo fmt --check
cargo check
cargo clippy
cargo test
license check
Node proof of concept
```

Then:

```text
Deno
Edge
VSIX fixtures
compat analyzer
theme tests
integration tests
memory benchmarks
packaging tests
```

---

# 33. Benchmarks

Per OS:

```text
startup
idle RSS
active RSS
extension activation
runtime startup
IPC latency
workspace loading
large files
runtime shutdown
theme loading
compat analysis time
```

Compare regressions on the same platform.

---

# 34. Filesystem

Test:

```text
/home/user/project
/Users/user/project
C:\Users\User\project
\\server\share\project
```

Handle:

* separators;
* volumes;
* UNC;
* symlinks;
* case;
* Unicode;
* long paths;
* permissions.

---

# 35. Processes

Extensions may start:

```text
git
node
python
php
docker
npm
...
```

Abstract away:

```text
PATH
PATHEXT
.exe/.cmd/.bat
quoting
environment inheritance
process groups
signals
termination
```

---

# 36. Shell / terminal

Possible support:

```text
Linux: bash/zsh/fish
macOS: zsh/bash
Windows: PowerShell/cmd/Git Bash/WSL
```

Never impose a shell.

---

# 37. Remote development

Not in the MVP, but the architecture must eventually allow:

```text
SSH
containers
WSL
remote Linux
```

The protocol must not assume the runtime is local.

---

# 38. Optimization policy

No optimization without measurement.

Priorities:

1. native UI;
2. Rust core;
3. extensions off the critical path;
4. native declarative extensions;
5. lazy loading;
6. lifecycle;
7. batching;
8. IPC;
9. JS runtime;
10. shared memory if needed.

---

# 39. Concrete order of work

```text
1. native-osscode-host repository
2. Rust workspace
3. JSON Lines protocol
4. TestEditor
5. Node mini-host
6. Hello World on Linux
7. Automated tests
8. Windows + macOS CI
9. Node Hello World on 3 OSes
10. Platform / Transport / Runtime abstractions
11. Deno on 3 OSes
12. Node/Deno benchmarks
13. Real RPC
14. Manifest
15. VSIX
16. Compatibility Analyzer
17. Native declarative loaders
18. Themes / icons / grammars / snippets
19. Workspace/Documents
20. Languages/Diagnostics
21. Prettier
22. ESLint / YAML
23. Code-OSS Extension Host
24. Edge.js evaluation
25. Zed adapter
26. Hello World in Zed
27. VS Code themes in Zed
28. Extension Manager
29. Open VSX
30. Compatibility Database
31. permissions/sandbox
32. packaging
33. RAM/IPC optimization
```

---

# 40. What we do not do at first

Not yet:

```text
Microsoft Marketplace
GitLens
Python
WebViews
Edge.js
binary protocol
shared memory
multi-host
remote development
DOM/CSS compatibility layer
premature optimizations
```

---

# 41. Definition of success

## First success

```text
VS Code extension
→ Node
→ Rust
→ Hello World
```

without VS Code or Electron.

## First cross-platform success

```text
Linux    ✓
Windows  ✓
macOS    ✓
```

## First declarative success

```text
VS Code theme
→ VSIX
→ Compatibility Analyzer
→ Native Theme Loader
→ IDE
```

without a JS runtime.

## Intermediate success

```text
Prettier VSIX
→ Analyzer
→ Node/Deno
→ native-osscode-host
→ TestEditor
→ document formatted
```

## Success of the two projects

```text
Native IDE based on Zed
→ declarative and executable VS Code extensions
→ automatic compatibility analysis
→ suitable runtime
→ native-osscode-host
→ GPUI
```

with:

* Linux / Windows / macOS;
* low memory use;
* native UI;
* no Electron/Tauri;
* the runtime off the critical path;
* declarative extensions loaded natively;
* computed and observed compatibility;
* Node as the fallback;
* sandboxed Deno;
* optional Edge.js;
* Open VSX;
* clean licensing;
* a bridge reusable by several IDEs;
* validated in at least one IDE based neither on Zed nor on Rust (M23).

---

# 42. Long-term vision

The strategic component is:

```text
native-osscode-host
```

It must become:

```text
editor-agnostic
OS-agnostic
runtime-agnostic
extension-aware
compatibility-aware
```

Target architecture:

```text
                    native-osscode-host
                           │
         ┌─────────────────┼─────────────────┐
         │                 │                 │
         ▼                 ▼                 ▼
 Declarative native     JS runtime      Compatibility
     loaders         Node/Deno/Edge        engine
         │                 │                 │
         └─────────────────┼─────────────────┘
                           │
                      EditorHost
                           │
             ┌─────────────┼─────────────┐
             ▼             ▼             ▼
            Zed          Lapce       other IDE
```

The Zed fork remains the first complete implementation. Eventually it may
be replaced by an editor core of our own based on GPUI, without calling
the rest of the ecosystem into question.
