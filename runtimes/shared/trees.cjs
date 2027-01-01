'use strict';

// Tree views (`window.createTreeView`, `registerTreeDataProvider`): the
// panels extensions fill with items. The elements stay here, and the editor
// names them by a handle, as VS Code's extension host does
// (`extHostTreeViews.ts` in src/vs/workbench/api/common): it asks for an
// element's children when the person expands it, and for all it shows again
// when the extension says something changed.

const { Buffer } = require('buffer');
const { markupToWire } = require('./languages.cjs').wire;
const { Disposable, EventEmitter, Uri } = require('./workspace.cjs').classes;

// A line longer than 1 MiB is dropped by the host: what does not fit is left
// out, rather than lose all of it.
const MAX_LINE = 1_000_000;
const MAX_TEXT = 4096;
// Changes said within this time are told once, as in VS Code.
const REFRESH_DELAY = 200;

const NEVER_CANCELLED = Object.freeze({
  isCancellationRequested: false,
  onCancellationRequested: new EventEmitter().event,
});

const text = (value) =>
  value === undefined || value === null ? undefined : String(value).slice(0, MAX_TEXT);
const isUri = (value) => !!value && typeof value === 'object' && typeof value.scheme === 'string';
// `pathOrURIToURI`: a string is a path.
const iconUri = (icon) =>
  icon ? (typeof icon === 'string' ? Uri.file(icon) : icon).toString() : undefined;
const basename = (uri) => uri.path.split('/').filter(Boolean).pop() || uri.path;

function labelOf(item) {
  const label = item.label && typeof item.label === 'object' ? item.label.label : item.label;
  if (label !== undefined && label !== null) {
    return String(label);
  }
  return isUri(item.resourceUri) ? basename(item.resourceUri) : '';
}

// A `ThemeIcon` is read by its shape: an extension may bundle its own.
function iconToWire(icon) {
  if (!icon) {
    return undefined;
  }
  if (typeof icon.id === 'string' && !isUri(icon)) {
    return { theme: icon.id, color: icon.color && text(icon.color.id) };
  }
  if (typeof icon === 'string' || isUri(icon)) {
    return { light: iconUri(icon), dark: iconUri(icon) };
  }
  const light = iconUri(icon.light || icon.dark);
  return light && { light, dark: iconUri(icon.dark || icon.light) };
}

function checkedOf(item) {
  const state = item.checkboxState;
  return state === undefined || state === null
    ? undefined
    : (typeof state === 'object' ? state.state : state) === 1;
}

