#!/usr/bin/env python3
"""Downloads the latest VSIX of each extension in a list from Open VSX.

    script/fetch-corpus.py [--list benchmarks/corpus.txt] [--out DIR] [--platform linux-x64]

The list has one `publisher.name` per line (`#` starts a comment). A package
built for the platform is preferred over the universal one. Extensions Open
VSX does not have are reported and skipped. Packages already downloaded are
kept: delete the folder to refresh.

Then run them:  cargo run --release -p native-osscode-benchmarks --bin corpus -- DIR
"""

import argparse
import json
import os
import sys
import urllib.error
import urllib.request

API = "https://open-vsx.org/api"
MAX_BYTES = 200 * 1024 * 1024
TIMEOUT = 60


def get_json(url):
    request = urllib.request.Request(
        url, headers={"Accept": "application/json", "User-Agent": "native-osscode-host-corpus"}
    )
    with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
        return json.load(response)


def latest(publisher, name, platform):
    for path in (f"{publisher}/{name}/{platform}/latest", f"{publisher}/{name}/latest"):
        try:
            data = get_json(f"{API}/{path}")
        except urllib.error.HTTPError as error:
            if error.code == 404:
                continue
            raise
        if "files" in data and "download" in data["files"]:
            return data
    return None


def download(url, target):
    request = urllib.request.Request(url, headers={"User-Agent": "native-osscode-host-corpus"})
    with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
        length = int(response.headers.get("Content-Length") or 0)
        if length > MAX_BYTES:
            raise RuntimeError(f"{length} bytes is too large")
        written = 0
        with open(target + ".part", "wb") as out:
            while True:
                chunk = response.read(1 << 16)
                if not chunk:
                    break
                written += len(chunk)
                if written > MAX_BYTES:
                    raise RuntimeError("too large")
                out.write(chunk)
    os.replace(target + ".part", target)


def main():
    parser = argparse.ArgumentParser()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    parser.add_argument("--list", default=os.path.join(root, "benchmarks", "corpus.txt"))
    parser.add_argument("--out", default=os.path.expanduser("~/.cache/native-osscode-corpus"))
    parser.add_argument("--platform", default="linux-x64")
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    wanted = []
    for line in open(args.list, encoding="utf-8"):
        line = line.split("#", 1)[0].strip()
        if line:
            wanted.append(line)
    got = missing = 0
    for extension in wanted:
        if "." not in extension:
            print(f"skip {extension}: not publisher.name", file=sys.stderr)
            continue
        publisher, name = extension.split(".", 1)
        try:
            data = latest(publisher, name, args.platform)
        except Exception as error:  # network trouble: say which one, keep going
            print(f"fail {extension}: {error}", file=sys.stderr)
            missing += 1
            continue
        if data is None:
            print(f"none {extension}: not on Open VSX")
            missing += 1
            continue
        version = data.get("version", "?")
        suffix = (
            f"@{data['targetPlatform']}"
            if data.get("targetPlatform") not in (None, "universal")
            else ""
        )
        target = os.path.join(args.out, f"{publisher}.{name}-{version}{suffix}.vsix")
        if os.path.exists(target):
            print(f"have {extension} {version}")
            got += 1
            continue
        try:
            download(data["files"]["download"], target)
        except Exception as error:
            print(f"fail {extension}: {error}", file=sys.stderr)
            missing += 1
            continue
        print(f"got  {extension} {version}{suffix}")
        got += 1
    print(f"\n{got} packages in {args.out}, {missing} not fetched")


if __name__ == "__main__":
    main()
