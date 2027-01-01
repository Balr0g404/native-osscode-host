# Plugging an editor into the host

An editor that speaks the Language Server Protocol gets the VS Code extensions
installed on the machine with a language-client configuration and, to be
complete, a small plugin that answers the questions extensions ask. There is no
other API to learn: this page is all of it.

```
editor ──LSP over stdio──▶ native-osscode-lsp ──▶ Node/Deno runtime ──▶ extensions
   ▲                                │
   ├──── osscode/ask (questions) ◀──┤
   └──── osscode/decorations ◀──────┘
```

## 1. Start the server

```
native-osscode-lsp --runtime <host>/runtimes/node/host.js --extensions-dir <folder of extensions>
```

`--extension <folder>` adds one extension; `--extensions-dir` adds every
sub-folder (Open VSX downloads unpacked, VS Code's `~/.vscode/extensions`...).
It serves one client on stdin/stdout. A program that runs the extensions itself
can offer a socket and let editors connect to it with
`native-osscode-lsp --connect <socket>`: every connection shares the same
running extensions.

`--untrusted` tells the extensions the workspace is not trusted
(`vscode.workspace.isTrusted` is `false`, VS Code's Restricted Mode): pass it
for a folder the person did not create or vet, such as a repository they just
cloned. Without it the workspace is trusted. Extensions are not sandboxed
either way; see [SECURITY.md](../SECURITY.md).

`--permissions <file>` limits what extensions may do. The file has a rule for
each extension that needs one, and `default` for the others:

```json
{
  "default": { "read": ["."], "write": ["."], "network": true },
  "esbenp.prettier-vscode": { "read": ["."] },
  "redhat.vscode-yaml": "all"
}
```

`read` and `write` are lists of files and folders, or `"all"`; what can be
written can be read. `network` and `run` (starting programs, loading native
code) are `true` or `false`. What a rule does not name is not allowed, and
`"all"` in place of a rule allows everything. Relative paths are from the folder
the server is started in. The server does not start with a file it does not
understand, nor an extension whose limits the runtime cannot enforce: denying
the network takes Node 25 or later, or Deno. An extension that may run programs
is not limited in fact: read [SECURITY.md](../SECURITY.md) before relying on
this.

`--deno` runs the extensions with Deno; `--runtime` is then
`runtimes/deno/host.js`.

What extensions store (`globalState`, `workspaceState`, downloaded tools) is
kept in the person's data directory, under
`native-osscode-host/extension-storage`. `--storage-dir <folder>` keeps it
elsewhere, for instance to give an editor its own; only the person may be able
to write to that folder.

The socket behind `--connect` is served by the program that runs the
extensions, and whoever can connect to it can run their commands. Create it in
a directory only the person can enter (`$XDG_RUNTIME_DIR` on Linux, mode
`0700`) and give it mode `0600`.

## 2. What plain LSP already gives

Nothing to write in the editor: completion (with `completionItem/resolve`),
hover, definition, formatting and range formatting, code actions, code lenses,
inlay hints, diagnostics, `workspace/executeCommand` (the commands the
extensions declare are advertised in `executeCommandProvider.commands`; the
result of a command comes back as the response), and `workspace/applyEdit` from
the server to the client when the client declares `workspace.applyEdit`. An edit
that creates, renames or deletes files is sent as `documentChanges` to a client
that declares those operations (`workspace.workspaceEdit.resourceOperations`),
and refused for another.
`window/showMessage` and `window/logMessage` carry the extensions' messages and
output. `workspace/didChangeWorkspaceFolders` is honoured, and extensions that
wait for a file in the workspace (`workspaceContains:`) start when it is there.

A client must keep the server's copy of each open document right
(`didOpen`, `didChange`, `didClose`), as any LSP server expects.

## 3. What the editor adds: `osscode/ask`

Extensions ask the person things: an input box, a list to pick from, a message
with buttons, a file dialog, the clipboard. LSP has no request for most of
them, so the server sends its own.

**Opt in.** In `initialize`, the client sends
`capabilities.experimental.osscode.asks = true`. The server's capabilities
answer with `experimental.osscode = { "version": 1, "asks": true, "decorations": true, "active_editor": true, "selections": true, "trees": true, "status": true, "languages": true }`. A client
that does not opt in is never asked: the questions are dismissed, and every
message is shown as a plain `window/showMessage`. A message without buttons is
always a `window/showMessage`, for a client that opted in too: it asks nothing.

**The request.** Server to client, method `osscode/ask`. The params always
carry:

| field | |
| --- | --- |
| `kind` | which question (below) |
| `extension` | id of the extension asking, `publisher.name`: show it, the person should know who is asking |
| `answer` | the key the result uses: `choices`, `uris`, `done` or `text` |

The **result** is an object with that key. Anything else, an error, `null`, or
no answer within ten minutes, is a dismissal: the extension sees "nothing
chosen", and carries on.

| `answer` | result | dismissal |
| --- | --- | --- |
| `choices` | `{ "choices": [index, ...] }` into the question's `items`; one index unless `can_pick_many` | `{ "choices": [] }` |
| `uris` | `{ "uris": ["file:///..."] }` | `{ "uris": [] }` |
| `done` | `{ "done": true }` or `false` | `{ "done": false }` |
| `text` | `{ "text": "..." }`, or `{ "text": null }` | `{ "text": null }` |

**The questions** (fields other than the three above; `?` is optional):

| `kind` | fields | `answer` | what the editor does |
| --- | --- | --- | --- |
| `input_box` | `title?` `prompt?` `value?` `placeholder?` `password` `validation_message?` | `text` | Asks for a line. `validation_message` says why the last answer was refused: ask again and show it |
| `quick_pick` | `items[]` (`label` `description?` `detail?` `picked` `separator`), `can_pick_many`, `title?` `placeholder?` | `choices` | Filterable list. A `separator` item is a heading, not a choice |
| `message` | `severity` (`information` `warning` `error`), `message`, `detail?`, `modal`, `items[]` (button labels; never empty here) | `choices` | Shows the message with the buttons; the index of the one pressed |
| `open_dialog` | `can_select_files` `can_select_folders` `can_select_many` `default_uri?` `title?` `open_label?` `filters[]` (`name`, `extensions`) | `uris` | File chooser |
| `save_dialog` | `default_uri?` `title?` `save_label?` `filters[]` | `uris` | Where to save; one URI |
| `show_document` | `uri`, `selection?` (an LSP range), `preserve_focus`, `preview` | `done` | Opens the file and selects the range |
| `select` | `uri`, `selections[]` (`anchor`, `active`: LSP positions; never empty) | `done` | Moves the cursors of the editor that shows the document, the first being the main one, and scrolls to it. `false` when no editor shows it. An editor with one cursor uses the first |
| `open_external` | `uri` | `done` | Opens a web or mail link in the desktop's handler. Refuse other schemes |
| `clipboard_read` | | `text` | The clipboard's text |
| `clipboard_write` | `text` | `done` | Puts it in the clipboard |
| `save_documents` | `uri?`, `include_untitled` | `done` | Saves that document, or all of them |
| `save_document_as` | `uri` | `uris` | Asks for a name, saves under it, answers the new URI (none if they gave up) |
| `update_workspace_folders` | `start`, `delete_count?`, `add[]` (`uri`, `name`: may be null) | `done` | As `workspace.updateWorkspaceFolders`; `false` when it cannot (a folder already open, not a local folder, nothing to do) |
| `set_language` | `uri`, `language_id` | `done` | Gives the document that language (VS Code's id: `python`, `typescriptreact`...) |
| `execute_command` | `command`, `arguments[]` | `text` | One of the editor's own commands (`workbench.action.files.save`): the JSON of what it returned in `text` (`"null"` for nothing), or `{ "text": null }` when the editor has no such command. The commands of the other extensions are not asked for: the server runs them |

An editor answers what it can and dismisses the rest. A plugin that implements
only `input_box`, `quick_pick` and `message` already runs most extensions.

Limits the server keeps: each text field is cut at 64 KB, a quick pick sends at
most 5000 items and 1 MB of them in all, at most eight questions wait for the
person at once (more are dismissed, a message among them is shown as a
`window/showMessage`), and the client that opted in and connected last is the
one asked. A client that disconnects with a question pending dismisses it at
once. A choice that is a separator, or outside the list, is ignored.

## 4. The active editor and decorations

LSP does not say which document the person is looking at, nor let a server
color the text beyond semantic tokens. Extensions do both: indent guides,
highlighted `TODO`s, messages at the end of a line.

**The active editor.** The client notifies `osscode/didChangeActiveEditor` when
the editor in front of the person changes:

```json
{ "active": "file:///w/a.ts", "visible": ["file:///w/a.ts", "file:///w/b.ts"] }
```

`active` is `null` when no text editor has the focus; without `visible`, the
active editor is the only visible one. Send it after the `didOpen` of the
documents it names. Extensions see it as `window.activeTextEditor` and
`visibleTextEditors`. A client that never sends it has no active editor, and
most extensions then decorate nothing.

**The cursor.** The client notifies `osscode/didChangeSelection` when the
cursor or the selection moves in the editor of an open document:

```json
{
  "uri": "file:///w/a.ts",
  "selections": [
    { "anchor": { "line": 3, "character": 8 }, "active": { "line": 3, "character": 2 } }
  ],
  "kind": "keyboard"
}
```

`active` is the cursor and `anchor` the other end, which is after it in a
selection made backwards; both are the same when nothing is selected. With
several cursors, the main one comes first (at most 8000 are kept). `kind` says
what moved them, `keyboard`, `mouse` or `command`, and is left out when that is
not known. Extensions see them as `TextEditor.selections` and hear of them
through `onDidChangeTextEditorSelection`; without this notification the cursor
stays at the start of the document.

Send it after the `didChange` that moved the cursor, and before
`osscode/didChangeActiveEditor` when another editor becomes active. While the
cursor keeps moving, one every 50 ms or so is enough, as long as the last
position is sent. An extension that moves the cursor asks for it (`select`, in
section 3): notify the new position then too.

**Opt in to decorations** with
`capabilities.experimental.osscode.decorations = true` in `initialize`. The
server then sends two notifications.

`osscode/decorationType` creates a type, or with `"style": null` ends it, along
with every range that has it:

```json
{
  "type": "gruntfuggly.todo-tree/TextEditorDecorationType1",
  "style": {
    "background_color": "#ff000080",
    "color": { "theme": "editorWarning.foreground" },
    "whole_line": false,
    "grows_at_start": true,
    "grows_at_end": true,
    "overview_ruler_lane": "center",
    "after": { "content_text": "to do", "margin": "0 0 0 3em" },
    "light": { "background_color": "#ffeeee" }
  }
}
```

`osscode/decorations` gives the ranges a document has of one type. They replace
the ones it had of that type; an empty list removes them:

```json
{
  "uri": "file:///w/a.ts",
  "type": "gruntfuggly.todo-tree/TextEditorDecorationType1",
  "decorations": [
    {
      "range": { "start": { "line": 1, "character": 3 }, "end": { "line": 1, "character": 7 } },
      "hover": [{ "kind": "markdown", "value": "**to do**" }],
      "after": { "content_text": "by Friday" }
    }
  ]
}
```

| style field | |
| --- | --- |
| `color` `background_color` `border_color` `outline_color` `overview_ruler_color` | `"#rrggbb"`, `"#rrggbbaa"`, or `{ "theme": id }`: a color of VS Code's theme, to map to the editor's own |
| `font_style` `font_weight` `text_decoration` `opacity` `letter_spacing` `cursor` | CSS values, as the extension wrote them (`"700"`, `"underline wavy"`) |
| `border` `border_style` `border_width` `border_radius` `border_spacing` `outline` `outline_style` `outline_width` | CSS values (`"1px solid red"`) |
| `before` `after` | What to draw next to the range, in the line but not in the document: `content_text` (one line, to show as it is) or `content_icon` (a URI), with `color` `background_color` `border_color` `border` `font_style` `font_weight` `text_decoration` `margin` `width` `height` |
| `gutter_icon` `gutter_icon_size` | An icon (a URI) for the margin of the range's first line |
| `overview_ruler_lane` | `left`, `center`, `right` or `full`: where the scroll bar shows `overview_ruler_color` |
| `whole_line` | The background and the border span the line |
| `grows_at_start` `grows_at_end` | Whether text typed at that end of a range joins it |
| `light` `dark` | The fields that differ in a light or a dark theme. They win over the others one by one, within `before` and `after` too |

A decoration can have its own `before`, `after`, `light` and `dark`, which win
over its type's in the same way.

Draw what the editor can and ignore the rest. Until new ranges come, move the
ones there are along with the text as the person types. Forget a document's
ranges when closing it: the server does, and sends them again if they still
hold when it is opened by another client. A type always comes before its
ranges. Icons are `file:` or `data:` URIs most of the time; do not fetch others
without thinking: an extension chose them.

Limits the server keeps: CSS values over 256 bytes are left out, `content_text`
is cut at 4 KB, and there are at most 4096 types, and 50,000 ranges in one
document. One call of an extension carries at most 1 MB of ranges; the rest is
cut.

## 5. Tree views

Many extensions fill a panel with items: bookmarks, `TODO`s, tasks, a
project's structure. The extension gives the items and the editor draws them.

**Opt in** with `capabilities.experimental.osscode.trees = true` in
`initialize`. The server then sends three notifications. An extension is named
by its id and a view by its own, which is unique within the extension.

`osscode/treeView` says which views there are. Those of the extensions'
manifests come right after `initialized`, before the extensions start; each
comes again when the extension changes something, and with `"state": null` when
it is gone:

```json
{
  "extension": "gruntfuggly.todo-tree",
  "view": "todo-tree-view",
  "state": {
    "title": "Tree",
    "container": { "id": "todo-tree-container", "title": "TODOs", "icon": { "light": "file:///...", "dark": "file:///..." } },
    "visible": true,
    "badge": { "value": 4, "tooltip": "4 to do" },
    "can_select_many": false,
    "show_collapse_all": true
  }
}
```

| state field | |
| --- | --- |
| `title` | The view's name |
| `description?` | Next to the title, less prominent |
| `message?` | Text above the items |
| `badge?` | `value`, and `tooltip` (may be null), for the view's icon |
| `container?` | Where VS Code puts it: an `id` with a `title` and an `icon` of the extension's own, or `explorer`, `scm`, `debug`, `test`. Both are null for the latter |
| `visible` | Whether the view's condition (its `when` in the manifest) holds now. Do not show it, nor list it, when `false`; the view is sent again when that changes |
| `can_select_many` `show_collapse_all` | Whether several items can be selected; whether to offer to collapse everything |

`osscode/treeChanged` says what to ask for again: `{ "extension", "view",
"items" }`. With `"items": null`, all that is shown; otherwise each item
replaces the one that has its handle, and its children, if they are shown, are
to be asked for again. Ignore it for a view that is not on screen.

`osscode/treeReveal` asks to show an item: `{ "extension", "view", "path",
"select", "focus", "expand" }`. `path` has the items from the root to that one
(empty: show the view only), `expand` how many levels to expand from it, 0 to 3.

**Requests**, client to server. The params always have `extension` and `view`:

| method | other params | result |
| --- | --- | --- |
| `osscode/treeChildren` | `item?`, a handle; without it, the roots | The items, in order. Starts the extension. Empty when it has not made the view yet: a `treeChanged` comes when it does |
| `osscode/treeItem` | `item` | The item with what the extension only computes on demand, mostly its `tooltip`: ask when the person points at it. `null` when it is gone |
| `osscode/treeMenu` | `item?`, a handle, with its `context?` and the `selected?` handles; without it, the menu of the view's title | The entries to show, in order |
| `osscode/treeExecute` | `item`, `command?`, `selected?` (handles) | `null`, once done. The person picked the item: runs its own command, or `command`, one of the extension's, with the item and the selected ones as arguments |

| item field | |
| --- | --- |
| `handle` | Names the item in its view. It stays the same when the item is still there after a change, so that it can stay expanded and selected |
| `label` | |
| `state` | `leaf` (no children), `collapsed` or `expanded`: how to show it at first. What the person expanded since wins |
| `description?` | After the label, less prominent |
| `tooltip?` | LSP's `MarkupContent` |
| `icon?` | `{ "theme": id, "color": id? }`, one of VS Code's icons by name (`file` and `folder` stand for the icon of the item's `resource`), or `{ "light": uri, "dark": uri }` |
| `resource?` | The URI of the file it stands for |
| `checked?` | It has a check box, in this state |
| `context?` | What the conditions of its menu call `viewItem`: give it back in `osscode/treeMenu` |
| `command?` | It runs a command when picked, for the editor to show so |

**Menus.** The server evaluates the conditions of `contributes.menus`
(`view/title` and `view/item/context`): with the keys extensions set, the
settings the client sent in `workspace/didChangeConfiguration`, the number of
folders. Ask each time a menu opens, as the answer changes. Keys that only VS
Code's own window sets (`focusedView`, `gitOpenRepositoryCount`...) are unset.

| entry field | |
| --- | --- |
| `title` | |
| `command?` `enabled?` | The command it runs, and whether it can now. For an item, give it to `osscode/treeExecute`; for a view's title, run it with `workspace/executeCommand` |
| `entries?` | In place of a command: the entries of a submenu |
| `group?` | Separate the entries of different groups. In a title, those of `navigation` are buttons; on an item, those of `inline` are |
| `icon?` | As an item's |

**What the person does** is the notification `osscode/didChangeTree`:
`{ "extension", "view", "event" }`, where `event` is one of

```json
{ "kind": "visible", "visible": true }
{ "kind": "expanded", "item": "1/src" }
{ "kind": "collapsed", "item": "1/src" }
{ "kind": "selected", "items": ["1/src"] }
{ "kind": "checked", "item": "1/src", "checked": true }
```

Send `visible` when the view comes on screen, before asking for its items: many
extensions compute nothing until then.

Limits the server keeps: texts are cut at 4096 characters, the children of an
item at 1 MB, and there are at most 1024 views.

### Source control

What an extension lists as changes (`scm.createSourceControl`) is a tree view
too, `osscode.scm`, with `scm` as its container: nothing more is needed to show
it. Its first items are the source controls, and in each are the message, which
the person writes when they run the item (`input_box`), the command that
commits, then the groups of files. The menus extensions add to source control
(`scm/title`, `scm/resourceGroup/context`, `scm/resourceState/context`) are
those of the items. The view's `badge` counts the changes.

## 6. The status bar and progress

**Progress** is LSP's own: a client that says `window.workDoneProgress` in its
capabilities gets `window/workDoneProgress/create` and `$/progress`, and may
send `window/workDoneProgress/cancel` for a progress that is `cancellable`. A
task that ends within 150 ms shows nothing.

**Items.** Opt in with `capabilities.experimental.osscode.status = true`. The
server sends `osscode/statusItem` when an item is shown or changes, and with
`"state": null` when it is hidden or gone; those there are already come right
after `initialized`:

```json
{
  "extension": "eamodio.gitlens",
  "item": "3",
  "state": {
    "text": "$(git-commit) You, 2 days ago",
    "alignment": "right",
    "priority": 1000,
    "tooltip": { "kind": "markdown", "value": "**abc123** Fix the door" },
    "command": "gitlens.showQuickCommitFileDetails"
  }
}
```

| state field | |
| --- | --- |
| `text` | May hold VS Code's icons by name: `$(check)`, or `$(sync~spin)` for one that turns. Draw them or take them out |
| `alignment` `priority` | `left` or `right`, and within a side, the higher the further to the left |
| `name?` | What the item is about, for a list of them |
| `tooltip?` | LSP's `MarkupContent` |
| `color?` `background?` | As a decoration's `color`. The background is `statusBarItem.errorBackground` or `statusBarItem.warningBackground` |
| `command?` | It runs a command when picked |

When the person picks an item, the request `osscode/statusExecute`,
`{ "extension", "item" }`, runs its command; the result is `null`. Do not run
`command` directly: its arguments stay in the extension.

At most 1024 items are kept, and texts are cut at 4096 characters.

## 7. Language configurations

An extension can say how a language is written while it runs
(`languages.setLanguageConfiguration`). Opt in with
`capabilities.experimental.osscode.languages = true`: the server sends
`osscode/languageConfiguration`, and the same with `"configuration": null` when
the extension takes it back:

```json
{
  "extension": "example.dollar",
  "item": "1",
  "language": "dollar",
  "configuration": {
    "comments": { "lineComment": "#" },
    "onEnterRules": [
      { "beforeText": "^/\\*\\*", "action": { "indent": "none", "appendText": " * " } }
    ]
  }
}
```

`configuration` is what VS Code's `language-configuration.json` files hold. Its
patterns are JavaScript regular expressions, a text or
`{ "pattern", "flags" }`. It comes over what the editor and the files say of the
language, part by part. The files themselves are not sent: an editor reads them
in the extension's folder (`contributes.languages`).

## 8. Webviews

The server serves each webview at an address of its own on this machine,
`http://127.0.0.1:<port>/<secret>/`. The page there does all of it: the
extension's document, its files, the messages both ways, its state. An editor
only has to show the address.

**In the browser.** A client that says `window.showDocument.support` in its
capabilities, as LSP has it, is asked to open the address with
`window/showDocument` and `"external": true`. Nothing else is needed. Closing
the tab closes the webview; a link in a webview comes the same way.

**In the editor**, when it has a web engine: opt in with
`capabilities.experimental.osscode.webviews = true`. The server then sends
`osscode/webview` instead when a webview opens or changes its title, and with
`"state": null` when it is gone; those there are already come right after
`initialized`:

```json
{
  "extension": "mhutchie.git-graph",
  "webview": "1",
  "state": {
    "title": "Git Graph",
    "viewType": "git-graph",
    "url": "http://127.0.0.1:38601/50a03a9b744a1c78…/"
  }
}
```

`state.view` is there when the webview is the content of a view rather than a
panel: it has the view's id. `osscode/webviewReveal`, `{ "extension",
"webview", "preserveFocus" }`, asks to bring one to the front. Say what the
person does with `osscode/didChangeWebview`, either
`{ "extension", "webview", "closed": true }` or
`{ "extension", "webview", "visible", "active" }`.

**Views.** The views extensions draw come among the tree views, with
`"webview": true` in their state, to a client that opted in to `trees` and to
`webviews`, or to `"webviews": "browser"`, which lists them and keeps opening
webviews in the browser. Such a view has no items: when the person opens it,
send the request `osscode/webviewOpen`, `{ "extension", "view" }`, and its
webview comes. A client with neither runs the command `<view>.focus`, which
the server lists with the others.

An address is a secret: who knows it reads the webview and speaks to the
extension in its place. Do not log it. At most 64 webviews are open at once.

## 9. Tests

**With plain LSP.** Each test an extension finds (`tests.createTestController`)
has a code lens that runs it: `▶ Run test`, then `✓` or `✗` as it went. The
lenses are asked for again through `workspace/codeLens/refresh`, for a client
that supports it. Why a test failed is a diagnostic where it failed, the run is
a progress (`$/progress`) that can be cancelled, what the tests print goes to
`window/logMessage`, and `window/showMessage` says how the run ended. The
command `osscode.tests.runAll` runs every test that was found. Tests are looked
for when the lenses of a document are first asked for. Where an extension has a
lens of its own, there is no other.

**A list of tests.** Opt in with `capabilities.experimental.osscode.tests =
true`: the lenses and the messages above stop (the diagnostics and the progress
stay), and the server tells what there is, all again after `initialized`:

- `osscode/testController`: `{ "extension", "controller", "state" }`. `state`
  is `{ "label", "refreshes", "resolves", "profiles" }`, or `null` when it is
  gone with its tests. A profile is a way to run tests: `{ "profile", "label",
  "kind", "default", "tag"? }`, where `kind` is `run`, `debug` or `coverage`.
  One with a `tag` runs the tests that have it.
- `osscode/tests`: `{ "extension", "controller", "tests", "removed" }`: those
  that are new or changed, each after its parent, and the ids of those gone.

```json
{
  "test": "4",
  "parent": "2",
  "label": "TestDoor",
  "uri": "file:///work/door_test.go",
  "range": { "start": { "line": 8, "character": 0 }, "end": { "line": 12, "character": 1 } },
  "tags": [],
  "busy": false,
  "resolves": false
}
```

  A test may also have a `description`, a `sortText` and an `error`. Its id
  stays the same when it is found again.
- `osscode/testRun`: `{ "extension", "controller", "run", "event" }`. The
  `kind` of an event is `begin` (with a `name?`), `state`, `output` (`text`,
  `test?`, `uri?`, `range?`) or `end`. A `state` has the `test`, its `state`
  (`queued`, `running`, `passed`, `failed`, `errored`, `skipped`), the
  `duration?` in milliseconds and `messages?`, each `{ "message", "expected"?,
  "actual"?, "uri"?, "range"? }`. Extensions start runs too.
- `osscode/testsOutdated`: the results of `tests`, or of all without it, are of
  another time.

The client sends, each with `extension` and `controller`:

- the request `osscode/testRun` with `include?` (ids; all without it),
  `exclude?` and `profile?` (the usual one without it). The result is
  `{ "run" }`, at once;
- the notifications `osscode/testCancel` with `run` (sent twice, it does not
  wait for the extension), `osscode/testResolve` with `test?` when the person
  opens a test that `resolves`, or the list, and `osscode/testRefresh`.

## 10. Debugging

Editors that debug have a client of the
[Debug Adapter Protocol](https://microsoft.github.io/debug-adapter-protocol/)
(DAP). What an extension adds is which adapter to run, and how. So a debug
session is an address the client connects to, and everything after that is the
DAP, between the client and the adapter.

Any LSP client gets one with `workspace/executeCommand`:

- `osscode.debug.start`, with a configuration as `launch.json` has them, and
  optionally `{ "folder": <uri> }`, its workspace folder (the first one without
  it). The result is `{ "host", "port", "session", "configuration" }`, or `null`
  when the person or the extension gave up;
- `osscode.debug.configurations`, with a type of debugger or nothing: the
  configurations extensions propose. They may ask the person first.

The extension completes the configuration and the server replaces its
`${variables}`: `${file}` and those like it are about the editor the client said
is active (section 4). `${input:...}` are in `launch.json` beside the
configurations: a client replaces them itself, or gives their definitions in the
configuration, as `__inputs`.
Then the client connects, within 30 seconds, and speaks DAP: `initialize`,
`launch` or `attach`, and the rest. The arguments of `launch` do not matter: the
adapter is given the `configuration` above. An address takes one connection. It
is on the machine the server runs on, which a remote client has to reach by a
tunnel of its own, and until then any program of that machine could connect.

`{ "__osscode": { "empty": true } }` stands for no configuration at all: the
extension works out what to run from the active editor, as VS Code does when
there is no `launch.json`. With a `type` beside it, that debugger; without, one
of the language of the active editor.

A client that debugs says so, in `experimental.osscode`: `"debug": true`. It
then also receives:

- the notification `osscode/debuggers`: `{ "debuggers": [{ "type", "label",
  "extension", "languages" }] }`, all there are, each time that changes;
- the request `osscode/startDebugging`: `{ "extension", "configuration" }`: an
  extension starts a session (`debug.startDebugging`, as the "debug test" of a
  test does). The client starts it as it starts its own, with the whole
  configuration, `__osscode` included, and answers `true`, or `false` if it does
  not.

`preLaunchTask` and `postDebugTask` are not run: the client does, or the person.

## 11. A plugin, step by step

1. Start `native-osscode-lsp` as a language server for the languages you want
   (an extension can serve any language, so register it for all of them or for
   a list), with the opt-in capability above.
2. Answer `osscode/ask` for the kinds your editor can show; return `{}` or an
   error for the rest.
3. Apply `workspace/applyEdit` (declare it) and `window/showMessage`.
4. Say which editor is active, and draw the decorations, the tree views and the
   status bar items if the editor can.
5. Say `window.showDocument.support` and open what is asked: webviews show in
   the browser.
6. Show code lenses: they run the extensions' tests.
7. If the editor has a client of the Debug Adapter Protocol, have it connect to
   what `osscode.debug.start` answers.
8. List the server's commands (`executeCommandProvider.commands`) in the
   editor's command palette and call `workspace/executeCommand` for them.

The tests in `crates/native-osscode-lsp/tests/lsp.rs` are a working client: a
script that answers the questions an extension asks
(`the_person_is_asked_through_the_client_and_the_extension_gets_the_answers`).
Proofs of concept for Neovim, Emacs and Kate are in `integrations/`.

## 12. What this does not give an editor

Notebooks and custom editors are not
reachable from here: they need a UI that the host has no way to hand to an
editor yet. Webviews have VS Code's default dark colors, whatever the editor's
theme, and are not restored when the editor starts again. Test coverage is not
told, nor are tests run again as the code changes (`continuous`). Extensions are
not told which thread or frame the person looks at while debugging
(`debug.activeStackItem`), nor of breakpoints before a session has them. The
lines a source control says changed (`quickDiffProvider`) are not told. Nor are
the texts shown in an empty tree view (`viewsWelcome`), drag and drop between
items, and the menus an extension adds to other places than its tree views.
