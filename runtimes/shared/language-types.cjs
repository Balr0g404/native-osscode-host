'use strict';

// The classes of the language features that are more than constructor
// arguments stored by name: they validate, default fields to empty arrays,
// or build an encoding. Ported from VS Code's `extHostTypes.ts` (MIT); the
// plain data ones (`FoldingRange`, `InlayHint`, `Color`, ...) come from
// `types.cjs`. A bundle of the original would load hundreds of unused
// classes (see vendor/vscode-types/build.mjs), so these are written out.

const { Range } = require('./workspace.cjs').classes;

const DocumentHighlightKind = Object.freeze({
  Text: 0,
  Read: 1,
  Write: 2,
  0: 'Text',
  1: 'Read',
  2: 'Write',
});

class DocumentSymbol {
  static validate(candidate) {
    if (!candidate.name) {
      throw new Error('name must not be falsy');
    }
    if (!candidate.range.contains(candidate.selectionRange)) {
      throw new Error('selectionRange must be contained in fullRange');
    }
    if (candidate.children) {
      candidate.children.forEach(DocumentSymbol.validate);
    }
  }

  constructor(name, detail, kind, range, selectionRange) {
    this.name = name;
    this.detail = detail;
    this.kind = kind;
    this.range = range;
    this.selectionRange = selectionRange;
    this.children = [];
    DocumentSymbol.validate(this);
  }
}

class SignatureHelp {
  constructor() {
    this.signatures = [];
    this.activeSignature = 0;
    this.activeParameter = 0;
  }
}

class SignatureInformation {
  constructor(label, documentation) {
    this.label = label;
    this.documentation = documentation;
    this.parameters = [];
  }
}

class ParameterInformation {
  constructor(label, documentation) {
    this.label = label;
    this.documentation = documentation;
  }
}

class DocumentHighlight {
  constructor(range, kind = DocumentHighlightKind.Text) {
    this.range = range;
    this.kind = kind;
  }

  toJSON() {
    return { range: this.range, kind: DocumentHighlightKind[this.kind] };
  }
}

class CodeLens {
  constructor(range, command) {
    this.range = range;
    this.command = command;
  }

  get isResolved() {
    return !!this.command;
  }
}

class SelectionRange {
  constructor(range, parent) {
    this.range = range;
    this.parent = parent;
    if (parent && !parent.range.contains(this.range)) {
      throw new Error('Invalid argument: parent must contain this range');
    }
  }
}

// The constructor takes `item`; the property is `from` / `to`.
class CallHierarchyIncomingCall {
  constructor(item, fromRanges) {
    this.from = item;
    this.fromRanges = fromRanges;
  }
}

class CallHierarchyOutgoingCall {
  constructor(item, fromRanges) {
    this.to = item;
    this.fromRanges = fromRanges;
  }
}

class SemanticTokensLegend {
  constructor(tokenTypes, tokenModifiers = []) {
    this.tokenTypes = tokenTypes;
    this.tokenModifiers = tokenModifiers;
  }
}

class SemanticTokens {
  constructor(data, resultId) {
    this.resultId = resultId;
    this.data = data;
  }
}

class SemanticTokensBuilder {
  constructor(legend) {
    this._prevLine = 0;
    this._prevChar = 0;
    this._dataIsSortedAndDeltaEncoded = true;
    this._data = [];
    this._dataLen = 0;
    this._tokenTypeStrToInt = new Map();
    this._tokenModifierStrToInt = new Map();
    this._hasLegend = false;
    if (legend) {
      this._hasLegend = true;
      legend.tokenTypes.forEach((type, i) => this._tokenTypeStrToInt.set(type, i));
      legend.tokenModifiers.forEach((modifier, i) => this._tokenModifierStrToInt.set(modifier, i));
    }
  }

  push(arg0, arg1, arg2, arg3, arg4) {
    if (
      typeof arg0 === 'number' &&
      typeof arg1 === 'number' &&
      typeof arg2 === 'number' &&
      typeof arg3 === 'number' &&
      (typeof arg4 === 'number' || typeof arg4 === 'undefined')
    ) {
      return this._pushEncoded(arg0, arg1, arg2, arg3, arg4 === undefined ? 0 : arg4);
    }
    if (
      arg0 instanceof Range &&
      typeof arg1 === 'string' &&
      (arg2 === undefined || (Array.isArray(arg2) && arg2.every((m) => typeof m === 'string')))
    ) {
      return this._push(arg0, arg1, arg2);
    }
    throw new Error('Illegal argument');
  }

