-- Headless check of the Neovim integration against a real native-osscode-lsp
-- and a fixture extension: the features come through Neovim's LSP client, and
-- the questions the extension asks are answered by the plugin.
--
--   OSSCODE_LSP=... OSSCODE_RUNTIME=... OSSCODE_FIXTURE=... nvim --headless -u NONE -l test/run.lua

local here = debug.getinfo(1, 'S').source:sub(2):match('(.*)/test/run%.lua$') or '.'
vim.opt.runtimepath:prepend(here)

local failures = {}
local function check(name, condition, detail)
  if condition then
    print('ok   ' .. name)
  else
    print('FAIL ' .. name .. (detail and (': ' .. vim.inspect(detail)) or ''))
    table.insert(failures, name)
  end
end

local function env(name)
  local value = os.getenv(name)
  assert(value and value ~= '', name .. ' is not set')
  return value
end

-- A copy of the fixture as an installed extension; it starts with the editor.
local root = vim.fn.tempname()
local function install(name, from)
  local extension = root .. '/extensions/fixture.' .. name
  vim.fn.mkdir(extension, 'p')
  for _, file in ipairs({ 'extension.js', 'package.json' }) do
    assert(vim.uv.fs_copyfile(from .. '/' .. file, extension .. '/' .. file))
  end
  return extension
end
local extension = install('language-features', env('OSSCODE_FIXTURE'))
install('decorations', env('OSSCODE_FIXTURE') .. '/../decorations')
install('selection', env('OSSCODE_FIXTURE') .. '/../selection')
install('trees', env('OSSCODE_FIXTURE') .. '/../trees')
install('status', env('OSSCODE_FIXTURE') .. '/../status')
install('words', env('OSSCODE_FIXTURE') .. '/../words')
install('testing', env('OSSCODE_FIXTURE') .. '/../testing')
local debugging = install('debugging', env('OSSCODE_FIXTURE') .. '/../debugging')
assert(vim.uv.fs_copyfile(env('OSSCODE_FIXTURE') .. '/../debugging/adapter.js', debugging .. '/adapter.js'))
local webviews = install('webviews', env('OSSCODE_FIXTURE') .. '/../webviews')
vim.fn.mkdir(webviews .. '/media')
for name in vim.fs.dir(env('OSSCODE_FIXTURE') .. '/../webviews/media') do
  assert(vim.uv.fs_copyfile(env('OSSCODE_FIXTURE') .. '/../webviews/media/' .. name, webviews .. '/media/' .. name))
end
local manifest = table.concat(vim.fn.readfile(extension .. '/package.json'), '\n')
manifest = manifest:gsub('onCommand:languageFeatures%.lint', '*')
vim.fn.writefile(vim.split(manifest, '\n'), extension .. '/package.json')

-- nvim-dap, as much as the plugin uses of it.
local dap = { adapters = { inline = 'mine' }, providers = { configs = {} }, started = {} }
function dap.run(configuration)
  dap.adapters[configuration.type](function(where)
    table.insert(dap.started, where)
  end, configuration)
end
package.loaded.dap = dap

local osscode = require('osscode')
osscode.setup({
  server = env('OSSCODE_LSP'),
  runtime = env('OSSCODE_RUNTIME'),
  extensions_dir = root .. '/extensions',
  root_dir = root,
})

vim.cmd('edit ' .. root .. '/a.txt')
vim.bo.filetype = 'plaintext'
vim.api.nvim_buf_set_lines(0, 0, -1, false, { 'hello' })
local client_id = osscode.start(vim.api.nvim_get_current_buf())
local client = vim.lsp.get_client_by_id(client_id)
local ready = vim.wait(20000, function()
  return client and client.initialized and client.server_capabilities ~= nil
end, 50)
check('the server starts and answers initialize', ready)
if not ready then
  vim.cmd('cquit 1')
end
check('it says it asks the person', vim.tbl_get(client.server_capabilities, 'experimental', 'osscode', 'asks') == true)
check('commands can be executed', type(client.server_capabilities.executeCommandProvider) == 'table')

-- A language feature, through Neovim's own client.
vim.wait(2000)
vim.lsp.buf.format({ async = false, timeout_ms = 15000 })
local text = table.concat(vim.api.nvim_buf_get_lines(0, 0, -1, false), '\n')
check('formatting by the extension changed the buffer', text:find('HELLO', 1, true) ~= nil, text)

-- The questions: scripted answers in place of a person.
local asked = {}
vim.ui.input = function(opts, done)
  table.insert(asked, 'input ' .. (opts.prompt or ''))
  done('Ada')
