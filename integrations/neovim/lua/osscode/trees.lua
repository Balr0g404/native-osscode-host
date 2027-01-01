-- `osscode/treeView` and the messages around it: the panels extensions fill
-- with items (docs/EDITOR-PROTOCOL.md, "Tree views"), each in a window on the
-- left. `:OsscodeViews` picks one.
--
--   <CR>  expands an item that has children, runs the command of another
--   x     checks or unchecks it, K shows its tooltip, q closes the window
--   m     opens the menu of the item, M the one of the view
--
-- A terminal has no images, and VS Code's icons are not drawn.

local M = {}

local views = {} -- by key: { params, state, children, expanded, lines, buffer }
local namespace = vim.api.nvim_create_namespace('osscode/trees')
local ROOT = ''

local function key_of(params)
  return params.extension .. '/' .. params.view
end

local function client()
  return vim.lsp.get_clients({ name = 'osscode' })[1]
end

local function failed(err)
  if err then
    vim.notify('osscode: ' .. (err.message or vim.inspect(err)), vim.log.levels.ERROR)
  end
  return err ~= nil
end

local function params_of(view, more)
  return vim.tbl_extend('force', { extension = view.extension, view = view.view }, more or {})
end

local function tell(view, event)
  local server = client()
  if server then
    server:notify('osscode/didChangeTree', params_of(view, { event = event }))
  end
end

-- A value of a JSON field that may be null.
local function some(value)
  if value == vim.NIL then
    return nil
  end
  return value
end

local function window_of(view)
  local window = view.buffer and vim.fn.bufwinid(view.buffer) or -1
  return window ~= -1 and window or nil
end

local function one_line(text)
  return (text:gsub('%s*\n%s*', ' '))
end

