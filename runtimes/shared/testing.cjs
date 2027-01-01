'use strict';

// Tests (`tests.createTestController`): the tree of tests extensions find,
// and their runs. The items stay here, as in VS Code's extension host
// (`extHostTesting.ts`, `extHostTestItem.ts` in src/vs/workbench/api/common,
// `testItemCollection.ts` in src/vs/workbench/contrib/testing/common), and
// the editor names them by a key. A key is given to a path of ids: a test that
// is found again, by a new item, is the same test.

const { Buffer } = require('buffer');
const { EventEmitter } = require('./workspace.cjs').classes;
const { rangeToWire } = require('./languages.cjs').wire;

const MAX_LINE = 900_000;
const MAX_TEXT = 4096;
const MAX_MESSAGE = 64 * 1024;
const MAX_OUTPUT = 64 * 1024;
// Changes said within this time are told once, as in VS Code.
const FLUSH_DELAY = 200;
// How long a run that is cancelled may take to end.
const CANCEL_DEADLINE = 10_000;
const KINDS = { 1: 'run', 2: 'debug', 3: 'coverage' };

const clip = (value, limit = MAX_TEXT) =>
  value === undefined || value === null ? undefined : String(value).slice(0, limit);
const plain = (value) => (value && typeof value === 'object' ? value.value : value);

/** `items` in parts that fit a line of the protocol each. */
function* parts(items) {
  let part = [];
  let size = 0;
  for (const item of items) {
    const length = Buffer.byteLength(JSON.stringify(item));
    if (size + length > MAX_LINE && part.length) {
      yield part;
      part = [];
      size = 0;
    }
    part.push(item);
    size += length + 1;
  }
  yield part;
}

// What an item is part of: { controller, parent, changed }.
const internals = new WeakMap();

class TestItemCollection {
  #items = new Map();
  #owner;
  #check;

  constructor(owner, check) {
    this.#owner = owner;
    this.#check = check;
  }

  get size() {
    return this.#items.size;
  }

