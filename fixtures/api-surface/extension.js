const vscode = require('vscode');
const fs = require('fs');
const os = require('os');
const path = require('path');

const { commands } = vscode;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
// Waits for the condition; a timeout is an error, not a quiet false.
const until = async (condition, ms = 5000) => {
  const deadline = Date.now() + ms;
  while (!condition() && Date.now() < deadline) await sleep(20);
  if (!condition()) throw new Error(`timed out waiting for: ${condition}`);
  return true;
};
const scratch = (name) => fs.mkdtempSync(path.join(os.tmpdir(), `api-surface-${name}-`));

// A relative path with `/` on every OS, so the test expects one form.
const slashed = (relative) => relative.split(path.sep).join('/');

function activate(context) {
  let trustGrants = 0;
  context.subscriptions.push(
    vscode.workspace.onDidGrantWorkspaceTrust(() => trustGrants++),
    commands.registerCommand('apiSurface.trust', () => ({
      trusted: vscode.workspace.isTrusted,
      grants: trustGrants,
    })),

    commands.registerCommand('apiSurface.l10n', () => [
      vscode.l10n.t('Hello {0}, you are {1}', 'Ada', 36),
      vscode.l10n.t('Named {who}', { who: 'record' }),
      vscode.l10n.t({ message: 'Object {0}', args: ['form'], comment: ['c'] }),
      vscode.l10n.t('Unknown {7} stays'),
      vscode.l10n.bundle === undefined && vscode.l10n.uri === undefined,
    ]),

    commands.registerCommand('apiSurface.authentication', async () => {
      const result = {};
      result.noProvider = await vscode.authentication.getSession('nobody', ['s']);
      try {
        await vscode.authentication.getSession('nobody', ['s'], { createIfNone: true });
        result.insisting = 'resolved';
      } catch (error) {
        result.insisting = error.message;
      }
      const sessions = [];
      const changed = new vscode.EventEmitter();
      const registration = vscode.authentication.registerAuthenticationProvider(
        'fixture',
        'Fixture',
        {
          onDidChangeSessions: changed.event,
          getSessions: async (scopes) =>
            sessions.filter((s) => !scopes || s.scopes.join() === [...scopes].join()),
          createSession: async (scopes) => {
            const session = {
              id: `s${sessions.length + 1}`,
              accessToken: 'tok',
              account: { id: 'a1', label: 'Ada' },
              scopes: [...scopes],
            };
            sessions.push(session);
            changed.fire({ added: [session], removed: [], changed: [] });
            return session;
          },
          removeSession: async () => {},
        },
      );
      let notified = 0;
      vscode.authentication.onDidChangeSessions((e) => {
        if (e.provider.id === 'fixture') notified++;
      });
      result.silent = await vscode.authentication.getSession('fixture', ['read']);
      result.created = (
        await vscode.authentication.getSession('fixture', ['read'], { createIfNone: true })
      ).id;
      result.again = (await vscode.authentication.getSession('fixture', ['read'])).id;
      result.accounts = (await vscode.authentication.getAccounts('fixture')).map((a) => a.label);
      result.notified = notified;
      try {
        vscode.authentication.registerAuthenticationProvider('fixture', 'Again', {});
      } catch (error) {
        result.duplicate = error.message;
      }
      registration.dispose();
      result.afterDispose = await vscode.authentication.getSession('fixture', ['read']);
      return result;
    }),

    commands.registerCommand('apiSurface.proposals', () => [
      typeof vscode.TimelineItem,
      typeof vscode.commands.registerDiffInformationCommand,
    ]),
    commands.registerCommand('apiSurface.files', async () => {
      const root = scratch('files');
      fs.mkdirSync(path.join(root, 'src/deep'), { recursive: true });
      fs.mkdirSync(path.join(root, 'node_modules/dep'), { recursive: true });
      fs.mkdirSync(path.join(root, '.git'));
      for (const file of [
        'a.ts',
        'b.js',
        'src/c.ts',
        'src/deep/d.ts',
        'src/deep/e.md',
        'node_modules/dep/f.ts',
        '.git/g.ts',
      ]) {
        fs.writeFileSync(path.join(root, file), file);
      }
      const rel = (uris) => uris.map((u) => slashed(path.relative(root, u.fsPath))).sort();
      const base = vscode.Uri.file(root);
      const result = {};
      // Extensions call `toString()` on what they read: VS Code gives a `Buffer`.
      result.read = (await vscode.workspace.fs.readFile(vscode.Uri.file(__filename)))
        .toString()
        .slice(0, 12);
      result.allTs = rel(
        await vscode.workspace.findFiles(new vscode.RelativePattern(base, '**/*.ts')),
      );
      result.noExclude = rel(
        await vscode.workspace.findFiles(new vscode.RelativePattern(base, '**/*.ts'), null),
      );
      result.excludeNodeModules = rel(
        await vscode.workspace.findFiles(
          new vscode.RelativePattern(base, '**/*.ts'),
          '**/node_modules/**',
        ),
      );
      result.braces = rel(
        await vscode.workspace.findFiles(new vscode.RelativePattern(base, 'src/**/*.{ts,md}')),
      );
      result.name = rel(await vscode.workspace.findFiles(new vscode.RelativePattern(base, 'd.ts')));
      result.limited = (
        await vscode.workspace.findFiles(new vscode.RelativePattern(base, '**/*'), null, 2)
      ).length;
      result.encoded = Array.from(vscode.workspace.encode('hé'));
      result.decoded = vscode.workspace.decode(new Uint8Array([104, 195, 169]));
      fs.rmSync(root, { recursive: true, force: true });
      return result;
    }),

    commands.registerCommand('apiSurface.watch', async () => {
      const root = scratch('watch');
      fs.mkdirSync(path.join(root, 'sub'));
      const events = [];
      const watcher = vscode.workspace.createFileSystemWatcher(
        new vscode.RelativePattern(vscode.Uri.file(root), '**/*.txt'),
      );
      watcher.onDidCreate((u) => events.push(['create', slashed(path.relative(root, u.fsPath))]));
      watcher.onDidChange((u) => events.push(['change', slashed(path.relative(root, u.fsPath))]));
      watcher.onDidDelete((u) => events.push(['delete', slashed(path.relative(root, u.fsPath))]));
      await sleep(300);
      fs.writeFileSync(path.join(root, 'one.txt'), '1');
      fs.writeFileSync(path.join(root, 'ignored.log'), 'x');
      await until(() => events.some((e) => e[0] === 'create' && e[1] === 'one.txt'));
      await sleep(100);
      const beforeSecondWrite = events.length;
      fs.writeFileSync(path.join(root, 'one.txt'), '2');
      await until(() =>
        events.slice(beforeSecondWrite).some((e) => e[0] === 'change' && e[1] === 'one.txt'),
      );
      fs.writeFileSync(path.join(root, 'sub', 'two.txt'), '3');
      await until(() => events.some((e) => e[1] === 'sub/two.txt'));
      fs.rmSync(path.join(root, 'one.txt'));
      await until(() => events.some((e) => e[0] === 'delete'));
      watcher.dispose();
      fs.rmSync(root, { recursive: true, force: true });
      return {
        created: events
          .filter((e) => e[0] === 'create')
          .map((e) => e[1])
          .sort(),
        changed: events
          .slice(beforeSecondWrite)
          .some((e) => e[0] === 'change' && e[1] === 'one.txt'),
        deleted: events.filter((e) => e[0] === 'delete').map((e) => e[1]),
        ignoredLog: events.some((e) => e[1].endsWith('.log')),
      };
    }),

    commands.registerCommand('apiSurface.open', async () => {
      const root = scratch('open');
      const file = path.join(root, 'sample.py');
      fs.writeFileSync(file, 'print(1)\nprint(2)\n');
      fs.writeFileSync(path.join(root, 'blob.bin'), Buffer.from([1, 0, 2]));
      const opened = [];
      vscode.workspace.onDidOpenTextDocument((d) => opened.push(d.uri.scheme));
      const document = await vscode.workspace.openTextDocument(vscode.Uri.file(file));
      const again = await vscode.workspace.openTextDocument(file);
      const untitled = await vscode.workspace.openTextDocument({
        language: 'markdown',
        content: '# hi',
      });
      const result = {
        languageId: document.languageId,
        lineCount: document.lineCount,
        same: document === again,
        listed: vscode.workspace.textDocuments.includes(document),
        untitled: [untitled.isUntitled, untitled.languageId, untitled.getText()],
        opened,
      };
      for (const target of [path.join(root, 'blob.bin'), path.join(root, 'missing.txt')]) {
        try {
          await vscode.workspace.openTextDocument(target);
          result[path.basename(target)] = 'opened';
        } catch (error) {
          result[path.basename(target)] = error.message.replace(root, '<root>');
        }
      }
      fs.rmSync(root, { recursive: true, force: true });
      return result;
    }),

    commands.registerCommand('apiSurface.task', async () => {
      const log = [];
      vscode.tasks.onDidStartTask((e) => log.push(`start ${e.execution.task.name}`));
      vscode.tasks.onDidEndTaskProcess((e) =>
        log.push(`process ${e.execution.task.name} exit ${e.exitCode}`),
      );
      vscode.tasks.onDidEndTask((e) => log.push(`end ${e.execution.task.name}`));
      const run = async (name, execution) => {
        const before = log.length;
        const task = new vscode.Task(
          { type: 'fixture' },
          vscode.TaskScope.Workspace,
          name,
          'fixture',
          execution,
        );
        await vscode.tasks.executeTask(task);
        await until(() => log.slice(before).some((l) => l.startsWith('end')));
      };
      await run('shell', new vscode.ShellExecution('echo', ['it works', "quote'd"]));
      await run('failing', new vscode.ShellExecution('exit 3'));
      await run(
        'process',
        new vscode.ProcessExecution(process.execPath, ['-e', 'console.log("from node")']),
      );
      await run('missing', new vscode.ProcessExecution('/nonexistent/binary'));
      const registered = vscode.tasks.registerTaskProvider('fixture', {
        provideTasks: () => [
          new vscode.Task(
            { type: 'fixture' },
            vscode.TaskScope.Workspace,
            'provided',
            'fixture',
            new vscode.ShellExecution('true'),
          ),
        ],
        resolveTask: () => undefined,
      });
      const fetched = (await vscode.tasks.fetchTasks({ type: 'fixture' })).map((t) => t.name);
      const none = (await vscode.tasks.fetchTasks({ type: 'other' })).length;
      registered.dispose();
      return { log, fetched, none, running: vscode.tasks.taskExecutions.length };
    }),

    // Ending a task ends what it started.
    commands.registerCommand('apiSurface.group', async () => {
      const marker = path.join(scratch('group'), 'pid');
      const task = new vscode.Task(
        { type: 'fixture' },
        vscode.TaskScope.Workspace,
        'group',
        'fixture',
        process.platform === 'win32'
          ? // No sh: a Node process that starts another one and waits for it.
            new vscode.ProcessExecution(process.execPath, [
              '-e',
              `const c = require('child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 300000)'], { stdio: 'ignore' });
               require('fs').writeFileSync(${JSON.stringify(marker)}, String(c.pid));
               c.on('exit', () => process.exit());`,
            ])
          : new vscode.ShellExecution(`sleep 300 & echo $! > '${marker}'; wait`),
      );
      const execution = await vscode.tasks.executeTask(task);
      await until(() => fs.existsSync(marker) && fs.readFileSync(marker, 'utf8').trim() !== '');
      const pid = Number(fs.readFileSync(marker, 'utf8').trim());
      const aliveBefore = (() => {
        try {
          process.kill(pid, 0);
          return true;
        } catch {
          return false;
        }
      })();
      execution.terminate();
      await until(() => {
        try {
          process.kill(pid, 0);
          return false;
        } catch {
          return true;
        }
      });
      return { aliveBefore, goneAfter: true };
    }),

    // The language features, asked through vscode.execute*Provider.
    commands.registerCommand('apiSurface.providers', async () => {
      const document = await vscode.workspace.openTextDocument({
        language: 'plaintext',
        content: 'hello world',
      });
      const here = new vscode.Position(0, 1);
      const selector = { language: 'plaintext' };
      const subscriptions = [
        vscode.languages.registerHoverProvider(selector, {
          provideHover: () => new vscode.Hover('says hello'),
        }),
        vscode.languages.registerDefinitionProvider(selector, {
          provideDefinition: (doc) => new vscode.Location(doc.uri, new vscode.Range(0, 0, 0, 5)),
        }),
        vscode.languages.registerCompletionItemProvider(selector, {
          provideCompletionItems: () => [
            new vscode.CompletionItem('alpha'),
            new vscode.CompletionItem('beta'),
          ],
        }),
        vscode.languages.registerDocumentSymbolProvider(selector, {
          provideDocumentSymbols: (doc) => [
            new vscode.DocumentSymbol(
              'world',
              '',
              vscode.SymbolKind.Variable,
              new vscode.Range(0, 6, 0, 11),
              new vscode.Range(0, 6, 0, 11),
            ),
          ],
        }),
        vscode.languages.registerDocumentFormattingEditProvider(selector, {
          provideDocumentFormattingEdits: (doc) => [
            vscode.TextEdit.replace(new vscode.Range(0, 0, 0, 5), 'HELLO'),
          ],
        }),
        // A provider for another language is not asked.
        vscode.languages.registerHoverProvider(
          { language: 'json' },
          { provideHover: () => new vscode.Hover('json only') },
        ),
        // One that throws does not hide the others.
        vscode.languages.registerHoverProvider(selector, {
          provideHover: () => {
            throw new Error('broken');
          },
        }),
        // Nor does one that never answers: it is given up on.
        vscode.languages.registerHoverProvider(selector, {
          provideHover: () => new Promise(() => {}),
        }),
      ];
      process.env.OSSCODE_PROVIDER_TIMEOUT_MS = '300';
      const hovers = await vscode.commands.executeCommand(
        'vscode.executeHoverProvider',
        document.uri,
        here,
      );
      const definitions = await vscode.commands.executeCommand(
        'vscode.executeDefinitionProvider',
        document.uri,
        here,
      );
      const completions = await vscode.commands.executeCommand(
        'vscode.executeCompletionItemProvider',
        document.uri,
        here,
      );
      const symbols = await vscode.commands.executeCommand(
        'vscode.executeDocumentSymbolProvider',
        document.uri,
      );
      const edits = await vscode.commands.executeCommand(
        'vscode.executeFormatDocumentProvider',
        document.uri,
        {},
      );
      const none = await vscode.commands.executeCommand(
        'vscode.executeReferenceProvider',
        document.uri,
        here,
      );
      // Results the other handlers return.
      const refs = vscode.languages.registerReferenceProvider(selector, {
        provideReferences: (doc, pos, context) =>
          [new vscode.Location(doc.uri, new vscode.Range(0, 6, 0, 11))].concat(
            context.includeDeclaration
              ? [new vscode.Location(doc.uri, new vscode.Range(0, 0, 0, 5))]
              : [],
          ),
      });
      const references = await vscode.commands.executeCommand(
        'vscode.executeReferenceProvider',
        document.uri,
        here,
      );
      refs.dispose();
      const rename = vscode.languages.registerRenameProvider(selector, {
        provideRenameEdits: (doc, pos, name) => {
          const edit = new vscode.WorkspaceEdit();
          edit.replace(doc.uri, new vscode.Range(0, 0, 0, 5), name);
          return edit;
        },
      });
      const renamed = await vscode.commands.executeCommand(
        'vscode.executeDocumentRenameProvider',
        document.uri,
        here,
        'bonjour',
      );
      rename.dispose();
      const actions = vscode.languages.registerCodeActionsProvider(selector, {
        provideCodeActions: (doc, range, context) => [
          new vscode.CodeAction('fix it', vscode.CodeActionKind.QuickFix),
          new vscode.CodeAction('refactor it', vscode.CodeActionKind.Refactor),
        ],
      });
      const quickFixes = await vscode.commands.executeCommand(
        'vscode.executeCodeActionProvider',
        document.uri,
        new vscode.Range(0, 0, 0, 5),
      );
      actions.dispose();
      subscriptions.forEach((s) => s.dispose());
      return {
        hovers: hovers.map((h) => h.contents.map((c) => (typeof c === 'string' ? c : c.value))),
        definitions: definitions.map((d) => [d.range.start.character, d.range.end.character]),
        completions: completions.items.map((i) => i.label),
        symbols: symbols.map((s) => s.name),
        edits: edits.map((e) => e.newText),
        none,
        references: references.length,
        renamed: renamed && renamed.size,
        actions: quickFixes.map((a) => a.title),
      };
    }),

    commands.registerCommand('apiSurface.terminal', async () => {
      const events = [];
      vscode.window.onDidOpenTerminal((t) => events.push(`open ${t.name}`));
      vscode.window.onDidCloseTerminal((t) => events.push(`close ${t.name}`));
      const terminal = vscode.window.createTerminal({ name: 'fixture' });
      terminal.sendText('echo from-terminal');
      terminal.sendText('exit 0');
      await until(() => terminal.exitStatus !== undefined);
      const closed = terminal.exitStatus && terminal.exitStatus.code;
      const pty = vscode.window.createTerminal({
        name: 'pty',
        pty: (() => {
          const write = new vscode.EventEmitter();
          const close = new vscode.EventEmitter();
          return {
            onDidWrite: write.event,
            onDidClose: close.event,
            open: () => {
              write.fire('pty says hi\r\n');
              close.fire(0);
            },
            close() {},
            handleInput() {},
          };
        })(),
      });
      await until(() => pty.exitStatus !== undefined);
      return {
        events,
        closed,
        ptyClosed: pty.exitStatus && pty.exitStatus.code,
        remaining: vscode.window.terminals.length,
      };
    }),

    commands.registerCommand('apiSurface.accepted', async () => {
      const tree = vscode.window.createTreeView('v', {
        treeDataProvider: { getChildren: () => [], getTreeItem: (e) => e },
      });
      const panel = vscode.window.createWebviewPanel('t', 'Title', vscode.ViewColumn.One, {
        enableScripts: true,
      });
      panel.webview.html = '<p>x</p>';
      const scm = vscode.scm.createSourceControl('git2', 'Git2', vscode.Uri.file('/w'));
      const group = scm.createResourceGroup('changes', 'Changes');
      const controller = vscode.tests.createTestController('c', 'Controller');
      const item = controller.createTestItem('i', 'Item', vscode.Uri.file('/w/a.test.js'));
      controller.items.add(item);
      const child = controller.createTestItem('j', 'Child');
      item.children.add(child);
      const status = vscode.window.setStatusBarMessage('hi', 1);
      const decoration = vscode.window.createTextEditorDecorationType({ color: 'red' });
      const participants = [vscode.chat.createChatParticipant('p', () => {})].map((p) => p.id);
      const disposables = [
        vscode.window.registerTreeDataProvider('w', {
          getChildren: () => [],
          getTreeItem: (e) => e,
        }),
        vscode.window.registerWebviewViewProvider('x', {}),
        vscode.debug.registerDebugConfigurationProvider('node', {}),
        vscode.languages.setLanguageConfiguration('plaintext', {}),
        vscode.lm.registerTool('tool', {}),
      ];
      disposables.forEach((d) => d.dispose());
      let notebookError;
      try {
        await vscode.workspace.openNotebookDocument(vscode.Uri.file('/w/a.ipynb'));
      } catch (error) {
        notebookError = error.message;
      }
      return {
        treeSelection: tree.selection.length,
        webviewHtml: panel.webview.html,
        posted: await panel.webview.postMessage({}),
        scm: [scm.id, group.id, scm.inputBox.value],
        tests: [
          controller.items.size,
          item.children.size,
          child.parent.id,
          item.parent === undefined,
        ],
        decoration: typeof decoration.key,
        participants,
        debug: [
          vscode.debug.activeDebugSession === undefined,
          vscode.debug.breakpoints.length,
          await vscode.debug.startDebugging(undefined, {}),
        ],
        lm: [(await vscode.lm.selectChatModels()).length, vscode.lm.tools.length],
        window: [
          vscode.window.state.focused,
          vscode.window.terminals.length,
          vscode.window.visibleNotebookEditors.length,
        ],
        env: [
          vscode.env.logLevel,
          vscode.env.isAppPortable,
          vscode.env.remoteName === undefined,
          vscode.env.createTelemetryLogger({}).isUsageEnabled,
        ],
        notebookError,
        statusDisposable: typeof status.dispose,
      };
    }),

    commands.registerCommand('apiSurface.classes', () => {
      const shell = new vscode.ShellExecution('ls', ['-l'], { cwd: '/tmp' });
      const line = new vscode.ShellExecution('ls -l');
      const proc = new vscode.ProcessExecution('node', ['-v']);
      const task = new vscode.Task({ type: 'x' }, vscode.TaskScope.Global, 'n', 's', shell, [
        '$tsc',
      ]);
      const item = new vscode.TreeItem('label', vscode.TreeItemCollapsibleState.Collapsed);
      const resourceItem = new vscode.TreeItem(vscode.Uri.file('/a/b'));
      const error = vscode.FileSystemError.FileNotFound('/x');
      const message = vscode.TestMessage.diff('m', 'e', 'a');
      return {
        shell: [shell.command, shell.args, shell.options.cwd, shell.commandLine],
        line: [line.commandLine, line.command],
        proc: [proc.process, proc.args],
        task: [task.name, task.source, task.scope, task.execution === shell, task.problemMatchers],
        groups: [vscode.TaskGroup.Build.id, vscode.TaskGroup.Test.label],
        item: [
          item.label,
          item.collapsibleState,
          resourceItem.resourceUri.path,
          resourceItem.label,
        ],
        error: [error instanceof Error, error.code, error.name, error.message],
        message: [message.expectedOutput, message.actualOutput],
        relative: [
          new vscode.RelativePattern('/base', '*.js').base,
          new vscode.RelativePattern(vscode.Uri.file('/base'), '*.js').baseUri.path,
        ],
      };
    }),

    // Questions to the person; the test scripts the answers, in this order.
    commands.registerCommand('apiSurface.prompts', async () => {
      const result = {};
      result.plain = await vscode.window.showInformationMessage('just a notification');
      result.warning = await vscode.window.showWarningMessage('choose', 'Yes', 'No');
      result.modal = await vscode.window.showErrorMessage(
        'modal',
        { modal: true, detail: 'because' },
        { title: 'Ok' },
      );
      const validated = [];
      result.input = await vscode.window.showInputBox({
        prompt: 'name',
        value: 'a',
        validateInput: (text) => {
          validated.push(text);
          return text.length < 3 ? 'too short' : undefined;
        },
      });
      result.validated = validated;
      result.dismissedInput = await vscode.window.showInputBox();
      result.clipboardRead = await vscode.env.clipboard.readText();
      await vscode.env.clipboard.writeText('copied');
      try {
        await vscode.env.clipboard.readText();
        result.clipboardUnavailable = false;
      } catch (error) {
        result.clipboardUnavailable = error.message;
      }
      result.saveAll = await vscode.workspace.saveAll();
      const file = vscode.Uri.file('/w/a.txt');
      result.save = (await vscode.workspace.save(file)) === undefined ? 'undefined' : 'uri';
      result.saveAs = (await vscode.workspace.saveAs(file)).path;
      result.folders = [
        await vscode.workspace.updateWorkspaceFolders(0, 0, {
          uri: vscode.Uri.file('/w2'),
          name: 'second',
        }),
        await vscode.workspace.updateWorkspaceFolders(5, 0, { uri: vscode.Uri.file('/w3') }),
        await vscode.workspace.updateWorkspaceFolders(0, 0),
      ];
      const box = vscode.window.createInputBox();
      const accepted = [];
      box.onDidAccept(() => accepted.push(box.value));
      const hidden = new Promise((resolve) => box.onDidHide(resolve));
      box.show();
      await hidden;
      result.inputBox = accepted;
      const document = await vscode.workspace.openTextDocument({
        content: 'x',
        language: 'plaintext',
      });
      result.language = (
        await vscode.languages.setTextDocumentLanguage(document, 'markdown')
      ).languageId;
      try {
        await vscode.languages.setTextDocumentLanguage(document, 'json');
      } catch (error) {
        result.languageRefused = error.message.startsWith('the editor did not change the language');
      }
      return result;
    }),

    // What an extension prints must not break the protocol.
    commands.registerCommand('apiSurface.noise', () => {
      console.log('noise on console.log');
      console.info('noise on console.info');
      process.stdout.write('noise on stdout\n');
      // Children that share the extension's stdout.
      const childProcess = require('child_process');
      childProcess.spawnSync('sh', ['-c', 'echo noise from a child'], { stdio: 'inherit' });
      childProcess.spawnSync('sh', ['-c', 'echo noise from a child with fd 1'], {
        stdio: ['ignore', 1, 'inherit'],
      });
      childProcess.execSync('echo noise from execSync', { stdio: 'inherit' });
      childProcess.execFileSync('sh', ['-c', 'echo noise from execFileSync'], { stdio: 'inherit' });
      return 'fine';
    }),

    // Commands that are the editor's own.
    commands.registerCommand('apiSurface.builtins', async () => {
      const result = {};
      result.setContext = await vscode.commands.executeCommand('setContext', 'fixture.on', true);
      result.editorCommand = await vscode.commands.executeCommand('workbench.action.files.save', {
        a: 1,
      });
      try {
        await vscode.commands.executeCommand('not.a.command');
        result.unknown = 'ran';
      } catch (error) {
        result.unknown = error.message;
      }
      result.own = await vscode.commands.executeCommand('apiSurface.noise');
      await vscode.commands.executeCommand('vscode.open', vscode.Uri.file('/w/a.txt'));
      return result;
    }),

    // Which of the given API paths ("window.createTerminal") the shim lacks.
    commands.registerCommand('apiSurface.missing', (paths) =>
      paths.filter((dotted) => {
        let parent = vscode;
        for (const part of dotted.split('.')) {
          if (parent === undefined || parent === null || !(part in Object(parent))) return true;
          parent = parent[part];
        }
        return false;
      }),
    ),

    commands.registerCommand('apiSurface.commands', async () => {
      const seen = [];
      context.subscriptions.push(
        vscode.commands.registerTextEditorCommand(
          'apiSurface.editorCommand',
          (editor, edit, ...args) => {
            seen.push(args);
          },
        ),
      );
      const list = await vscode.commands.getCommands(true);
      return {
        listed: list.includes('apiSurface.editorCommand') && list.includes('apiSurface.l10n'),
        seen,
      };
    }),
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
