#!/bin/sh
# Runs the headless check: needs emacs (30 or later, with eglot), node and a
# built native-osscode-lsp (cargo build -p native-osscode-lsp).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
host=$(cd "$here/../.." && pwd)
target=${CARGO_TARGET_DIR:-$(cd "$host" && cargo metadata --format-version 1 --no-deps | python3 -c "import json,sys;print(json.load(sys.stdin)['target_directory'])")}
export OSSCODE_LSP=${OSSCODE_LSP:-$target/debug/native-osscode-lsp}
export OSSCODE_RUNTIME=${OSSCODE_RUNTIME:-$host/runtimes/node/host.js}
export OSSCODE_FIXTURE=${OSSCODE_FIXTURE:-$host/fixtures/language-features}
exec emacs --batch -Q -l "$here/test.el"