  #adopt(item) {
    const inside = internals.get(item);
    if (inside.parent && inside.parent !== this.#owner) {
      inside.parent.children.delete(item.id);
    }
    inside.parent = this.#owner;
  }

  #changed() {
    internals.get(this.#owner).changed();
  }

  replace(items) {
    const next = new Map();
    for (const item of items) {
      this.#check(item);
      if (next.has(item.id)) {
        throw new Error(`Attempted to insert a duplicate test item ID ${item.id}`);
      }
      next.set(item.id, item);
    }
    const before = this.#items;
    this.#items = next;
    for (const [id, item] of before) {
      if (next.get(id) !== item) internals.get(item).parent = undefined;
    }
    for (const item of next.values()) this.#adopt(item);
    this.#changed();
  }

  forEach(callback, thisArg) {
    for (const item of this.#items.values()) callback.call(thisArg, item, this);
  }

  add(item) {
    this.#check(item);
    const before = this.#items.get(item.id);
    if (before && before !== item) internals.get(before).parent = undefined;
    this.#items.set(item.id, item);
    this.#adopt(item);
    this.#changed();
  }

  delete(id) {
    const item = this.#items.get(id);
    if (!item) return;
    this.#items.delete(id);
    internals.get(item).parent = undefined;
    this.#changed();
  }

  get(id) {
    return this.#items.get(id);
  }

  toJSON() {
    return [...this.#items.values()];
  }

  [Symbol.iterator]() {
    return this.#items.entries();
  }
}

class TestItem {
  constructor(controller, id, label, uri) {
    if (String(id).includes('\0')) {
      throw new Error(`Test IDs may not include the ${JSON.stringify(id)} symbol`);
    }
    const inside = { controller, parent: undefined, changed: controller.changed };
    internals.set(this, inside);
    const children = new TestItemCollection(this, controller.check);
    Object.defineProperties(this, {
      id: { value: id, enumerable: true },
      uri: { value: uri, enumerable: true },
      children: { value: children, enumerable: true },
      parent: { get: () => (inside.parent === controller.root ? undefined : inside.parent) },
    });
    const fields = {
      label,
      description: undefined,
      sortText: undefined,
      range: undefined,
      error: undefined,
      tags: [],
      busy: false,
      canResolveChildren: false,
    };
    for (const name of Object.keys(fields)) {
      Object.defineProperty(this, name, {
        enumerable: true,
        get: () => fields[name],
        set(value) {
          fields[name] = value;
          inside.changed();
        },
      });
    }
  }
}

module.exports = function createTesting(send, api) {
  const controllers = new Map(); // by id
  const runs = new Map(); // by key: those not ended
  const requests = new WeakMap(); // the editor's requests → their run
  let nextRun = 1;

  class Controller {
    constructor(id, label) {
      this.id = id;
      this.label = label;
      this.refreshHandler = undefined;
      this.resolveHandler = undefined;
      this.profiles = new Map(); // by key
      this.keys = new Map(); // path of ids → key
      this.sent = new Map(); // key → what the editor knows of the test
      this.items = new Map(); // key → item, as last told
      this.resolved = new WeakSet();
      this.timer = undefined;
      this.disposed = false;
      this.changed = () => {
        if (!this.timer && !this.disposed) {
          this.timer = setTimeout(() => this.flush(), FLUSH_DELAY);
          this.timer.unref?.();
        }
      };
      this.check = (item) => {
        const inside = item && internals.get(item);
        if (!inside) {
          throw new Error(
            `TestItem with ID "${item && item.id}" is invalid. Make sure to create it from the createTestItem method.`,
          );
        }
        if (inside.controller !== this) {
          throw new Error(
            `TestItem with ID "${item.id}" is from controller "${inside.controller.id}" and cannot be added as a child of an item from controller "${id}".`,
          );
        }
      };
      this.root = new TestItem(this, id, label, undefined);
    }

    tell() {
      if (this.disposed) return;
      send({
        type: 'set_test_controller',
        controller: this.id,
        state: {
          label: clip(this.label) || '',
          refreshes: typeof this.refreshHandler === 'function',
          resolves: typeof this.resolveHandler === 'function',
          profiles: [...this.profiles].map(([key, profile]) => ({
            key,
            label: clip(profile.label) || '',
            kind: KINDS[profile.kind] || 'run',
            default: !!profile.isDefault,
            tag: profile.tag && clip(profile.tag.id),
            continuous: !!profile.supportsContinuousRun,
          })),
        },
      });
    }

    keyOf(item) {
      const path = [];
      for (let at = item; at && at !== this.root; at = internals.get(at).parent) path.push(at.id);
      const name = path.reverse().join('\0');
      let key = this.keys.get(name);
      if (!key) {
        key = String(this.keys.size + 1);
        this.keys.set(name, key);
      }
      return key;
    }

    /** Tells the editor what changed in the tree since the last time. */
    flush() {
      clearTimeout(this.timer);
      this.timer = undefined;
      if (this.disposed) return;
      const items = new Map();
      const tests = [];
      const sent = new Map();
      const walk = (parent, parentKey) => {
        for (const [, item] of parent.children) {
          const key = this.keyOf(item);
          const test = {
            key,
            parent: parentKey,
            label: clip(item.label) || '',
            uri: item.uri && item.uri.toString(),
            range: item.range && rangeToWire(item.range),
            description: clip(item.description),
            sort: clip(item.sortText),
            error: clip(plain(item.error)),
            tags: (item.tags || []).map((tag) => clip(tag.id)),
            busy: !!item.busy,
            resolves:
              !!item.canResolveChildren && !!this.resolveHandler && !this.resolved.has(item),
          };
          const text = JSON.stringify(test);
          items.set(key, item);
          sent.set(key, text);
          if (this.sent.get(key) !== text) tests.push(test);
          walk(item, key);
        }
      };
      walk(this.root, undefined);
      const removed = [...this.sent.keys()].filter((key) => !sent.has(key));
      this.items = items;
      this.sent = sent;
      if (!tests.length && !removed.length) return;
      let first = true;
      for (const part of parts(tests)) {
        send({
          type: 'change_tests',
          controller: this.id,
          tests: part,
          removed: first ? removed : [],
        });
        first = false;
      }
    }

    /** The key of a test the editor was told of. */
    known(item) {
      this.check(item);
      const key = this.keyOf(item);
      if (this.items.get(key) !== item) this.flush();
      return key;
    }

    async resolve(item) {
      if (!this.resolveHandler || (item && !item.canResolveChildren)) return;
      const about = item || this.root;
      if (this.resolved.has(about)) return;
      this.resolved.add(about);
      try {
        await this.resolveHandler(item);
      } catch (error) {
        process.stderr.write(`test controller ${this.id}: ${(error && error.stack) || error}\n`);
      }
      this.flush();
    }
  }

  // --------------------------------------------------------------- runs

  /** What the editor shows as one run: it may be made of several `TestRun`s. */
  class Run {
    constructor(controller, key, name) {
      this.controller = controller;
      this.key = key;
      this.source = new api.CancellationTokenSource();
      this.disposed = new EventEmitter();
      this.open = new Set();
      this.handling = false;
      this.name = name;
      runs.set(key, this);
      this.say({ kind: 'begin', name: clip(name) });
    }

    say(event) {
      send({ type: 'test_run', controller: this.controller.id, run: this.key, event });
    }

    cancel() {
      if (this.source.token.isCancellationRequested) {
        this.force();
        return;
      }
      this.source.cancel();
      this.deadline = setTimeout(() => this.force(), CANCEL_DEADLINE);
      this.deadline.unref?.();
    }

    force() {
      this.handling = false;
      for (const run of [...this.open]) run.end();
      this.settle();
    }

    settle() {
      if (this.handling || this.open.size || !runs.delete(this.key)) return;
      clearTimeout(this.deadline);
      this.say({ kind: 'end' });
      this.disposed.fire(undefined);
    }

    create(name, persist) {
      const { controller } = this;
      let ended = false;
      const messagesOf = (test, messages) =>
        (Array.isArray(messages) ? messages : [messages]).filter(Boolean).map((message) => {
          const at = message.location || (test.range && test);
          return {
            text: clip(plain(message.message), MAX_MESSAGE) || '',
            expected: clip(message.expectedOutput, MAX_MESSAGE),
            actual: clip(message.actualOutput, MAX_MESSAGE),
            uri: at && at.uri && at.uri.toString(),
            range: at && at.range && rangeToWire(at.range),
          };
        });
      const mutate =
        (state, withMessages) =>
        (test, ...rest) => {
          if (ended) {
            process.stderr.write(
              `Setting the state of test "${test.id}" is a no-op after the run ends.\n`,
            );
            return;
          }
          const key = controller.known(test);
          const messages = withMessages ? messagesOf(test, rest.shift()) : [];
          const [duration] = rest;
          // Many long messages: in several lines, the last says the state.
          const all = [...parts(messages)];
          const final = all.pop();
          for (const part of all) this.say({ kind: 'messages', test: key, messages: part });
          this.say({
            kind: 'state',
            test: key,
            state,
            duration: Number.isFinite(duration) ? duration : undefined,
            messages: final,
          });
        };
      const run = {
        name,
        token: this.source.token,
        isPersisted: !!persist,
        onDidDispose: this.disposed.event,
        enqueued: mutate('queued'),
        started: mutate('running'),
        skipped: mutate('skipped'),
        passed: mutate('passed'),
        failed: mutate('failed', true),
        errored: mutate('errored', true),
        appendOutput: (output, location, test) => {
          if (ended) return;
          const key = test && controller.known(test);
          const text = String(output);
          for (let at = 0; at < text.length; at += MAX_OUTPUT) {
            this.say({
              kind: 'output',
              text: text.slice(at, at + MAX_OUTPUT),
              test: key,
              uri: location && location.uri && location.uri.toString(),
              range: location && location.range && rangeToWire(location.range),
            });
          }
        },
        addCoverage() {},
        end: () => {
          if (ended) return;
          ended = true;
          this.open.delete(run);
          this.settle();
        },
      };
      this.open.add(run);
      return run;
    }
  }

  async function runTests({ controller: id, run: key, profile: profileKey, include, exclude }) {
    const controller = controllers.get(id);
    const profile = controller && controller.profiles.get(profileKey);
    const gone = () => {
      send({ type: 'test_run', controller: id, run: key, event: { kind: 'begin' } });
      send({ type: 'test_run', controller: id, run: key, event: { kind: 'end' } });
    };
    if (!profile) return gone();
    const found = (keys) => keys.map((each) => controller.items.get(each)).filter(Boolean);
    const included = include && found(include);
    if (included && !included.length) return gone();
    const run = new Run(controller, key, profile.label);
    const request = new api.TestRunRequest(included, found(exclude || []), profile, false, true);
    requests.set(request, run);
    run.handling = true;
    try {
      await profile.runHandler(request, run.source.token);
    } catch (error) {
      const text = String((error && error.stack) || error);
      process.stderr.write(`test run: ${text}\n`);
      run.say({ kind: 'output', text: `${clip(text, MAX_OUTPUT)}\r\n` });
    }
    run.handling = false;
    return run.settle();
  }

  async function refresh(controller) {
    try {
      await controller.refreshHandler?.(new api.CancellationTokenSource().token);
    } catch (error) {
      process.stderr.write(`refreshing tests: ${(error && error.stack) || error}\n`);
    }
  }

  // --------------------------------------------------------------- the API

  function createTestController(id, label) {
    if (controllers.has(id)) {
      throw new Error(`Attempt to insert a duplicate controller with ID "${id}"`);
    }
    const inside = new Controller(id, label);
    controllers.set(id, inside);
    let nextProfile = 1;
    const controller = {
      id,
      items: inside.root.children,
      createRunProfile(name, kind, runHandler, isDefault, tag, supportsContinuousRun) {
        const key = String(nextProfile++);
        const changedDefault = new EventEmitter();
        const fields = {
          label: name,
          isDefault: !!isDefault,
          tag,
          supportsContinuousRun: !!supportsContinuousRun,
        };
        const profile = {
          kind,
          runHandler,
          configureHandler: undefined,
          loadDetailedCoverage: undefined,
          loadDetailedCoverageForTest: undefined,
          onDidChangeDefault: changedDefault.event,
          dispose() {
            if (inside.profiles.delete(key)) inside.tell();
          },
        };
        for (const field of Object.keys(fields)) {
          Object.defineProperty(profile, field, {
            enumerable: true,
            get: () => fields[field],
            set(value) {
              if (fields[field] === value) return;
              fields[field] = value;
              if (inside.profiles.has(key)) inside.tell();
            },
          });
        }
        inside.profiles.set(key, profile);
        inside.tell();
        return profile;
      },
      createTestItem: (itemId, itemLabel, uri) => new TestItem(inside, itemId, itemLabel, uri),
      createTestRun(request, name, persist = true) {
        // One the editor asked for, or the extension's own.
        const run =
          requests.get(request) ||
          new Run(inside, `e${nextRun++}`, name || (request.profile && request.profile.label));
        return run.create(name, persist);
      },
      invalidateTestResults(items) {
        const tests = items && (Array.isArray(items) ? items : [items]);
        send({
          type: 'outdate_tests',
          controller: id,
          tests: tests && tests.map((item) => inside.known(item)),
        });
      },
      dispose() {
        if (inside.disposed) return;
        clearTimeout(inside.timer);
        inside.disposed = true;
        controllers.delete(id);
        send({ type: 'set_test_controller', controller: id });
      },
    };
    for (const field of ['label', 'refreshHandler', 'resolveHandler']) {
      Object.defineProperty(controller, field, {
        enumerable: true,
        get: () => inside[field],
        set(value) {
          inside[field] = value;
          inside.tell();
          if (field === 'resolveHandler') inside.changed();
        },
      });
    }
    inside.tell();
    return controller;
  }

  return {
    tests: { createTestController },
    // `true` for a message about tests.
    handle(message) {
      const controller = controllers.get(message.controller);
      switch (message.type) {
        case 'resolve_tests': {
          const item = message.test && controller && controller.items.get(message.test);
          if (controller && (item || !message.test)) controller.resolve(item);
          return true;
        }
        case 'refresh_tests':
          if (controller) refresh(controller);
          return true;
        case 'run_tests':
          runTests(message);
          return true;
        case 'cancel_test_run': {
          const run = runs.get(message.run);
          if (run) run.cancel();
          return true;
        }
        default:
          return false;
      }
    },
  };
};
