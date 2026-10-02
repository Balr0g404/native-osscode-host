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
