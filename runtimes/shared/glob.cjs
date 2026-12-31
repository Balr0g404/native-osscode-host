'use strict';

// VS Code's glob patterns (`**/*.{ts,js}`, `src/**`, `*.md`), as far as
// `findFiles`, file system watchers and document selectors use them, and
// `RelativePattern`. A pattern with no `/` matches a file name at any depth,
// as `.gitignore` does and as VS Code's search does.

const { Uri } = require('./workspace.cjs').classes;

const MAX_PATTERN = 4096;

// Splits `{a,b,c}` alternatives at the top level only.
function alternatives(body) {
  const parts = [];
  let depth = 0;
  let current = '';
  for (const c of body) {
    if (c === '{') depth++;
    if (c === '}') depth--;
    if (c === ',' && depth === 0) {
      parts.push(current);
      current = '';
    } else {
      current += c;
    }
  }
  parts.push(current);
  return parts;
}

const escapeRegExp = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

// One path segment of the pattern, without `/`.
function segmentSource(segment) {
  let out = '';
  for (let i = 0; i < segment.length; i++) {
    const c = segment[i];
    if (c === '*') {
      while (segment[i + 1] === '*') i++;
      out += '[^/]*';
    } else if (c === '?') {
      out += '[^/]';
    } else if (c === '[') {
      const close = segment.indexOf(']', i + 2);
      if (close === -1) {
        out += '\\[';
      } else {
        let set = segment.slice(i + 1, close);
        const negate = set.startsWith('!') || set.startsWith('^');
        if (negate) set = set.slice(1);
        out += '[' + (negate ? '^' : '') + set.replace(/[\\\]]/g, '\\$&') + ']';
        i = close;
      }
    } else if (c === '{') {
      let depth = 0;
      let close = -1;
      for (let j = i; j < segment.length; j++) {
        if (segment[j] === '{') depth++;
        if (segment[j] === '}' && --depth === 0) {
          close = j;
          break;
        }
      }
      if (close === -1) {
        out += '\\{';
      } else {
        out +=
          '(?:' +
          alternatives(segment.slice(i + 1, close))
            .map(segmentOrPathSource)
            .join('|') +
          ')';
        i = close;
      }
    } else {
      out += escapeRegExp(c);
    }
  }
  return out;
}

// A piece that may itself contain `/` and `**` (inside `{a/b,c}`).
function segmentOrPathSource(piece) {
  return pathSource(piece);
}

function pathSource(pattern) {
  const segments = [];
  let current = '';
  let depth = 0;
  for (const c of pattern) {
    if (c === '{') depth++;
    if (c === '}') depth--;
    if (c === '/' && depth === 0) {
      segments.push(current);
      current = '';
    } else {
      current += c;
    }
  }
  segments.push(current);
  // `**/**/` is `**/`: collapsing keeps the expression from backtracking exponentially.
  for (let i = segments.length - 2; i >= 0; i--) {
    if (segments[i] === '**' && segments[i + 1] === '**') segments.splice(i, 1);
  }
  let out = '';
  segments.forEach((segment, index) => {
    const last = index === segments.length - 1;
    if (segment === '**') {
      // Any number of directories, including none.
      out += last ? '.*' : '(?:[^/]+/)*';
    } else {
      out += segmentSource(segment) + (last ? '' : '/');
    }
  });
  return out;
}

const cache = new Map();

// The RegExp for `pattern`, matching a `/`-separated path relative to the
// pattern's base. `null` for a pattern too long to be sensible.
function toRegExp(pattern) {
  if (typeof pattern !== 'string' || pattern.length > MAX_PATTERN) return null;
  let regexp = cache.get(pattern);
  if (regexp === undefined) {
    let source = pattern.replace(/^\.\//, '').replace(/^\/+/, '');
    // No slash: a name, at any depth.
    const anywhere = !source.includes('/');
    try {
      regexp = new RegExp('^' + (anywhere ? '(?:.*/)?' : '') + pathSource(source) + '$');
    } catch {
      regexp = null;
    }
    if (cache.size > 512) cache.clear();
    cache.set(pattern, regexp);
  }
  return regexp;
}

// `new RelativePattern(base, pattern)`: `base` is a WorkspaceFolder, a Uri or
// a path.
class RelativePattern {
  constructor(base, pattern) {
    this.pattern = pattern;
    if (typeof base === 'string') {
      this.baseUri = Uri.file(base);
    } else if (base && base.uri) {
      this.baseUri = base.uri;
    } else {
      this.baseUri = base;
    }
  }

  get base() {
    return this.baseUri.fsPath;
  }
}

// Whether the absolute `fsPath` is matched by `pattern` (a string, matched
// against the path relative to `root`, or a RelativePattern).
function matches(pattern, fsPath, root) {
  const slashed = fsPath.replace(/\\/g, '/');
  let base = root;
  let source = pattern;
  if (pattern instanceof RelativePattern) {
    base = pattern.baseUri.fsPath;
    source = pattern.pattern;
  } else if (pattern && typeof pattern === 'object' && 'pattern' in pattern) {
    base = pattern.baseUri ? pattern.baseUri.fsPath : root;
    source = pattern.pattern;
  }
  const regexp = toRegExp(source);
  if (!regexp) return false;
  let relative = slashed;
  if (base) {
    const prefix = base.replace(/\\/g, '/').replace(/\/+$/, '') + '/';
    if (!slashed.startsWith(prefix)) return false;
    relative = slashed.slice(prefix.length);
  } else {
    relative = slashed.replace(/^\/+/, '');
  }
  return regexp.test(relative);
}

module.exports = { toRegExp, matches, RelativePattern };