module.exports = function createTrees(send, api) {
  const views = new Map(); // by view id
  // The views on screen, by id: one may be, before the extension makes it.
  const shown = new Set();

  function itemToWire(node) {
    const { handle, item } = node;
    const tooltip =
      typeof item.tooltip === 'string'
        ? { value: text(item.tooltip), markdown: false }
        : item.tooltip && typeof item.tooltip.value === 'string'
          ? markupToWire(item.tooltip)
          : undefined;
    const described =
      item.description === true && isUri(item.resourceUri)
        ? api.workspace.asRelativePath(item.resourceUri)
        : item.description;
    return {
      handle,
      label: text(labelOf(item)),
      description: typeof described === 'string' ? text(described) : undefined,
      tooltip,
      icon: iconToWire(item.iconPath),
      resource: isUri(item.resourceUri) ? item.resourceUri.toString() : undefined,
      collapsible: [1, 2].includes(item.collapsibleState) ? item.collapsibleState : 0,
      context: text(item.contextValue),
      command: item.command && text(item.command.command),
      checked: checkedOf(item),
    };
  }

  // What fits in a message: a folder of 100,000 files is cut, not lost.
  function fitting(items) {
    while (Buffer.byteLength(JSON.stringify(items)) > MAX_LINE) {
      items = items.slice(0, items.length >> 1);
      process.stderr.write(`too many tree items: the first ${items.length} are kept\n`);
    }
    return items;
  }

  class View {
    constructor(id, options) {
      this.id = id;
      this.options = options;
      this.provider = options.treeDataProvider;
      this.nodes = new Map(); // by handle: { handle, element, item, parent, children }
      this.handles = new Map(); // by element
      this.roots = undefined; // handles, once asked for
      this.state = { title: undefined, description: undefined, message: undefined };
      this.selection = [];
      this.visible = false;
      this.disposed = false;
      this.events = {
        onDidExpandElement: new EventEmitter(),
        onDidCollapseElement: new EventEmitter(),
        onDidChangeSelection: new EventEmitter(),
        onDidChangeVisibility: new EventEmitter(),
        onDidChangeCheckboxState: new EventEmitter(),
      };
      const changed = this.provider.onDidChangeTreeData;
      this.subscription = changed && changed.call(this.provider, (what) => this.refresh(what));
    }

    // VS Code's handles (`createHandle`): an item keeps its handle from one
    // refresh to the next, and with it whether it is expanded.
    handleFor(parent, item, taken) {
      if (item.id) {
        return `1/${item.id}`;
      }
      const name = labelOf(item).slice(0, 200);
      for (let index = 0; ; index++) {
        const handle = `${parent ? parent.handle : '0'}/${index}:${name}`;
        if (!taken.has(handle)) {
          return handle;
        }
      }
    }

    forget(handle) {
      const node = this.nodes.get(handle);
      if (!node) return;
      this.nodes.delete(handle);
      if (this.handles.get(node.element) === handle) this.handles.delete(node.element);
      (node.children || []).forEach((child) => this.forget(child));
    }

    async children(parentHandle) {
      const parent = parentHandle === undefined ? undefined : this.nodes.get(parentHandle);
      if (parentHandle !== undefined && !parent) {
        return []; // gone since the editor last heard
      }
      const elements = (await this.provider.getChildren(parent && parent.element)) || [];
      const items = await Promise.all(
        Array.from(elements)
          .filter((element) => element !== undefined && element !== null)
          .map(async (element) => ({ element, item: await this.provider.getTreeItem(element) })),
      );
      if (this.disposed || (parent && this.nodes.get(parentHandle) !== parent)) {
        return [];
      }
      const before = (parent ? parent.children : this.roots) || [];
      const taken = new Set();
      for (const { element, item } of items) {
        if (!item) continue;
        const handle = this.handleFor(parent, item, taken);
        if (taken.has(handle)) {
          throw new Error(`Element with id ${item.id} is already registered`);
        }
        taken.add(handle);
        const known = this.nodes.get(handle);
        if (known && this.handles.get(known.element) === handle) {
          this.handles.delete(known.element);
        }
        this.nodes.set(handle, {
          handle,
          element,
          item,
          parent: parentHandle,
          children: known && known.children,
        });
        this.handles.set(element, handle);
      }
      before.filter((handle) => !taken.has(handle)).forEach((handle) => this.forget(handle));
      const handles = [...taken];
      if (parent) parent.children = handles;
      else this.roots = handles;
      return handles.map((handle) => this.nodes.get(handle));
    }

    // `onDidChangeTreeData`: an element, several, or (nothing) the whole tree.
    refresh(what) {
      const all = what === undefined || what === null;
      this.pending = all || this.pending === true ? true : this.pending || new Set();
      if (this.pending !== true) {
        (Array.isArray(what) ? what : [what]).forEach((each) => this.pending.add(each));
      }
      if (!this.timer) {
        this.flush();
        this.timer = setTimeout(() => {
          this.timer = undefined;
          if (this.pending) this.refresh([]);
        }, REFRESH_DELAY);
        if (this.timer.unref) this.timer.unref();
      }
    }

    async flush() {
      const { pending } = this;
      this.pending = undefined;
      if (this.disposed) return;
      if (pending === true) {
        send({ type: 'tree_changed', view: this.id });
        return;
      }
      const changed = [];
      for (const element of pending) {
        const node = this.nodes.get(this.handles.get(element));
        if (!node) continue; // the editor never saw it
        try {
          const item = await this.provider.getTreeItem(element);
          if (!item || this.nodes.get(node.handle) !== node) continue;
          node.item = item;
          changed.push(itemToWire(node));
        } catch (error) {
          process.stderr.write(`getTreeItem() failed: ${error && error.stack}\n`);
        }
      }
      if (changed.length && !this.disposed) {
        send({ type: 'tree_changed', view: this.id, items: fitting(changed) });
      }
    }

    update(field, value) {
      this.state[field] = value;
      if (this.updating) return;
      // An extension sets several in a row.
      this.updating = true;
      Promise.resolve().then(() => {
        this.updating = false;
        if (!this.disposed) this.tell();
      });
    }

    tell() {
      const { title, description, message, badge } = this.state;
      send({
        type: 'update_tree_view',
        view: this.id,
        state: {
          title: text(title),
          description: text(description),
          message: text(message && typeof message === 'object' ? message.value : message),
          badge: badge && { value: Number(badge.value) || 0, tooltip: text(badge.tooltip) },
          can_select_many: !!this.options.canSelectMany,
          show_collapse_all: !!this.options.showCollapseAll,
        },
      });
    }

    // The node of an element, asking the provider for its ancestors: only
    // what was shown is known.
    async find(element) {
      const known = this.nodes.get(this.handles.get(element));
      if (known) return known;
      if (typeof this.provider.getParent !== 'function') {
        throw new Error(
          `Required registered TreeDataProvider to implement 'getParent' method to access 'reveal' method`,
        );
      }
      const parentElement = await this.provider.getParent(element);
      const parent = parentElement ? await this.find(parentElement) : undefined;
      const wanted = await this.provider.getTreeItem(element);
      const siblings = await this.children(parent && parent.handle);
      const found =
        siblings.find((node) => node.element === element) ||
        siblings.find((node) =>
          wanted.id ? node.item.id === wanted.id : labelOf(node.item) === labelOf(wanted),
        );
      if (!found) {
        throw new Error(`Cannot resolve tree item for element ${labelOf(wanted)}`);
      }
      return found;
    }

    async reveal(element, options = {}) {
      const path = [];
      if (element !== undefined && element !== null) {
        for (
          let node = await this.find(element);
          node;
          node = node.parent === undefined ? undefined : this.nodes.get(node.parent)
        ) {
          path.unshift(itemToWire(node));
        }
      }
      if (this.disposed) return;
      send({
        type: 'reveal_tree_item',
        view: this.id,
        path,
        select: options.select === undefined ? true : !!options.select,
        focus: !!options.focus,
        expand: Number(options.expand) || 0,
      });
    }

    async resolve(handle) {
      const node = this.nodes.get(handle);
      if (!node) return [];
      if (typeof this.provider.resolveTreeItem === 'function' && !node.resolved) {
        const resolved = await this.provider.resolveTreeItem(
          node.item,
          node.element,
          NEVER_CANCELLED,
        );
        node.item = resolved || node.item;
        node.resolved = true;
      }
      return [node];
    }

    async execute({ item: handle, command, selected = [] }) {
      const node = this.nodes.get(handle);
      if (!node) {
        throw new Error('the item is no longer in the tree');
      }
      if (command !== undefined && command !== null) {
        const elements = selected.map((each) => this.nodes.get(each)).filter(Boolean);
        if (this.options.argumentsOf) {
          const chosen = elements.map((each) => each.element);
          const args = this.options.argumentsOf(node.element, chosen);
          await api.commands.executeCommand(command, ...args);
          return;
        }
        await api.commands.executeCommand(
          command,
          node.element,
          elements.length ? elements.map((each) => each.element) : undefined,
        );
        return;
      }
      if (!node.item.command) await this.resolve(handle);
      const own = node.item.command;
      if (own && own.run) {
        await own.run(); // one of this runtime's own (scm.cjs)
      } else if (own && own.command) {
        await api.commands.executeCommand(own.command, ...(own.arguments || []));
      }
    }

    happened(event) {
      const elements = (handles) =>
        handles
          .map((handle) => this.nodes.get(handle))
          .filter(Boolean)
          .map((node) => node.element);
      switch (event.kind) {
        case 'expanded':
        case 'collapsed': {
          const [element] = elements([event.item]);
          if (element === undefined) return;
          const name = event.kind === 'expanded' ? 'onDidExpandElement' : 'onDidCollapseElement';
          this.events[name].fire({ element });
          break;
        }
        case 'selected':
          this.selection = elements(event.items);
          this.events.onDidChangeSelection.fire({ selection: this.selection });
          break;
        case 'visible':
          if (this.visible !== event.visible) {
            this.visible = event.visible;
            this.events.onDidChangeVisibility.fire({ visible: event.visible });
          }
          break;
        case 'checked': {
          const node = this.nodes.get(event.item);
          if (!node || checkedOf(node.item) === undefined) return;
          const state = event.checked ? 1 : 0;
          const before = node.item.checkboxState;
          node.item.checkboxState = typeof before === 'object' ? { ...before, state } : state;
          this.events.onDidChangeCheckboxState.fire({ items: [[node.element, state]] });
          break;
        }
      }
    }

    dispose() {
      if (this.disposed) return;
      this.disposed = true;
      clearTimeout(this.timer);
      if (this.subscription) this.subscription.dispose();
      if (views.get(this.id) === this) {
        views.delete(this.id);
        send({ type: 'remove_tree_view', view: this.id });
      }
      this.nodes.clear();
      this.handles.clear();
    }
  }

  function create(viewId, options) {
    if (!options || !options.treeDataProvider) {
      throw new Error('Options with treeDataProvider is mandatory');
    }
    const id = String(viewId);
    const previous = views.get(id);
    const view = new View(id, options);
    views.set(id, view);
    if (previous) previous.dispose();
    view.tell();
    if (shown.has(id)) {
      // Once the extension listens.
      setTimeout(() => view.happened({ kind: 'visible', visible: true }), 0);
    }
    return view;
  }

  function createTreeView(viewId, options) {
    const view = create(viewId, options);
    const treeView = {
      get selection() {
        return view.selection;
      },
      get visible() {
        return view.visible;
      },
      reveal: (element, revealOptions) => view.reveal(element, revealOptions),
      dispose: () => view.dispose(),
    };
    for (const [name, emitter] of Object.entries(view.events)) {
      treeView[name] = emitter.event;
    }
    for (const field of ['title', 'description', 'message', 'badge']) {
      Object.defineProperty(treeView, field, {
        enumerable: true,
        get: () => view.state[field],
        set: (value) => view.update(field, value),
      });
    }
    return treeView;
  }

  const viewOf = (message) => {
    const view = views.get(message.view);
    if (!view) {
      throw new Error(`no tree view named '${message.view}'`);
    }
    return view;
  };
  const answer = (nodes) => ({ type: 'tree_items', items: fitting(nodes.map(itemToWire)) });
  const requests = {
    // None while the extension has not made the view: it says when it does.
    tree_children: async (message) =>
      answer(views.has(message.view) ? await viewOf(message).children(message.item) : []),
    resolve_tree_item: async (message) => answer(await viewOf(message).resolve(message.item)),
    execute_tree_item: async (message) => {
      await viewOf(message).execute(message);
      return { type: 'command_executed' };
    },
  };

  return {
    window: {
      createTreeView,
      registerTreeDataProvider(viewId, treeDataProvider) {
        const view = create(viewId, { treeDataProvider });
        return new Disposable(() => view.dispose());
      },
    },
    // `<view>.focus`, a command VS Code makes for each view.
    focus(command) {
      const id = command.endsWith('.focus') ? command.slice(0, -'.focus'.length) : undefined;
      const view = id === undefined ? undefined : views.get(id);
      return view && view.reveal(undefined, { focus: true });
    },
    requestTypes: Object.keys(requests),
    // `true` for a notification, a promise of the response for a request.
    handle(message) {
      if (Object.prototype.hasOwnProperty.call(requests, message.type)) {
        return requests[message.type](message);
      }
      if (message.type === 'tree_event') {
        const { view: id, event } = message;
        if (event.kind === 'visible') {
          if (event.visible) shown.add(id);
          else shown.delete(id);
        }
        const view = views.get(id);
        if (view) view.happened(event);
        return true;
      }
      return false;
    },
  };
};
