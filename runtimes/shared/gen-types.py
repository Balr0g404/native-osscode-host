#!/usr/bin/env python3
"""Generates vscode-types.json from vscode.d.ts: the constructor parameter
names of every class and the members of every enum. runtimes/shared/types.cjs
builds plain data classes and enums from it for what the shim does not
implement by hand.

    python3 runtimes/shared/gen-types.py \
        crates/native-osscode-compat/vscode-api/vscode.d.ts \
        > runtimes/shared/vscode-types.json
"""

import json
import re
import sys


def strip_comments(text):
    text = re.sub(r'/\*.*?\*/', '', text, flags=re.DOTALL)
    return re.sub(r'^\s*//.*$', '', text, flags=re.MULTILINE)


def block(text, open_at):
    """The text between the brace at `open_at` and its match."""
    depth = 0
    for i in range(open_at, len(text)):
        if text[i] == '{':
            depth += 1
        elif text[i] == '}':
            depth -= 1
            if depth == 0:
                return text[open_at + 1 : i]
    raise ValueError('unbalanced braces')


def split_top_level(text):
    parts, depth, current = [], 0, ''
    for c in text:
        if c in '<({[':
            depth += 1
        elif c in '>)}]':
            depth -= 1
        if c == ',' and depth == 0:
            parts.append(current)
            current = ''
        else:
            current += c
    if current.strip():
        parts.append(current)
    return parts


def constructor_params(body):
    # Members are tab-indented one level; take the first constructor.
    m = re.search(r'(?:^|\n)\s*constructor\(', body)
    if not m:
        return []
    start = m.end()
    depth, i = 1, start
    while depth:
        depth += {'(': 1, ')': -1}.get(body[i], 0)
        i += 1
    params = []
    for part in split_top_level(body[start : i - 1]):
        name = re.match(r'\s*(\.\.\.)?\s*([A-Za-z_$][\w$]*)', part)
        if name:
            params.append(('...' if name.group(1) else '') + name.group(2))
    return params


def enum_members(body):
    members, next_value = {}, 0
    for part in split_top_level(body):
        part = part.strip()
        if not part:
            continue
        m = re.match(r'([A-Za-z_$][\w$]*)\s*(?:=\s*(.+))?$', part, re.DOTALL)
        if not m:
            continue
        name, expr = m.group(1), m.group(2)
        if expr is None:
            value = next_value
        else:
            expr = expr.strip()
            if re.fullmatch(r'"[^"]*"|\'[^\']*\'', expr):
                value = expr[1:-1]
            else:
                value = eval(expr, {'__builtins__': {}}, {})  # numbers, 1 << 2
        members[name] = value
        if isinstance(value, int):
            next_value = value + 1
    return members


def main(path):
    text = strip_comments(open(path, encoding='utf8').read())
    classes, enums = {}, {}
    for m in re.finditer(
        r'^\s*export (?:abstract )?class ([A-Za-z_$][\w$]*)[^{;]*\{', text, flags=re.MULTILINE
    ):
        classes[m.group(1)] = constructor_params(block(text, m.end() - 1))
    for m in re.finditer(
        r'^\s*export (?:const )?enum ([A-Za-z_$][\w$]*)\s*\{', text, flags=re.MULTILINE
    ):
        enums[m.group(1)] = enum_members(block(text, m.end() - 1))
    json.dump({'classes': classes, 'enums': enums}, sys.stdout, indent=1, sort_keys=True)
    print()


main(sys.argv[1])
