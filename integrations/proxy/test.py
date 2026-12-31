#!/usr/bin/env python3
"""The proxy against a real native-osscode-lsp and a fixture extension, with a
plain LSP client that knows nothing of `osscode/ask`.

    OSSCODE_LSP=... OSSCODE_RUNTIME=... OSSCODE_FIXTURE=... python3 test.py
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
from importlib.machinery import SourceFileLoader

sys.dont_write_bytecode = True
here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, here)

proxy = SourceFileLoader("proxy", os.path.join(here, "osscode-lsp-proxy")).load_module()

failures = []


def check(name, ok, detail=None):
    print(("ok   " if ok else "FAIL ") + name + ("" if ok else f": {detail!r}"))
    if not ok:
        failures.append(name)


def env(name):
    value = os.environ.get(name)
    if not value:
        sys.exit(f"{name} is not set")
    return value


root = tempfile.mkdtemp(prefix="osscode-proxy-")
extension = os.path.join(root, "extensions", "fixture.language-features")
os.makedirs(extension)
for name in ("extension.js", "package.json"):
    shutil.copy(os.path.join(env("OSSCODE_FIXTURE"), name), extension)
manifest = (
    open(os.path.join(extension, "package.json"))
    .read()
    .replace("onCommand:languageFeatures.lint", "*")
)
open(os.path.join(extension, "package.json"), "w").write(manifest)

script = os.path.join(root, "answers.json")
log = os.path.join(root, "asked.jsonl")
json.dump([{"text": "Ada"}, {"choices": [1]}, {"choices": [0]}], open(script, "w"))

child = subprocess.Popen(
    [
        sys.executable,
        os.path.join(here, "osscode-lsp-proxy"),
        "--dialogs",
        "script",
        "--",
        env("OSSCODE_LSP"),
        "--runtime",
        env("OSSCODE_RUNTIME"),
        "--extensions-dir",
        os.path.join(root, "extensions"),
    ],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    env={**os.environ, "OSSCODE_PROXY_SCRIPT": script, "OSSCODE_PROXY_LOG": log},
)
to_server = proxy.Writer(child.stdin)
messages = []


def request(number, method, params):
    to_server.send({"jsonrpc": "2.0", "id": number, "method": method, "params": params})
    while True:
        message = proxy.read_message(child.stdout)
        if message is None:
            sys.exit("the proxy closed")
        if message.get("id") == number and "method" not in message:
            return message
        messages.append(message)


# A client without a plugin: no osscode capability, no hint of `osscode/ask`.
initialized = request(
    1,
    "initialize",
    {
        "rootUri": "file://" + root,
        "capabilities": {},
        "workspaceFolders": [{"uri": "file://" + root, "name": "w"}],
    },
)
check(
    "the server says it asks the person",
    initialized["result"]["capabilities"].get("experimental", {}).get("osscode", {}).get("asks")
    is True,
)
to_server.send({"jsonrpc": "2.0", "method": "initialized", "params": {}})
result = request(2, "workspace/executeCommand", {"command": "languageFeatures.ask"})["result"]
check(
    "the extension got the scripted answers",
    result == {"name": "Ada", "pick": "beta", "button": "Yes"},
    result,
)
asked = [json.loads(line) for line in open(log)]
check(
    "three questions reached the dialogs",
    [a["kind"] for a in asked] == ["input_box", "quick_pick", "message"],
    asked,
)
check(
    "the editor never saw an osscode/ask",
    all(m.get("method") != "osscode/ask" for m in messages),
    messages,
)

# Running out of answers is a dismissal.
result = request(3, "workspace/executeCommand", {"command": "languageFeatures.ask"})["result"]
check(
    "without answers the extension gets nothing",
    result == {"name": None, "pick": None, "button": None},
    result,
)

request(4, "shutdown", None)
to_server.send({"jsonrpc": "2.0", "method": "exit", "params": None})
try:
    status = child.wait(timeout=10)
except subprocess.TimeoutExpired:
    child.kill()
    status = None
check("the proxy leaves with the server, on its own and with its status", status == 0, status)
shutil.rmtree(root, ignore_errors=True)
if failures:
    sys.exit(f"{len(failures)} failed")
print("all passed")