  _push(range, tokenType, tokenModifiers) {
    if (!this._hasLegend) {
      throw new Error('Legend must be provided in constructor');
    }
    if (range.start.line !== range.end.line) {
      throw new Error('`range` cannot span multiple lines');
    }
    if (!this._tokenTypeStrToInt.has(tokenType)) {
      throw new Error('`tokenType` is not in the provided legend');
    }
    let modifiers = 0;
    for (const modifier of tokenModifiers || []) {
      if (!this._tokenModifierStrToInt.has(modifier)) {
        throw new Error('`tokenModifier` is not in the provided legend');
      }
      modifiers |= (1 << this._tokenModifierStrToInt.get(modifier)) >>> 0;
    }
    this._pushEncoded(
      range.start.line,
      range.start.character,
      range.end.character - range.start.character,
      this._tokenTypeStrToInt.get(tokenType),
      modifiers,
    );
  }

  _pushEncoded(line, char, length, tokenType, tokenModifiers) {
    if (
      this._dataIsSortedAndDeltaEncoded &&
      (line < this._prevLine || (line === this._prevLine && char < this._prevChar))
    ) {
      // The calls were ordered and no longer are: remove the delta encoding.
      this._dataIsSortedAndDeltaEncoded = false;
      const tokenCount = (this._data.length / 5) | 0;
      let prevLine = 0;
      let prevChar = 0;
      for (let i = 0; i < tokenCount; i++) {
        let tokenLine = this._data[5 * i];
        let tokenChar = this._data[5 * i + 1];
        if (tokenLine === 0) {
          tokenLine = prevLine;
          tokenChar += prevChar;
        } else {
          tokenLine += prevLine;
        }
        this._data[5 * i] = tokenLine;
        this._data[5 * i + 1] = tokenChar;
        prevLine = tokenLine;
        prevChar = tokenChar;
      }
    }
    let pushLine = line;
    let pushChar = char;
    if (this._dataIsSortedAndDeltaEncoded && this._dataLen > 0) {
      pushLine -= this._prevLine;
      if (pushLine === 0) {
        pushChar -= this._prevChar;
      }
    }
    this._data[this._dataLen++] = pushLine;
    this._data[this._dataLen++] = pushChar;
    this._data[this._dataLen++] = length;
    this._data[this._dataLen++] = tokenType;
    this._data[this._dataLen++] = tokenModifiers;
    this._prevLine = line;
    this._prevChar = char;
  }

  static _sortAndDeltaEncode(data) {
    const pos = [];
    const tokenCount = (data.length / 5) | 0;
    for (let i = 0; i < tokenCount; i++) {
      pos[i] = i;
    }
    pos.sort((a, b) => {
      const aLine = data[5 * a];
      const bLine = data[5 * b];
      return aLine === bLine ? data[5 * a + 1] - data[5 * b + 1] : aLine - bLine;
    });
    const result = new Uint32Array(data.length);
    let prevLine = 0;
    let prevChar = 0;
    for (let i = 0; i < tokenCount; i++) {
      const src = 5 * pos[i];
      const line = data[src];
      const char = data[src + 1];
      const pushLine = line - prevLine;
      result[5 * i] = pushLine;
      result[5 * i + 1] = pushLine === 0 ? char - prevChar : char;
      result[5 * i + 2] = data[src + 2];
      result[5 * i + 3] = data[src + 3];
      result[5 * i + 4] = data[src + 4];
      prevLine = line;
      prevChar = char;
    }
    return result;
  }

  build(resultId) {
    if (!this._dataIsSortedAndDeltaEncoded) {
      return new SemanticTokens(SemanticTokensBuilder._sortAndDeltaEncode(this._data), resultId);
    }
    return new SemanticTokens(new Uint32Array(this._data), resultId);
  }
}

module.exports = {
  DocumentHighlightKind,
  DocumentSymbol,
  SignatureHelp,
  SignatureInformation,
  ParameterInformation,
  DocumentHighlight,
  CodeLens,
  SelectionRange,
  CallHierarchyIncomingCall,
  CallHierarchyOutgoingCall,
  SemanticTokensLegend,
  SemanticTokens,
  SemanticTokensBuilder,
};
