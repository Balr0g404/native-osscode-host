# Contributing

Thank you for your interest. Bug reports, compatibility reports for real
extensions, editor integrations and code are all welcome. By taking part you
agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Before you start

- For anything larger than a small fix, open an issue first so we can agree
  on the approach.
- Security issues go through private reporting, never a public issue: see
  [SECURITY.md](SECURITY.md).
- [docs/PLAN.md](docs/PLAN.md) is the design and the roadmap. Code comments
  refer to its sections (`§12`) and milestones (`M7`).

## Setting up

You need:

- Rust: `rust-toolchain.toml` pins the version CI uses, and `rustup`
  installs it on first build. The oldest supported version is 1.93.
- Node.js (CI uses 22) and, for the Deno runtime, Deno 2.x on `PATH`.
- For the native-addon fixture: a C/C++ toolchain and Python 3
  (`build-essential` and `python3` on Debian/Ubuntu).

Then, once:

```bash
(cd fixtures/native-addon && npx --yes node-gyp rebuild)
(cd fixtures/eslint-project && npm ci)
```

Tests that need Deno, the native addon or the ESLint project skip themselves
and say why when it is missing, so `cargo test --workspace` passes on a
machine with only Rust and Node. Set `OSSCODE_REQUIRE_ALL=1` to make them
fail instead, as CI does.

## Checks

CI runs these on Linux, Windows and macOS; run them before opening a pull
request:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npx --yes prettier@3.8.1 --check "runtimes/**/*.{js,cjs,mjs}" "fixtures/**/*.{js,mjs,cjs}"
pipx run ruff==0.15.8 format --check . && pipx run ruff==0.15.8 check .
cargo deny check
```

The editor integrations have their own headless tests
(`integrations/*/test.sh`), which need the editor installed; CI runs them on
Linux.

## Pull requests

- One topic per pull request, with tests for what it changes. Most
  behaviour is tested end to end against real runtimes in
  `crates/native-osscode-testkit/tests`, using the extensions in `fixtures/`.
- Follow VS Code's behaviour rather than its documentation, and say in a
  comment which VS Code source file the behaviour comes from. A deliberate
  difference is listed where the code is, with its reason.
- Treat every manifest, package and message from a runtime as hostile input:
  bound sizes, depths and counts, and keep paths inside the extension.
- New dependencies must be under a license `deny.toml` allows. Regenerate
  the notices after any dependency change:

  ```bash
  cargo fetch
  cargo about generate --offline --fail -o THIRD_PARTY_NOTICES.md about.hbs
  ```

- Add a line under "Unreleased" in [CHANGELOG.md](CHANGELOG.md) for any
  change a user or an editor would notice.

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org/): a short
subject line (72 characters at most) in the imperative, a blank line, then
the why in the body.

```text
fix(vsix): refuse entries whose names differ only by case

Two such entries land on the same file on Windows and macOS, so the
second silently overwrote the first.
```

Types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci`,
`chore`. The scope is the crate without its `native-osscode-` prefix
(`vsix`, `lsp`, `runtime`), or `runtimes`, `integrations`, `fixtures`.

## License

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this project by you, as defined in the Apache-2.0
license, shall be dual licensed under MIT OR Apache-2.0, without any
additional terms or conditions.
