'use strict';

// `vscode.authentication`. The host has no accounts of its own: sessions
// come from `AuthenticationProvider`s that extensions register (an extension
// can sign in to its own service and offer the session to others). Asking
// for a session of a provider nobody registered gives `undefined`, or
// rejects when the caller insists on one (`createIfNone`), as VS Code does
// for an unknown provider.

const { Disposable, EventEmitter } = require('./workspace.cjs').classes;

module.exports = function createAuthentication() {
  const providers = new Map(); // id -> { label, provider, options, subscription }
  const sessionsChanged = new EventEmitter();

  const scopesOf = (scopes) =>
    Array.isArray(scopes) ? scopes : scopes && scopes.scopes ? scopes.scopes : [];
  const sameScopes = (a, b) => {
    const left = [...a].sort();
    const right = [...b].sort();
    return left.length === right.length && left.every((scope, index) => scope === right[index]);
  };

  return {
    async getSession(providerId, scopeListOrRequest, options = {}) {
      const entry = providers.get(providerId);
      const wanted = options.createIfNone || options.forceNewSession;
      if (!entry) {
        if (wanted) {
          throw new Error(`No authentication provider '${providerId}' is currently registered.`);
        }
        return undefined;
      }
      const scopes = scopesOf(scopeListOrRequest);
      if (!options.forceNewSession) {
        const sessions =
          (await entry.provider.getSessions(scopes, { account: options.account })) || [];
        const found =
          sessions.find((session) => sameScopes(session.scopes || [], scopes)) || sessions[0];
        if (found) {
          return found;
        }
      }
      if (options.createIfNone || options.forceNewSession) {
        return entry.provider.createSession(scopes, { account: options.account });
      }
      return undefined;
    },

    async getAccounts(providerId) {
      const entry = providers.get(providerId);
      if (!entry) {
        return [];
      }
      const sessions = (await entry.provider.getSessions(undefined, {})) || [];
      const accounts = new Map();
      for (const session of sessions) {
        if (session.account) accounts.set(session.account.id, session.account);
      }
      return [...accounts.values()];
    },

    onDidChangeSessions: sessionsChanged.event,

    registerAuthenticationProvider(id, label, provider, options) {
      if (providers.has(id)) {
        throw new Error(`An authentication provider with id '${id}' is already registered.`);
      }
      const entry = { label, provider, options };
      if (typeof provider.onDidChangeSessions === 'function') {
        entry.subscription = provider.onDidChangeSessions(() =>
          sessionsChanged.fire({ provider: { id, label } }),
        );
      }
      providers.set(id, entry);
      return new Disposable(() => {
        providers.delete(id);
        if (entry.subscription) entry.subscription.dispose();
      });
    },
  };
};