local function draw(view)
  if not window_of(view) then
    return
  end
  local lines, marks = {}, {}
  view.lines = {}
  local message = some(view.state.message)
  if message then
    for _, line in ipairs(vim.split(message, '\n')) do
      table.insert(lines, line)
      table.insert(marks, { #lines - 1, 0, #line, 'Comment' })
    end
  end
  local function add(parent, depth)
    for _, item in ipairs(view.children[parent] or {}) do
      local open = view.expanded[item.handle]
      local sign = item.state == 'leaf' and '  ' or open and '▾ ' or '▸ '
      local checked = some(item.checked)
      local box = checked == nil and '' or checked and '[x] ' or '[ ] '
      local label = string.rep('  ', depth) .. sign .. box .. one_line(item.label)
      local description = some(item.description)
      table.insert(lines, description and (label .. ' ' .. one_line(description)) or label)
      view.lines[#lines] = item
      if description then
        table.insert(marks, { #lines - 1, #label, #lines[#lines], 'Comment' })
      end
      if open then
        add(item.handle, depth + 1)
      end
    end
  end
  add(ROOT, 0)
  vim.bo[view.buffer].modifiable = true
  vim.api.nvim_buf_set_lines(view.buffer, 0, -1, false, lines)
  vim.bo[view.buffer].modifiable = false
  vim.api.nvim_buf_clear_namespace(view.buffer, namespace, 0, -1)
  for _, mark in ipairs(marks) do
    vim.api.nvim_buf_set_extmark(view.buffer, namespace, mark[1], mark[2], { end_col = mark[3], hl_group = mark[4] })
  end
end

-- Asks for the children of `handle` (the roots without one), and for those of
-- the items among them that are expanded.
local function load(view, handle)
  local server = client()
  if not server then
    return
  end
  local parent = handle or ROOT
  -- Of two answers, the last asked for is the one to keep.
  view.asked[parent] = (view.asked[parent] or 0) + 1
  local number = view.asked[parent]
  server:request('osscode/treeChildren', params_of(view, { item = handle }), function(err, items)
    if view.asked[parent] ~= number or failed(err) then
      return
    end
    view.children[parent] = some(items) or {}
    for _, item in ipairs(view.children[parent]) do
      -- The person's choice stays; an item not seen before says how it is.
      if view.expanded[item.handle] == nil then
        view.expanded[item.handle] = item.state == 'expanded'
      end
      if item.state ~= 'leaf' and view.expanded[item.handle] then
        load(view, item.handle)
      end
    end
    draw(view)
  end)
end

local function current(view)
  return view.lines[vim.api.nvim_win_get_cursor(0)[1]]
end

local function toggle(view, item)
  local open = not view.expanded[item.handle]
  view.expanded[item.handle] = open
  tell(view, { kind = open and 'expanded' or 'collapsed', item = item.handle })
  if open then
    load(view, item.handle)
  end
  draw(view)
end

function M.activate(view)
  local item = current(view)
  if not item then
    return
  end
  tell(view, { kind = 'selected', items = { item.handle } })
  if item.state ~= 'leaf' then
    toggle(view, item)
    return
  end
  -- What it opens goes in the window next to the panel.
  vim.cmd('wincmd p')
  client():request('osscode/treeExecute', params_of(view, { item = item.handle }), failed)
end

local function check(view)
  local item = current(view)
  local checked = item and some(item.checked)
  if checked ~= nil and item then
    item.checked = not checked
    tell(view, { kind = 'checked', item = item.handle, checked = item.checked })
    draw(view)
  end
end

local function hover(view)
  local item = current(view)
  if item then
    client():request('osscode/treeItem', params_of(view, { item = item.handle }), function(err, resolved)
      local tooltip = not failed(err) and some(resolved) and some(resolved.tooltip)
      if tooltip then
        vim.lsp.util.open_floating_preview(vim.split(tooltip.value, '\n'), tooltip.kind, { focus_id = 'osscode_tree' })
      end
    end)
  end
end

-- Picks an entry among those of a menu, or of the menu it opens.
local function pick(entries, prompt, run)
  local offered = vim.tbl_filter(function(entry)
    return entry.entries or entry.enabled
  end, entries)
  if #offered == 0 then
    vim.notify('osscode: nothing in this menu', vim.log.levels.INFO)
    return
  end
  vim.ui.select(offered, {
    prompt = prompt,
    format_item = function(entry)
      return entry.entries and entry.title .. ' …' or entry.title
    end,
  }, function(entry)
    if entry and entry.entries then
      pick(entry.entries, entry.title, run)
    elseif entry then
      run(entry.command)
    end
  end)
end

local function item_menu(view)
  local item = current(view)
  if not item then
    return
  end
  client():request('osscode/treeMenu', params_of(view, { item = item.handle, context = some(item.context) }), function(err, entries)
    if not failed(err) then
      pick(entries, item.label, function(command)
        client():request('osscode/treeExecute', params_of(view, { item = item.handle, command = command }), failed)
      end)
    end
  end)
end

local function view_menu(view)
  client():request('osscode/treeMenu', params_of(view), function(err, entries)
    if not failed(err) then
      pick(entries, view.state.title, function(command)
        client():request('workspace/executeCommand', { command = command, arguments = {} }, failed)
      end)
    end
  end)
end

-- Shows a view in a window on the left, and returns the window. A webview has
-- none.
function M.open(key)
  local view = assert(views[key], 'osscode: no view ' .. key)
  if view.state.webview then
    -- The extension draws it: Neovim opens it in the browser when it is there.
    client():request('osscode/webviewOpen', params_of(view), failed)
    return
  end
  local window = window_of(view)
  if window then
    vim.api.nvim_set_current_win(window)
    return window
  end
  vim.cmd('topleft 32vnew')
  window = vim.api.nvim_get_current_win()
  view.buffer = vim.api.nvim_get_current_buf()
  vim.bo[view.buffer].buftype = 'nofile'
  vim.bo[view.buffer].bufhidden = 'wipe'
  vim.bo[view.buffer].swapfile = false
  vim.bo[view.buffer].modifiable = false
  vim.wo[window].number = false
  vim.wo[window].wrap = false
  vim.wo[window].winfixwidth = true
  vim.wo[window].winbar = view.state.title:gsub('%%', '%%%%')
  for lhs, run in pairs({
    ['<CR>'] = M.activate,
    x = check,
    K = hover,
    m = item_menu,
    M = view_menu,
    q = function()
      vim.cmd('close')
    end,
  }) do
    vim.keymap.set('n', lhs, function()
      run(view)
    end, { buffer = view.buffer, nowait = true })
  end
  vim.api.nvim_create_autocmd('BufWipeout', {
    buffer = view.buffer,
    callback = function()
      view.buffer = nil
      tell(view, { kind = 'visible', visible = false })
    end,
  })
  tell(view, { kind = 'visible', visible = true })
  load(view)
  return window
end

-- The views there are, in a picker: those whose condition holds.
function M.pick()
  local keys = vim.tbl_filter(function(key)
    return views[key].state.visible
  end, vim.tbl_keys(views))
  table.sort(keys)
  if #keys == 0 then
    vim.notify('osscode: no extension has a view', vim.log.levels.WARN)
    return
  end
  vim.ui.select(keys, {
    prompt = 'Extension view',
    format_item = function(key)
      return views[key].state.title .. ' (' .. views[key].extension .. ')'
    end,
  }, function(key)
    if key then
      M.open(key)
    end
  end)
end

-- The handler of `osscode/treeView`: a view, or the end of one.
function M.on_view(_, params)
  local key = key_of(params)
  local view = views[key]
  if not some(params.state) then
    views[key] = nil
    if view and window_of(view) then
      vim.api.nvim_buf_delete(view.buffer, { force = true })
    end
    return
  end
  if not view then
    view = { extension = params.extension, view = params.view, children = {}, expanded = {}, asked = {}, lines = {} }
    views[key] = view
  end
  view.state = params.state
  local window = window_of(view)
  if window then
    vim.wo[window].winbar = view.state.title:gsub('%%', '%%%%')
    draw(view)
  end
end

-- The handler of `osscode/treeChanged`.
function M.on_changed(_, params)
  local view = views[key_of(params)]
  if not view or not window_of(view) then
    return
  end
  local changed = some(params.items)
  if not changed then
    load(view)
    return
  end
  for _, item in ipairs(changed) do
    for _, siblings in pairs(view.children) do
      for index, known in ipairs(siblings) do
        if known.handle == item.handle then
          siblings[index] = item
        end
      end
    end
    if item.state ~= 'leaf' and view.expanded[item.handle] then
      load(view, item.handle)
    end
  end
  draw(view)
end

-- The handler of `osscode/treeReveal`: shows the way to an item.
function M.on_reveal(_, params)
  local view = views[key_of(params)]
  if not view then
    return
  end
  local before = vim.api.nvim_get_current_win()
  local window = M.open(key_of(params))
  if not params.focus and vim.api.nvim_win_is_valid(before) then
    vim.api.nvim_set_current_win(before)
  end
  local last = params.path[#params.path]
  if not last then
    return
  end
  for index = 1, #params.path - (params.expand > 0 and 0 or 1) do
    view.expanded[params.path[index].handle] = true
  end
  load(view)
  -- Each level is asked for in turn: the item comes when they all did.
  local tries = 0
  local function find()
    if not vim.api.nvim_win_is_valid(window) then
      return
    end
    for row, item in pairs(view.lines) do
      if item.handle == last.handle then
        vim.api.nvim_win_set_cursor(window, { row, 0 })
        if params.select then
          tell(view, { kind = 'selected', items = { item.handle } })
        end
        return
      end
    end
    tries = tries + 1
    if tries < 100 then
      vim.defer_fn(find, 50)
    end
  end
  find()
end

function M.setup()
  vim.api.nvim_create_user_command('OsscodeViews', M.pick, {})
end

return M
