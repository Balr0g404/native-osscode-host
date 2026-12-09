'use strict';

// Classes of the `vscode` API that have behavior of their own (overloaded
// constructors, static members, an `Error` base) and so are written by hand
// rather than generated as plain data classes (`types.cjs` never replaces
// what is defined here).

const { Uri } = require('./workspace.cjs').classes;

// ------------------------------------------------------------------ tasks

class ShellExecution {
  // (commandLine, options?) or (command, args, options?)
  constructor(commandOrLine, argsOrOptions, options) {
    if (Array.isArray(argsOrOptions)) {
      this.command = commandOrLine;
      this.args = argsOrOptions;
      this.options = options;
    } else {
      this.commandLine = commandOrLine;
      this.options = argsOrOptions;
    }
  }
}

class ProcessExecution {
  // (process, options?) or (process, args, options?)
  constructor(process, argsOrOptions, options) {
    this.process = process;
    if (Array.isArray(argsOrOptions)) {
      this.args = argsOrOptions;
      this.options = options;
    } else {
      this.args = [];
      this.options = argsOrOptions;
    }
  }
}

class CustomExecution {
  constructor(callback) {
    this.callback = callback;
  }
}

class TaskGroup {
  constructor(id, label) {
    this.id = id;
    this._label = label;
    this.isDefault = undefined;
  }

  get label() {
    return this._label;
  }
}
TaskGroup.Clean = new TaskGroup('clean', 'Clean');
TaskGroup.Build = new TaskGroup('build', 'Build');
TaskGroup.Rebuild = new TaskGroup('rebuild', 'Rebuild');
TaskGroup.Test = new TaskGroup('test', 'Test');

class Task {
  // (definition, scope, name, source, execution?, problemMatchers?); the
  // older form without `scope` is accepted too.
  constructor(
    definition,
    scopeOrName,
    nameOrSource,
    sourceOrExecution,
    executionOrMatchers,
    problemMatchers,
  ) {
    const scoped = typeof scopeOrName !== 'string';
    this.definition = definition;
    this.scope = scoped ? scopeOrName : undefined;
    this.name = scoped ? nameOrSource : scopeOrName;
    this.source = scoped ? sourceOrExecution : nameOrSource;
    this.execution = scoped ? executionOrMatchers : sourceOrExecution;
    const matchers = scoped ? problemMatchers : executionOrMatchers;
    this.problemMatchers = typeof matchers === 'string' ? [matchers] : matchers || [];
    this.isBackground = false;
    this.group = undefined;
    this.presentationOptions = {};
    this.runOptions = {};
    this.detail = undefined;
  }
}

// ------------------------------------------------------------------ views

class TreeItem {
  constructor(labelOrUri, collapsibleState = 0) {
    if (
      labelOrUri instanceof Uri ||
      (labelOrUri && typeof labelOrUri === 'object' && 'scheme' in labelOrUri)
    ) {
      this.resourceUri = labelOrUri;
    } else {
      this.label = labelOrUri;
    }
    this.collapsibleState = collapsibleState;
  }
}

// ----------------------------------------------------------------- errors

class FileSystemError extends Error {
  constructor(messageOrUri) {
    super(
      messageOrUri && typeof messageOrUri === 'object'
        ? messageOrUri.toString(true)
        : String(messageOrUri === undefined ? '' : messageOrUri),
    );
    this.name = 'FileSystemError';
    this.code = 'Unknown';
  }

  static #named(code, message) {
    const error = new FileSystemError(message);
    error.code = code;
    error.name = `${code} (FileSystemError)`;
    return error;
  }

  static FileNotFound(messageOrUri) {
    return FileSystemError.#named('FileNotFound', messageOrUri);
  }

  static FileExists(messageOrUri) {
    return FileSystemError.#named('FileExists', messageOrUri);
  }

  static FileNotADirectory(messageOrUri) {
    return FileSystemError.#named('FileNotADirectory', messageOrUri);
  }

  static FileIsADirectory(messageOrUri) {
    return FileSystemError.#named('FileIsADirectory', messageOrUri);
  }

  static NoPermissions(messageOrUri) {
    return FileSystemError.#named('NoPermissions', messageOrUri);
  }

  static Unavailable(messageOrUri) {
    return FileSystemError.#named('Unavailable', messageOrUri);
  }
}

// ------------------------------------------------------------------ tests

class TestTag {
  constructor(id) {
    this.id = id;
  }
}

class TestMessage {
  constructor(message) {
    this.message = message;
    this.expectedOutput = undefined;
    this.actualOutput = undefined;
    this.location = undefined;
    this.contextValue = undefined;
  }

  static diff(message, expected, actual) {
    const result = new TestMessage(message);
    result.expectedOutput = expected;
    result.actualOutput = actual;
    return result;
  }
}

class TestRunRequest {
  constructor(include, exclude, profile, continuous, preserveFocus = true) {
    this.include = include;
    this.exclude = exclude;
    this.profile = profile;
    this.continuous = continuous;
    this.preserveFocus = preserveFocus;
  }
}

module.exports = {
  ShellExecution,
  ProcessExecution,
  CustomExecution,
  TaskGroup,
  Task,
  TreeItem,
  FileSystemError,
  TestTag,
  TestMessage,
  TestRunRequest,
};
