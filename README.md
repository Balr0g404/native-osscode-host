# native-osscode-host

Runtime/bridge for running VS Code extensions outside of VS Code/Electron —
without depending on Electron, Tauri, or VS Code as the GUI. See
[`PLAN.md`](./PLAN.md) for the full architecture and roadmap.

This repository currently implements **M0** through **M5** from the roadmap
(`PLAN.md` §29, §39 steps 1–13): a Rust workspace, a JSON Lines wire
protocol, a Node "mini-host" that loads a real VS Code extension, an
end-to-end Hello World scenario tested on Linux, Windows and macOS, the core
abstractions (`Platform`, `Transport`, `ExtensionRuntime`,
`RuntimeCapabilities`, `EditorHost`) the next runtimes and editors plug
into, a second runtime — Deno — running the same Hello World scenario
through those abstractions, dedicated fixtures exercising ESM entry
points, npm dependencies, `child_process`, `worker_threads`, module hooks,
and a native (N-API) addon under both runtimes so every
`RuntimeCapabilities` claim in `node.rs`/`deno.rs` is backed by a real run,
a startup/RAM comparison between the two runtimes, and a real RPC protocol:
request IDs, responses, notifications, per-request timeouts, and
cancellation.

## Layout

```text
crates/
├── native-osscode-api        EditorHost API an IDE implements (commands, window)
├── native-osscode-core       ExtensionHost: routes runtime messages to an EditorHost
├── native-osscode-platform   Platform: executables, processes, user dirs per OS
├── native-osscode-protocol   JSON Lines messages + Transport trait
├── native-osscode-runtime    ExtensionRuntime, RuntimeCapabilities, RuntimeSession, Node, Deno
└── native-osscode-testkit    TestEditor: recording EditorHost used in end-to-end tests

benchmarks/                   Node vs Deno startup/RAM comparison (M4)

runtimes/
├── node/host.js                Node mini-host: shims `vscode`, speaks JSON Lines
└── deno/host.js                Deno mini-host: same shim and wire protocol, under Deno

fixtures/
├── hello-world/                 A real (if minimal) VS Code extension
├── esm-hello-world/             Same, with an ESM (.mjs) entry point
├── npm-dependency/              Requires a vendored node_modules dependency
├── child-process/               Spawns and reads output from a child process
├── worker-threads/              Spawns a worker_threads.Worker
├── module-hooks/                Registers its own require.extensions hook
├── native-addon/                Requires a compiled N-API addon (build first, see below)
└── slow-command/                Commands answering fast, late, or never (timeouts/cancellation)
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

`fixtures/native-addon` also needs to be compiled once before its tests can
pass (it is a real N-API addon, so the compiled `.node` binary is
platform/architecture/Node-ABI specific and is never committed):

```bash
cd fixtures/native-addon && npx --yes node-gyp rebuild
```

This requires a C/C++ toolchain and Python 3 (already present on
GitHub-hosted runners; on Linux, `build-essential`+`python3` or
equivalent).

## Benchmarks

```bash
cargo run -p native-osscode-benchmarks --bin compare
```

Launches `fixtures/hello-world` under Node and then Deno, times launch to
activation, and reads each process's RSS right after — a first measurement
(PLAN.md §38: no optimization without measurement), not a target or a
claim that either runtime is faster in general.

License checks (`cargo-deny`/`cargo-about`, PLAN.md §9) are deferred until
the dependency graph is non-trivial; today's only third-party dependencies
are `serde` and `serde_json` (MIT OR Apache-2.0).

## License

Licensed under either of [Apache License, Version 2.0](./LICENSE-APACHE) or
[MIT license](./LICENSE-MIT) at your option.
