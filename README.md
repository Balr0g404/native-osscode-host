# native-osscode-host

Runtime/bridge for running VS Code extensions outside of VS Code/Electron —
without depending on Electron, Tauri, or VS Code as the GUI. See
[`PLAN.md`](./PLAN.md) for the full architecture and roadmap.

This repository currently implements **M0** through **M3** from the roadmap
(`PLAN.md` §29, §39 steps 1–11): a Rust workspace, a JSON Lines wire
protocol, a Node "mini-host" that loads a real VS Code extension, an
end-to-end Hello World scenario tested on Linux, Windows and macOS, the core
abstractions (`Platform`, `Transport`, `ExtensionRuntime`,
`RuntimeCapabilities`, `EditorHost`) the next runtimes and editors plug
into, and a second runtime — Deno — running the same Hello World scenario
through those abstractions.

## Layout

```text
crates/
├── native-osscode-api        EditorHost API an IDE implements (commands, window)
├── native-osscode-core       ExtensionHost: routes runtime messages to an EditorHost
├── native-osscode-platform   Platform: executables, processes, user dirs per OS
├── native-osscode-protocol   JSON Lines messages + Transport trait
├── native-osscode-runtime    ExtensionRuntime, RuntimeCapabilities, RuntimeSession, Node, Deno
└── native-osscode-testkit    TestEditor: recording EditorHost used in end-to-end tests

runtimes/
├── node/host.js                Node mini-host: shims `vscode`, speaks JSON Lines
└── deno/host.js                Deno mini-host: same shim and wire protocol, under Deno

fixtures/
└── hello-world/                A real (if minimal) VS Code extension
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

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Requires a `node` binary and a `deno` binary on `PATH` (any recent Node.js
and Deno 2.x work; neither mini-host has dependencies of its own). CI
(`.github/workflows/ci.yml`) runs the same checks on Linux, Windows, and
macOS.

License checks (`cargo-deny`/`cargo-about`, PLAN.md §9) are deferred until
the dependency graph is non-trivial; today's only third-party dependencies
are `serde` and `serde_json` (MIT OR Apache-2.0).

## License

Licensed under either of [Apache License, Version 2.0](./LICENSE-APACHE) or
[MIT license](./LICENSE-MIT) at your option.
