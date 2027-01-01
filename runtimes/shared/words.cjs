'use strict';

// What a word is (`TextDocument.getWordRangeAtPosition`): the pattern the
// extension gives, or the one of the document's language, or VS Code's usual
// one. After `wordHelper.ts` (src/vs/editor/common/core) and
// `extHostDocumentData.ts` (src/vs/workbench/api/common).

const SEPARATORS = '`~!@#$%^&*()-=+[{]}\\|;:\'",.<>/?';
// A number, or a run without separators.
const USUAL = new RegExp(
  `(-?\\d*\\.\\d\\w*)|([^${[...SEPARATORS].map((each) => `\\${each}`).join('')}\\s]+)`,
  'g',
);
// How much of a long line is searched, how far back each try starts, and how
// long it may take in all.
const MAX_LINE = 1000;
const WINDOW = 15;
const BUDGET_MS = 150;

const byLanguage = new Map();

// Whether it would find an empty word again and again. Those four are meant to
// match an empty line (`regExpLeadsToEndlessLoop` in strings.ts).
function isEndless(pattern) {
  if (['^', '^$', '$', '^\\s*$'].includes(pattern.source)) return false;
  return !!pattern.exec('') && pattern.lastIndex === 0;
}

function setWordPattern(language, pattern) {
  if (pattern) byLanguage.set(language, pattern);
  else byLanguage.delete(language);
}

function searchable(pattern) {
  if (!pattern) return USUAL;
  if (pattern.global) return pattern;
  return new RegExp(pattern.source, `${pattern.flags.replace('y', '')}g`);
}

// The match that holds `at`, among those from `pattern.lastIndex`; not looked
// for past `stop`, where an earlier try began.
function matchAround(pattern, text, at, stop) {
  let match;
  while ((match = pattern.exec(text))) {
    if (match.index <= at && pattern.lastIndex >= at) return match;
    if (stop > 0 && match.index > stop) return null;
    // An empty match (`^`) would be found for ever.
    if (match[0] === '') pattern.lastIndex += 1;
  }
  return null;
}

// `[start, end]` of the word at `character` of `line`, if there is one.
function wordAt(line, character, language, custom) {
  if (custom && isEndless(custom)) {
    throw new Error(
      `[getWordRangeAtPosition]: ignoring custom regexp '${custom.source}' because it matches the empty string.`,
    );
  }
  const pattern = searchable(custom || byLanguage.get(language));
  const offset = line.length > MAX_LINE ? Math.max(0, character - MAX_LINE / 2) : 0;
  const text = line.length > MAX_LINE ? line.slice(offset, character + MAX_LINE / 2) : line;
  const at = character - offset;
  const began = Date.now();
  let found = null;
  let previous = -1;
  // Further back each time, until going back finds nothing better.
  for (let from = at - WINDOW; Date.now() - began < BUDGET_MS; from -= WINDOW) {
    pattern.lastIndex = Math.max(0, from);
    const match = matchAround(pattern, text, at, previous);
    if (!match && found) break;
    found = match;
    if (from <= 0) break;
    previous = from;
  }
  pattern.lastIndex = 0;
  return found && [offset + found.index, offset + found.index + found[0].length];
}

module.exports = { isEndless, setWordPattern, wordAt };
