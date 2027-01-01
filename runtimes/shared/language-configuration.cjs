'use strict';

// `languages.setLanguageConfiguration`: told to the editor in the form of a
// `language-configuration.json` file, which the host reads already. After
// `extHostLanguageFeatures.ts` (src/vs/workbench/api/common).

const { isEndless, setWordPattern } = require('./words.cjs');

const INDENT_ACTIONS = ['none', 'indent', 'indentOutdent', 'outdent']; // IndentAction
const TOKEN_TYPES = ['other', 'comment', 'string', 'regex']; // SyntaxTokenType

const pattern = (value) => value && { pattern: value.source, flags: value.flags };
// Without the fields that are not set.
const plain = (object) => JSON.parse(JSON.stringify(object));

function enterRule({ beforeText, afterText, previousLineText, action }) {
  return {
    beforeText: pattern(beforeText),
    afterText: pattern(afterText),
    previousLineText: pattern(previousLineText),
    action: {
      indent: INDENT_ACTIONS[action.indentAction],
      appendText: action.appendText,
      removeText: action.removeText,
    },
  };
}

function toFile(configuration) {
  const { comments, brackets, wordPattern, indentationRules, onEnterRules } = configuration;
  // The second is how it was written before `autoClosingPairs`.
  const pairs =
    configuration.autoClosingPairs || (configuration.__characterPairSupport || {}).autoClosingPairs;
  return plain({
    comments,
    brackets,
    wordPattern: pattern(wordPattern),
    autoClosingPairs:
      pairs &&
      pairs.map(({ open, close, notIn }) => ({
        open,
        close,
        notIn: notIn && notIn.map((type) => (typeof type === 'number' ? TOKEN_TYPES[type] : type)),
      })),
    indentationRules: indentationRules && {
      increaseIndentPattern: pattern(indentationRules.increaseIndentPattern),
      decreaseIndentPattern: pattern(indentationRules.decreaseIndentPattern),
      indentNextLinePattern: pattern(indentationRules.indentNextLinePattern),
      unIndentedLinePattern: pattern(indentationRules.unIndentedLinePattern),
    },
    onEnterRules: onEnterRules && onEnterRules.map(enterRule),
  });
}

module.exports = function createLanguageConfigurations(send, Disposable) {
  let nextKey = 1;
  return function setLanguageConfiguration(languageId, configuration) {
    const language = String(languageId);
    const { wordPattern } = configuration;
    if (wordPattern && isEndless(wordPattern)) {
      throw new Error(
        `Invalid language configuration: wordPattern '${wordPattern}' is not allowed to match the empty string.`,
      );
    }
    const key = String(nextKey++);
    const told = toFile(configuration);
    setWordPattern(language, wordPattern);
    send({ type: 'set_language_configuration', key, language, configuration: told });
    // As in VS Code, the word pattern outlives the registration.
    return new Disposable(() => send({ type: 'set_language_configuration', key, language }));
  };
};