end
vim.ui.select = function(items, opts, done)
  local prompt = opts.prompt or ''
  table.insert(asked, 'select ' .. prompt)
  if prompt:find('Sure?', 1, true) then
    done(items[1], 1) -- Yes
  else
    done(items[2], 2) -- beta
  end
end
local response, err = client:request_sync('workspace/executeCommand', { command = 'languageFeatures.ask', arguments = {} }, 30000)
check('the command ran', response and not response.err, { response, err })
local result = response and response.result
check('the extension got the typed text', result and result.name == 'Ada', result)
check('the extension got the picked item', result and result.pick == 'beta', result)
check('the extension got the pressed button', result and result.button == 'Yes', result)
check('each question named the extension', #asked == 3 and asked[1]:find('language-features', 1, true) ~= nil, asked)

-- A command the editor has not got: the extension is told so.
local unknown = client:request_sync('workspace/executeCommand', { command = 'languageFeatures.unknownCommand', arguments = {} }, 30000)
check('an unknown editor command reaches the extension as such', unknown and type(unknown.result) == 'string' and unknown.result:find('no.such.command', 1, true) ~= nil, unknown)

-- Giving up is a dismissal, not a failure.
vim.ui.input = function(_, done)
  done(nil)
end
vim.ui.select = function(_, _, done)
  done(nil)
end
response = client:request_sync('workspace/executeCommand', { command = 'languageFeatures.ask', arguments = {} }, 30000)
result = response and response.result
-- A JSON null in a result is nil up to Neovim 0.11, vim.NIL from 0.12 on.
local function nothing(value)
  return value == nil or value == vim.NIL
end
check('dismissed questions leave the extension with nothing', result and nothing(result.name) and nothing(result.pick) and nothing(result.button), result)

-- What an extension draws over the active buffer, and nowhere once cleared.
vim.cmd('edit ' .. root .. '/b.txt')
vim.bo.filetype = 'plaintext'
vim.api.nvim_buf_set_lines(0, 0, -1, false, { 'nothing', 'é TODO this' })
osscode.start(vim.api.nvim_get_current_buf())
local function marks()
  local found = {}
  for name, namespace in pairs(vim.api.nvim_get_namespaces()) do
    if name:find('^osscode/') then
      vim.list_extend(found, vim.api.nvim_buf_get_extmarks(0, namespace, 0, -1, { details = true }))
    end
  end
  return found
end
local function run(command)
  return client:request_sync('workspace/executeCommand', { command = 'decorations.' .. command, arguments = {} }, 30000)
end
vim.wait(1000)
run('decorate')
vim.wait(5000, function()
  return #marks() == 4
end, 20)
local todo, after
for _, mark in ipairs(marks()) do
  local details = mark[4]
  if details.sign_text then
    todo = mark
  elseif details.virt_text and details.virt_text[1][1] == 'first' then
    after = mark
  end
end
check('a range is decorated, in bytes', todo and todo[2] == 1 and todo[3] == 3 and todo[4].end_col == 7, marks())
local look = todo and todo[4].hl_group and vim.api.nvim_get_hl(0, { name = todo[4].hl_group }) or {}
check('it has the color, the weight and the underline', look.bg and look.bold and look.underline, look)
check('the text after a line is drawn at its end', after and after[2] == 1 and after[3] == 12, marks())
vim.api.nvim_buf_set_lines(0, 0, 0, false, { 'a new first line' })
check('the range follows the text', vim.iter(marks()):any(function(mark)
  return mark[4].sign_text and mark[2] == 2
end), marks())
run('clear')
check('cleared decorations are gone', vim.wait(5000, function()
  return #marks() == 0
end, 20), marks())

-- Where the cursor is, as an extension reads it, and where it puts it.
local function selection(command, ...)
  local reply = client:request_sync('workspace/executeCommand', { command = 'selection.' .. command, arguments = { ... } }, 30000)
  return reply and reply.result or {}
end
-- Keys typed by a script fire no CursorMoved: the event is given by hand.
local function selected(keys, row, byte)
  vim.cmd('normal! \27')
  vim.api.nvim_win_set_cursor(0, { row, byte })
  vim.cmd('normal! ' .. keys)
  vim.api.nvim_exec_autocmds('CursorMoved', {})
  vim.wait(150)
  return selection('report').selections
end
vim.api.nvim_buf_set_lines(0, 0, -1, false, { 'nothing', 'é😀 TODO this', 'end' })
local function reads(name, keys, row, byte, expected)
  local found = selected(keys, row, byte)
  check(name, vim.deep_equal(found, expected), found)
end
reads('the cursor is where it is, in UTF-16', 'l', 2, 0, { { 1, 1, 1, 1 } })
reads('a selection has the character under the cursor', 'vl', 2, 0, { { 1, 0, 1, 3 } })
reads('a selection made backwards has its cursor first', 'vh', 2, 2, { { 1, 3, 1, 0 } })
reads('a selection of lines has all of them', 'Vj', 1, 3, { { 0, 0, 1, 13 } })
reads('a block is a selection on each line, the cursor line first', '\22j', 2, 2, { { 2, 1, 2, 3 }, { 1, 1, 1, 3 } })
vim.cmd('normal! \27')

local function moved(name, to, mode, row, byte, expected)
  selection('select', { to })
  local ok = vim.wait(3000, function()
    local cursor = vim.api.nvim_win_get_cursor(0)
    return vim.fn.mode() == mode and cursor[1] == row and cursor[2] == byte
  end, 20)
  check(name, ok, { vim.fn.mode(), vim.api.nvim_win_get_cursor(0) })
  vim.wait(150)
  local found = selection('report')
  check(name .. ', and it reads so', vim.deep_equal(found.main, expected or to), found)
end
vim.bo.modified = true
moved('an extension moves the cursor', { 1, 3, 1, 3 }, 'n', 2, 6)
moved('it selects', { 1, 1, 1, 3 }, 'v', 2, 2)
moved('it selects backwards, over lines', { 2, 2, 1, 1 }, 'v', 2, 2)
moved('a cursor alone ends the selection', { 0, 0, 0, 0 }, 'n', 1, 0)

-- A panel an extension fills: opened from the list of views, by its keys.
vim.cmd('enew!')
local offered
vim.ui.select = function(items, opts, done)
  offered = vim.tbl_map(opts.format_item, items)
  for index, item in ipairs(items) do
    if item:find('garden.plants', 1, true) then
      return done(item, index)
    end
  end
end
vim.cmd('OsscodeViews')
check('the views are listed by their name, but those not to show', offered and #offered == 2 and offered[1]:find('Plants', 1, true) ~= nil and offered[2]:find('A view', 1, true) ~= nil, offered)
local panel = vim.api.nvim_get_current_buf()
local function shows(name, expected)
  local function lines()
    return vim.api.nvim_buf_get_lines(panel, 0, -1, false)
  end
  check(name, vim.wait(10000, function()
    return vim.deep_equal(lines(), expected)
  end, 20), lines())
end
local function press(row, keys)
  vim.api.nvim_win_set_cursor(vim.fn.bufwinid(panel), { row, 0 })
  vim.api.nvim_set_current_win(vim.fn.bufwinid(panel))
  vim.api.nvim_feedkeys(vim.keycode(keys), 'xt', false)
end
local function garden(command, ...)
  local reply = client:request_sync('workspace/executeCommand', { command = 'garden.' .. command, arguments = { ... } }, 30000)
  return reply and reply.result
end
shows('a view shows its message and its items', { 'Spring', '▸ trees 2 plants', '▸ flowers 2 plants' })
press(2, '<CR>')
shows('an item is expanded', { 'Spring', '▾ trees 2 plants', '    [ ] oak', '    [ ] elm', '▸ flowers 2 plants' })
press(3, 'x')
press(4, '<CR>')
garden('change', 'rename')
shows('a change is shown, and what was expanded stays so', { 'Spring', '▾ trees 2 plants', '    [ ] oak', '    [ ] ash', '▸ flowers 2 plants' })
local log = (garden('log') or {}).log
check('the extension hears what was done', vim.deep_equal(log, {
  { 'visible', true, true },
  { 'selected', { 'trees' }, { 'trees' } },
  { 'expanded', 'trees' },
  { 'checked', { { 'oak', 1 } } },
  { 'selected', { 'elm' }, { 'elm' } },
  { 'picked', 'elm', 7 },
}), log)
garden('change', 'reveal')
check('an item is revealed', vim.wait(10000, function()
  return vim.api.nvim_win_get_cursor(vim.fn.bufwinid(panel))[1] == 7
end, 20), vim.api.nvim_buf_get_lines(panel, 0, -1, false))
-- Its menus: the entries whose conditions hold, in the picker.
local menus = {}
vim.ui.select = function(items, opts, done)
  table.insert(menus, vim.tbl_map(opts.format_item, items))
  done(items[1], 1)
end
garden('log')
press(1, 'M')
vim.wait(5000, function()
  return #menus == 1
end, 20)
press(7, 'm')
vim.wait(5000, function()
  return #menus == 2
end, 20)
vim.wait(200)
check('the menus offer what their conditions allow', vim.deep_equal(menus, { { 'Sow' }, { 'Water', 'More …' } }), menus)
log = (garden('log') or {}).log
check('what is picked in a menu runs', vim.deep_equal(log, { { 'sown' }, { 'watered', 'rose', vim.NIL } }), log)
press(1, 'q')
check('the panel closes', vim.fn.bufwinid(panel) == -1)

-- How to comment a line, in a language Neovim does not know.
local dollar = vim.api.nvim_create_buf(false, true)
vim.bo[dollar].filetype = 'dollar'
check('nothing says how to comment yet', vim.bo[dollar].commentstring == '', vim.bo[dollar].commentstring)
client:request_sync('workspace/executeCommand', { command = 'words.configure', arguments = {} }, 30000)
check('an extension says how to comment', vim.wait(5000, function()
  return vim.bo[dollar].commentstring == '# %s'
end, 20), vim.bo[dollar].commentstring)

-- The status bar.
local function status(what)
  local reply = client:request_sync('workspace/executeCommand', { command = 'status.run', arguments = { what } }, 30000)
  return reply and reply.result
end
local bar = require('osscode.status')
check('the status bar has the texts, without icons', bar.text() == 'fine', bar.text())
vim.ui.select = function(items, _, done)
  done(items[1], 1)
end
vim.cmd('OsscodeStatus')
check('an item that is picked runs its command', vim.wait(5000, function()
  return vim.deep_equal(status('clicks'), { 'me' })
end, 50), status('clicks'))
status('start')
check('progress is shown by Neovim', vim.wait(5000, function()
  return vim.lsp.status():find('Indexing', 1, true) ~= nil
end, 50))
status('hide')
check('a hidden item is gone', vim.wait(5000, function()
  return bar.text() == ''
end, 20), bar.text())

-- Webviews, in the browser: Neovim answers `window/showDocument` itself.
local opened = {}
vim.ui.open = function(uri)
  table.insert(opened, uri)
  return { wait = function() return { code = 0 } end }
end
client:request_sync('workspace/executeCommand', { command = 'webviews.run', arguments = { 'open' } }, 30000)
check('a webview opens in the browser', vim.wait(5000, function()
  return #opened == 1
end, 20) and opened[1]:find('^http://127%.0%.0%.1:%d+/%x+/$') ~= nil, opened)
vim.ui.select = function(items, options, done)
  for _, item in ipairs(items) do
    if options.format_item(item):find('A view', 1, true) then
      done(item)
    end
  end
end
vim.cmd('OsscodeViews')
check('so does a view the extension draws', vim.wait(5000, function()
  return #opened == 2
end, 20), opened)

-- Tests, by Neovim's own code lenses.
local sums = root .. '/a.sums'
vim.fn.writefile({ '# small', '1 + 1 = 2', '2 + 2 = 5' }, sums)
vim.cmd('edit ' .. vim.fn.fnameescape(sums))
vim.bo.filetype = 'text'
local tests = vim.api.nvim_get_current_buf()
local function lenses()
  local reply = client:request_sync('textDocument/codeLens', { textDocument = { uri = vim.uri_from_bufnr(tests) } }, 30000, tests)
  return reply and reply.result or {}
end
check('tests have lenses', vim.wait(5000, function()
  return #lenses() == 3
end, 100), lenses())
client:exec_cmd(lenses()[1].command, { bufnr = tests })
check('a test that fails has a diagnostic', vim.wait(5000, function()
  return #vim.diagnostic.get(tests) == 1
end, 20), vim.diagnostic.get(tests))

-- Debuggers, as adapters of nvim-dap.
check('debuggers are adapters', vim.wait(5000, function()
  return type(dap.adapters.steps) == 'function'
end, 20), dap.adapters)
check("the person's own adapter stays", dap.adapters.inline == 'mine')
vim.cmd('buffer ' .. vim.fn.fnameescape(root .. '/a.txt'))
vim.bo.filetype = 'plaintext'
local function connects()
  local where = table.remove(dap.started)
  local socket, connected = vim.uv.new_tcp(), nil
  socket:connect(where.host, where.port, function(err)
    connected = err == nil
  end)
  vim.wait(5000, function()
    return connected ~= nil
  end, 20)
  socket:close()
  return where.type == 'server' and connected
end
local offered = dap.providers.configs.osscode(vim.api.nvim_get_current_buf())
check('the file can be debugged', #offered == 1 and offered[1].type == 'steps', offered)
dap.run(offered[1])
check('a session has an address', vim.wait(10000, function()
  return #dap.started == 1
end, 20) and connects())
client:request_sync('workspace/executeCommand', {
  command = 'debugging.run',
  arguments = { 'start', { type = 'steps', request = 'launch', name = 'Theirs' } },
}, 30000)
check('an extension starts one', vim.wait(10000, function()
  return #dap.started == 1
end, 20) and connects())

vim.fn.delete(root, 'rf')
if #failures > 0 then
  print(#failures .. ' failed')
  vim.cmd('cquit 1')
end
print('all passed')
vim.cmd('qa!')
