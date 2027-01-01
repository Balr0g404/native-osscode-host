'use strict';

// Proposed APIs (`vscode.proposed.*.d.ts` in src/vscode-dts): VS Code gives
// them to the extensions that name them in `enabledApiProposals`, its own ones
// for the most part. Those here are what VS Code's Git extension needs to
// start, and the same rule holds: an extension that does not name one does not
// see it. What an editor has no place for is accepted, and shown nowhere.

const fs = require('fs');
const path = require('path');
const { Disposable, EventEmitter } = require('./workspace.cjs').classes;

const accepted = () => new Disposable(() => {});
const never = () => new EventEmitter().event;
const enumOf = (values) =>
  Object.freeze({
    ...values,
    ...Object.fromEntries(Object.entries(values).map(([name, value]) => [value, name])),
  });

class TimelineItem {
  constructor(label, timestamp) {
    this.label = label;
    this.timestamp = timestamp;
  }
}

class TabInputTextMultiDiff {
  constructor(textDiffs) {
    this.textDiffs = textDiffs;
  }
}

class TabInputTextMerge {
  constructor(base, input1, input2, result) {
    Object.assign(this, { base, input1, input2, result });
  }
}

const PROPOSALS = {
  timeline: () => ({ root: { TimelineItem }, workspace: { registerTimelineProvider: accepted } }),
  tabInputMultiDiff: () => ({ root: { TabInputTextMultiDiff } }),
  tabInputTextMerge: () => ({ root: { TabInputTextMerge } }),
  quickInputButtonLocation: () => ({
    root: { QuickInputButtonLocation: enumOf({ Title: 1, Inline: 2 }) },
  }),
  scmValidation: () => ({
    root: {
      SourceControlInputBoxValidationType: enumOf({ Error: 0, Warning: 1, Information: 2 }),
    },
  }),
  editSessionIdentityProvider: () => ({
    root: { EditSessionIdentityMatch: enumOf({ Complete: 100, Partial: 50, None: 0 }) },
    workspace: {
      onWillCreateEditSessionIdentity: never(),
      registerEditSessionIdentityProvider: accepted,
    },
  }),
  canonicalUriProvider() {
    const providers = new Map();
    return {
      workspace: {
        registerCanonicalUriProvider(scheme, provider) {
          providers.set(scheme, provider);
          return new Disposable(() => providers.delete(scheme));
        },
        async getCanonicalUri(uri, options, token) {
          const provider = providers.get(uri.scheme);
          return provider && provider.provideCanonicalUri(uri, options, token);
        },
      },
    };
  },
  // What changed in the active editor is the editor's to say: nothing here.
  diffCommand: (api) => ({
    commands: {
      registerDiffInformationCommand: (command, callback, thisArg) =>
        api.commands.registerCommand(command, (...args) => callback.call(thisArg, [], ...args)),
    },
  }),
  quickDiffProvider: () => ({ window: { registerQuickDiffProvider: accepted } }),
};

function enabled(extensionDir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(extensionDir, 'package.json'), 'utf8'))
      .enabledApiProposals;
  } catch {
    return undefined; // said where the extension is loaded
  }
}

/** Adds to `api` the proposals the extension enables. */
module.exports = function addProposals(api, extensionDir) {
  const names = enabled(extensionDir);
  for (const name of Array.isArray(names) ? names : []) {
    // `name@version`, since 1.91.
    const proposal = String(name).split('@')[0];
    if (!Object.prototype.hasOwnProperty.call(PROPOSALS, proposal)) continue;
    const { root = {}, ...namespaces } = PROPOSALS[proposal](api);
    Object.assign(api, root);
    for (const [namespace, members] of Object.entries(namespaces)) {
      Object.assign(api[namespace], members);
    }
  }
};
