# Security

## Reporting a vulnerability

Please do not open a public issue. Report it privately through
[GitHub's private vulnerability reporting](https://github.com/Balr0g404/native-osscode-host/security/advisories/new),
with the affected version or commit, the steps or files that reproduce it,
and what an attacker gains.

You should get an answer within a week. Once a fix is released, the
advisory is published with credit to you, unless you prefer otherwise.

Only the latest release and the `master` branch receive security fixes
while the project is at 0.x.

## Threat model

Read this before running extensions you do not trust.

### What the host does not protect you from: extension code

**Extensions are not sandboxed.** An extension with code (`main` in its
`package.json`) runs in a Node or Deno process with your full user rights,
exactly as in VS Code: it can read and write your files, start programs,
and use the network. The host neither restricts nor watches what it does.
Install extensions only from publishers you trust, as you would in VS Code.

- **Node** has no permission model in use here.
- **Deno** is launched with `--allow-read --allow-write --allow-run
  --allow-env --allow-ffi --allow-sys`: only the network is denied, and an
  extension escapes even that by starting a program (`--allow-run`) or
  loading native code (`--allow-ffi`). It is not a sandbox. The runtime's
  `RuntimeCapabilities` say so (`permissions: Partial`,
  `sandbox: Unsupported`).

Per-extension permissions are planned (docs/PLAN.md, M21); until they
exist, nothing in this section changes.

### Workspace Trust

Many extensions refuse to run what a workspace configures (a linter or
formatter binary from the project, a task) when `vscode.workspace.isTrusted`
is `false`. The host reports a **trusted** workspace unless the editor says
otherwise:

- Rust: `ExtensionHost::set_workspace_trusted(false)` right after launch;
- LSP: `native-osscode-lsp --untrusted`.

An editor should pass "untrusted" for any folder the person did not create
or vet, a freshly cloned repository above all. Trust is only what
extensions choose to honour; it does not restrict them.

### What the host does protect you from: untrusted data

Everything below is treated as hostile input, and a flaw in its handling is
a vulnerability worth reporting:

- **VSIX packages** (`native-osscode-vsix`): entries that would land outside
  the extension folder (`..`, absolute paths, drive letters, backslashes),
  two entries landing on the same file, names Windows cannot hold, symbolic
  links (written as plain files), set-uid and other special permission bits
  (masked), archives that expand beyond a limit (counted on the bytes
  actually written), and a package replaced between validation and
  extraction.
- **Manifests, themes, grammars, snippets, language configurations**: read
  without running any code; sizes, nesting and `include` chains are bounded;
  a referenced file must stay inside the extension, symbolic links included.
- **Messages from a runtime or an LSP client**: bounded in size (1 MiB per
  runtime message, 16 MiB per LSP message) and in number queued, so a
  flooding or stalled peer cannot exhaust memory or freeze the editor.
- **Registry answers** (`native-osscode-registry`): `https` only, no
  credentials in URLs, bounded sizes, and the SHA-256 the registry publishes
  is checked on every download.

### What the embedding editor must do

- **HTTP client.** The registry crate uses the `HttpGet` the editor
  provides. That client must follow redirects to `https` URLs only and
  refuse addresses on the local machine or private networks (`localhost`,
  `127.0.0.0/8`, `10.0.0.0/8`, `169.254.0.0/16`, ...) unless the registry is
  configured to be one: the URLs come from the registry's answers.
- **Shared socket.** A program that runs the extensions and lets editors
  connect with `native-osscode-lsp --connect <socket>` must create the
  socket in a directory only the person can enter (`$XDG_RUNTIME_DIR`, mode
  `0700`) and give it mode `0600`: whoever can connect can run the
  extensions' commands.
- **Extension storage.** Extensions run programs they downloaded to their
  storage folder. By default it is in the person's data directory, with mode
  `0700`; an editor that chooses another (`Storage::Directory`,
  `--storage-dir`) must choose one nobody else can write to, never a fixed
  path in a shared temporary directory.
- **Prompts.** `openExternal` and the editor's own commands are requested by
  extensions. The bundled integrations open only `http`, `https` and
  `mailto` links and run only commands from a fixed list, never through a
  shell; an editor should do the same.

### Known limitations

- **The registry is trusted.** The SHA-256 and the signature checked on
  download prove that the file is the one the registry published, whichever
  server it came from, and not who wrote it: Open VSX signs with a key of its
  own, which it also serves. A compromised registry can serve any package. An
  editor can keep `native_osscode_registry::Installed::signing_key` to see the
  key change, and refuse the releases without a signature
  (`install_signed` with `Unsigned::Refuse`).
- **Extension secrets are not kept.** `context.secrets` lasts as long as the
  runtime: the host has no access to the system's keyring and does not write
  secrets to disk in clear, so an extension asks for them again. What an
  extension puts in `globalState` or `workspaceState` is readable by any
  program of the person, as in VS Code.
- Extensions read the clipboard without asking, as in VS Code.

## Dependencies

`cargo deny check` runs in CI and fails on any RustSec advisory affecting a
dependency, on crates from outside crates.io, and on incompatible licenses.
Dependabot proposes dependency updates weekly.
