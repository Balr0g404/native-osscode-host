# Emacs

```elisp
(add-to-list 'load-path "/path/to/native-osscode-host/integrations/emacs")
(require 'osscode)
(osscode-setup :server "/path/to/native-osscode-lsp"
               :runtime "/path/to/native-osscode-host/runtimes/node/host.js"
               :extensions-dir "~/.local/share/osscode/extensions"
               :modes '((typescript-ts-mode :language-id "typescript")))
```

Then `M-x eglot` (or `eglot-ensure` on the mode's hook). Language features come
through eglot; `osscode.el` answers `osscode/ask` with the minibuffer
(`read-string`, `completing-read`, `read-file-name`) and adds `M-x
osscode-commands`. Webviews (the pages extensions draw) open in the browser.
Needs Emacs 30 or later (eglot is built in).

`./test.sh` runs Emacs in batch mode against a real server and a fixture
extension.
