'use strict';

// Text editor decorations (`window.createTextEditorDecorationType`,
// `TextEditor.setDecorations`), sent to the editor as VS Code's extension
// host sends them to its window: a type's style once, then, for a document,
// the ranges that have it (`extHostTextEditor.ts` and
// `extHostTypeConverters.ts` in src/vs/workbench/api/common).
//
// Colors and the other CSS values go as the extension wrote them: the host
// reads the colors (crates/native-osscode-core/src/decoration.rs).

const { Buffer } = require('buffer');
const { markupToWire, rangeToWire } = require('./languages.cjs').wire;
const { Uri } = require('./workspace.cjs').classes;

// A line longer than 1 MiB is dropped by the host: what does not fit is left
// out, rather than lose all of it.
const MAX_LINE = 1_000_000;

const COLORS = [
  ['backgroundColor', 'background_color'],
  ['borderColor', 'border_color'],
  ['color', 'color'],
];
const STRINGS = [
  ['border', 'border'],
  ['fontStyle', 'font_style'],
  ['fontWeight', 'font_weight'],
  ['textDecoration', 'text_decoration'],
];
const STYLE_COLORS = [
  ...COLORS,
  ['outlineColor', 'outline_color'],
  ['overviewRulerColor', 'overview_ruler_color'],
];
const STYLE_STRINGS = [
  ...STRINGS,
  ['borderRadius', 'border_radius'],
  ['borderSpacing', 'border_spacing'],
  ['borderStyle', 'border_style'],
  ['borderWidth', 'border_width'],
  ['cursor', 'cursor'],
  ['gutterIconSize', 'gutter_icon_size'],
  ['letterSpacing', 'letter_spacing'],
  ['opacity', 'opacity'],
  ['outline', 'outline'],
  ['outlineStyle', 'outline_style'],
  ['outlineWidth', 'outline_width'],
];
const ATTACHMENT_STRINGS = [
  ...STRINGS,
  ['height', 'height'],
  ['margin', 'margin'],
  ['width', 'width'],
];

// A `ThemeColor` is read by its shape: an extension may bundle its own.
function colorToWire(color) {
  if (typeof color === 'string') {
    return { css: color };
  }
  if (color && typeof color.id === 'string') {
    return { theme: color.id };
  }
  return undefined;
}

// `pathOrURIToURI`: a string is a path.
function iconToWire(icon) {
  if (!icon) {
    return undefined;
  }
  return (typeof icon === 'string' ? Uri.file(icon) : icon).toString();
}

// Extensions write `fontWeight: 700` and `opacity: 0.5` where strings are
// documented; VS Code puts either into its style sheet.
function copyInto(wire, options, colors, strings) {
  for (const [from, to] of colors) {
    wire[to] = colorToWire(options[from]);
  }
  for (const [from, to] of strings) {
    const value = options[from];
    if (typeof value === 'string' || typeof value === 'number') {
      wire[to] = String(value);
    }
  }
  return wire;
}

function attachmentToWire(options) {
  if (!options) {
    return undefined;
  }
  const wire = copyInto({}, options, COLORS, ATTACHMENT_STRINGS);
  if (typeof options.contentText === 'string') {
    // Only the first line (`getCSSTextForModelDecorationContentClassName`,
    // abstractCodeEditorService.ts).
    wire.content_text = options.contentText.match(/^.*$/m)[0];
  }
  wire.content_icon = iconToWire(options.contentIconPath);
  return wire;
}

function appearanceToWire(options) {
  if (!options) {
    return undefined;
  }
  const wire = copyInto({}, options, STYLE_COLORS, STYLE_STRINGS);
  wire.gutter_icon = iconToWire(options.gutterIconPath);
  wire.before = attachmentToWire(options.before);
  wire.after = attachmentToWire(options.after);
  return wire;
}

function styleToWire(options) {
  return {
    ...appearanceToWire(options),
    whole_line: !!options.isWholeLine,
    range_behavior: Number(options.rangeBehavior) || 0,
    overview_ruler_lane: Number(options.overviewRulerLane) || undefined,
    light: appearanceToWire(options.light),
    dark: appearanceToWire(options.dark),
  };
}

// Of one range's own options, only the attachments: the rest of its style is
// its type's (`DecorationInstanceRenderOptions`).
function attachmentsToWire(options) {
  return (
    options && {
      before: attachmentToWire(options.before),
      after: attachmentToWire(options.after),
    }
  );
}

module.exports = function createDecorations(send) {
  let nextKey = 1;
  const types = new Set(); // keys of the types not disposed
  const decorated = new WeakMap(); // editor -> keys of the types it has ranges of

  function createType(options) {
    const key = `TextEditorDecorationType${nextKey++}`;
    send({ type: 'create_decoration_type', key, style: styleToWire(options) });
    types.add(key);
    return Object.freeze({
      key,
      dispose() {
        if (types.delete(key)) {
          send({ type: 'remove_decoration_type', key });
        }
      },
    });
  }

  function hoverToWire(message) {
    if (!message) {
      return undefined;
    }
    return (Array.isArray(message) ? message : [message])
      .filter(Boolean)
      .map(markupToWire)
      .filter((markup) => typeof markup.value === 'string');
  }

  function set(editor, type, ranges) {
    const { key } = type;
    const keys = decorated.get(editor) || new Set();
    decorated.set(editor, keys);
    if (!types.has(key) || (ranges.length === 0 && !keys.has(key))) {
      return;
    }
    if (ranges.length === 0) {
      keys.delete(key);
    } else {
      keys.add(key);
    }
    const { document } = editor;
    // Ranges or `DecorationOptions`: the first tells (`isDecorationOptionsArr`).
    const withOptions = ranges.length > 0 && ranges[0].range !== undefined;
    // The editor's model brings ranges into the document (`validateRange`):
    // extensions write "to the end of the line" as a very large character.
    const decorations = Array.from(ranges, (each) => {
      if (!withOptions) {
        return { range: rangeToWire(document.validateRange(each)) };
      }
      const own = each.renderOptions;
      return {
        range: rangeToWire(document.validateRange(each.range)),
        hover: hoverToWire(each.hoverMessage),
        ...attachmentsToWire(own),
        light: own && attachmentsToWire(own.light),
        dark: own && attachmentsToWire(own.dark),
      };
    });
    const message = { type: 'set_decorations', key, uri: document.uri.toString(), decorations };
    while (Buffer.byteLength(JSON.stringify(message)) > MAX_LINE) {
      message.decorations = message.decorations.slice(0, message.decorations.length >> 1);
      process.stderr.write(
        `too many decorations for one document: the first ${message.decorations.length} are kept\n`,
      );
    }
    send(message);
  }

  return { createType, set };
};
