'use strict';

// Status bar items (`window.createStatusBarItem`) and progress
// (`window.withProgress`), sent to the editor as they are now: an extension
// that sets five properties in a row tells once, as in VS Code
// (`extHostStatusBar.ts` in src/vs/workbench/api/common).

const { markupToWire } = require('./languages.cjs').wire;

const MAX_TEXT = 4096;
// A task that ends sooner shows nothing (`progressService.ts`).
const PROGRESS_DELAY = 150;

const text = (value) =>
  value === undefined || value === null ? undefined : String(value).slice(0, MAX_TEXT);

// A `ThemeColor` is read by its shape: an extension may bundle its own.
function colorToWire(color) {
  if (typeof color === 'string') return { css: color };
  return color && typeof color.id === 'string' ? { theme: color.id } : undefined;
}

function tooltipToWire(tooltip) {
  if (typeof tooltip === 'string') return { value: text(tooltip), markdown: false };
  return tooltip && typeof tooltip.value === 'string'
    ? markupToWire({ value: text(tooltip.value) })
    : undefined;
}

module.exports = function createStatus(send, api) {
  const shown = new Map(); // by key: the items on the bar
  const running = new Map(); // by key: the sources of the tasks' tokens
  let nextKey = 1;

  function createItem(idOrAlignment, alignmentOrPriority, priority) {
    const named = typeof idOrAlignment === 'string';
    const { Left } = api.StatusBarAlignment;
    const key = String(nextKey++);
    const fields = {
      name: undefined,
      text: '',
      tooltip: undefined,
      color: undefined,
      backgroundColor: undefined,
      command: undefined,
      accessibilityInformation: undefined,
    };
    const fixed = {
      id: named ? idOrAlignment : undefined,
      alignment: (named ? alignmentOrPriority : idOrAlignment) || Left,
      priority: named ? priority : alignmentOrPriority,
    };
    let visible = false;
    let disposed = false;
    let timer;

    const tell = () => {
      timer = undefined;
      const { command } = fields;
      send({
        type: 'set_status_item',
        key,
        item: {
          text: text(fields.text) || '',
          name: text(fields.name),
          tooltip: tooltipToWire(fields.tooltip),
          color: colorToWire(fields.color),
          background: fields.backgroundColor && text(fields.backgroundColor.id),
          command: command && text(typeof command === 'string' ? command : command.command),
          left: fixed.alignment === Left,
          priority: Number.isFinite(fixed.priority) ? fixed.priority : undefined,
        },
      });
    };
    const changed = () => {
      if (visible && !disposed && !timer) timer = setTimeout(tell, 0);
    };
    const item = {
      ...fixed,
      show() {
        if (disposed) return;
        visible = true;
        shown.set(key, fields);
        changed();
      },
      hide() {
        clearTimeout(timer);
        timer = undefined;
        visible = false;
        if (shown.delete(key)) send({ type: 'set_status_item', key });
      },
      dispose() {
        item.hide();
        disposed = true;
      },
    };
    for (const name of Object.keys(fields)) {
      Object.defineProperty(item, name, {
        enumerable: true,
        get: () => fields[name],
        set(value) {
          fields[name] = value;
          changed();
        },
      });
    }
    return item;
  }

  const LOCATIONS = { 1: 'source_control', 10: 'window', 15: 'notification' };

  async function withProgress(options = {}, task) {
    const key = String(nextKey++);
    const source = new api.CancellationTokenSource();
    const { location } = options;
    const state = { message: undefined, percentage: undefined };
    let begun = false;
    const say = (progress) => send({ type: 'progress', key, progress });
    const timer = setTimeout(() => {
      begun = true;
      running.set(key, source);
      say({
        kind: 'begin',
        title: text(options.title),
        location: LOCATIONS[location] || 'window',
        view: location && typeof location === 'object' ? text(location.viewId) : undefined,
        cancellable: !!options.cancellable,
        ...state,
      });
    }, PROGRESS_DELAY);
    try {
      return await task(
        {
          report(value) {
            if (!value) return;
            if (value.message !== undefined) state.message = text(value.message);
            if (Number.isFinite(value.increment)) {
              const sum = (state.percentage || 0) + value.increment;
              state.percentage = Math.min(Math.max(sum, 0), 100);
            }
            if (begun) say({ kind: 'report', ...state });
          },
        },
        source.token,
      );
    } finally {
      clearTimeout(timer);
      running.delete(key);
      if (begun) say({ kind: 'end' });
    }
  }

  return {
    window: { createStatusBarItem: createItem, withProgress },
    requestTypes: ['execute_status_item'],
    // `true` for a notification, a promise of the response for a request.
    handle(message) {
      if (message.type === 'cancel_progress') {
        const source = running.get(message.key);
        if (source) source.cancel();
        return true;
      }
      if (message.type !== 'execute_status_item') return false;
      return (async () => {
        const { command } = shown.get(message.key) || {};
        if (command) {
          const [name, args] =
            typeof command === 'string' ? [command, []] : [command.command, command.arguments];
          await api.commands.executeCommand(name, ...(args || []));
        }
        return { type: 'command_executed' };
      })();
    },
  };
};
