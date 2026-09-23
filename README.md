# native-osscode-host

Runtime/bridge for running VS Code extensions outside of VS Code/Electron —
without depending on Electron, Tauri, or VS Code as the GUI. See
[`PLAN.md`](./PLAN.md) for the full architecture and roadmap.

This repository currently implements **M0** and the hygiene parts of **M1**
from the roadmap (`PLAN.md` §29, §39 steps 1–7): a Rust workspace, a JSON
Lines wire protocol, a fake `TestEditor` host, a Node "mini-host" that loads
a real VS Code extension, and an end-to-end Hello World scenario running on
Linux.

## Layout

```text
crates/
├── native-osscode-protocol   JSON Lines message types shared by both ends
└── native-osscode-testkit    TestEditor: fake EditorHost used to drive a runtime

runtimes/
└── node/host.js               Node mini-host: shims `vscode`, speaks JSON Lines

fixtures/
└── hello-world/                A real (if minimal) VS Code extension
```

## Running the M0 demo

```bash
cargo run -p native-osscode-testkit --bin test-editor
```

This spawns `runtimes/node/host.js`, loads `fixtures/hello-world`, executes
its `helloWorld.sayHello` command, and prints the
`window.showInformationMessage` call the extension made — with no VS Code
and no Electron involved.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Requires a `node` binary on `PATH` (any recent Node.js works; the mini-host
uses no dependencies). CI (`.github/workflows/ci.yml`) runs the same checks
on Linux, Windows, and macOS.

License checks (`cargo-deny`/`cargo-about`, PLAN.md §9) are deferred until
the dependency graph is non-trivial; today's only third-party dependencies
are `serde` and `serde_json` (MIT OR Apache-2.0).

## License

Licensed under either of [Apache License, Version 2.0](./LICENSE-APACHE) or
[MIT license](./LICENSE-MIT) at your option.
