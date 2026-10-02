# Real-world VSIX

`Catppuccin.catppuccin-vsc-3.19.0.vsix` is the unmodified package published
on Open VSX (`https://open-vsx.org/api/Catppuccin/catppuccin-vsc/3.19.0`,
`files.download`), fetched on 2026-09-25. SHA-256:
`ebf347664837edbe91c9920ff3d14c96d4a28beeec0b95137c76058326329780`.
License: MIT (Catppuccin). It is a hybrid extension — color themes plus a
`main` entry point — used to test reading and installing a real package.

`esbenp.prettier-vscode-12.4.0.vsix` is the unmodified Prettier - Code
formatter package (publisher esbenp, version 12.4.0, built 2026-03-16),
supplied by the project owner. License: MIT (Prettier extension authors, see
`extension/LICENSE.txt` inside the package; it bundles Prettier 3, also MIT).
It is an executable extension with an ES module entry point
(`dist/extension.js`, which `import`s `vscode`) used by
`native-osscode-testkit/tests/m12_prettier.rs` as the first real extension
(M12): installed from the VSIX, analyzed, and run under Node.

`redhat.vscode-yaml-1.24.0.vsix` (YAML, publisher redhat, version 1.24.0)
and `dbaeumer.vscode-eslint-3.0.34.vsix` (ESLint, publisher dbaeumer,
version 3.0.34) are the unmodified packages, also supplied by the project
owner. Licenses: MIT (see `extension/LICENSE.txt` / `License.txt` inside
each; YAML bundles `yaml-language-server`, MIT, and ESLint ships its own
server). Both are language clients (`vscode-languageclient`) that start a
real language server as a child process; `m12_language_servers.rs` runs them
under Node: YAML on its own (diagnostics, formatting), ESLint against
`fixtures/eslint-project` (run `npm ci` there first).
