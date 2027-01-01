-- Tells the server which buffers are in front of the person, and where the
-- cursor is (docs/EDITOR-PROTOCOL.md, "The active editor"), and moves the
-- cursor where an extension wants it. LSP has nothing for either.

local M = {}

-- At most one report of the cursor in this time, in milliseconds.
local PAUSE = 50

local function notify(client, method, params)
  if vim.fn.has('nvim-0.11') == 1 then
    client:notify(method, params)
  else
    client.notify(method, params)
  end
end

local function running_client()
  local client = vim.lsp.get_clients({ name = 'osscode' })[1]
  return client and client.initialized and client or nil
end

local function uri_of(client, buffer)
  return vim.lsp.buf_is_attached(buffer, client.id) and vim.uri_from_bufnr(buffer) or nil
end

local function line_at(buffer, row)
  return vim.api.nvim_buf_get_lines(buffer, row, row + 1, false)[1] or ''
end

-- The protocol's position of a byte of a line.
local function position(buffer, row, byte)
  local line = line_at(buffer, row)
  return { line = row, character = vim.str_utfindex(line, 'utf-16', math.min(byte, #line), false) }
end

-- The byte after the character that starts at `byte`: a selection of Neovim
-- contains the character under the cursor, one of VS Code ends before it.
local function after(buffer, row, byte)
  local line = line_at(buffer, row)
  return byte >= #line and #line or byte + vim.str_utf_end(line, byte + 1) + 1
end

-- The selections of the current window, the one with the cursor first.
local function selections()
  local buffer = vim.api.nvim_get_current_buf()
  local cursor = vim.api.nvim_win_get_cursor(0)
  local row, byte = cursor[1] - 1, cursor[2]
  local mode = vim.fn.mode()
  if mode ~= 'v' and mode ~= 'V' and mode ~= '\22' then
    local here = position(buffer, row, byte)
    return { { anchor = here, active = here } }
  end
  local start = vim.fn.getpos('v')
  local from, from_byte = start[2] - 1, start[3] - 1
  local forward = from < row or (from == row and from_byte <= byte)
  if mode == 'V' then
    local first, last = math.min(from, row), math.max(from, row)
    local top, bottom = position(buffer, first, 0), position(buffer, last, #line_at(buffer, last))
    return { forward and { anchor = top, active = bottom } or { anchor = bottom, active = top } }
  end
  if mode == 'v' then
    if forward then
      return { { anchor = position(buffer, from, from_byte), active = position(buffer, row, after(buffer, row, byte)) } }
    end
    return { { anchor = position(buffer, from, after(buffer, from, from_byte)), active = position(buffer, row, byte) } }
  end
  -- A block: one selection a line, by the columns on the screen.
  local found = {}
  local left = math.min(vim.fn.virtcol('v', true)[1], vim.fn.virtcol('.', true)[1])
  local right = math.max(vim.fn.virtcol('v', true)[2], vim.fn.virtcol('.', true)[2])
  for at = row, from, from < row and -1 or 1 do
    local line = line_at(buffer, at)
    local width = vim.fn.strdisplaywidth(line)
    local function byte_of(column)
      return column > width and #line or vim.fn.virtcol2col(0, at + 1, column) - 1
    end
    local first, last = byte_of(left), byte_of(right)
    table.insert(found, { anchor = position(buffer, at, first), active = position(buffer, at, after(buffer, at, last)) })
  end
  return found
end

-- The server hears of the changes of text first: Neovim sends those that wait
-- before any other notification.
local function tell_selection(kind)
  local client = running_client()
  local uri = client and uri_of(client, vim.api.nvim_get_current_buf())
  if uri then
    notify(client, 'osscode/didChangeSelection', { uri = uri, selections = selections(), kind = kind })
  end
end

local last, waiting = 0, false

-- At once when the cursor was still, so that a command run right after reads
-- where it is; a cursor that keeps moving is followed from time to time.
local function cursor_moved()
  if waiting then
    return
  end
  local since = vim.uv.now() - last
  if since >= PAUSE then
    last = vim.uv.now()
    tell_selection()
    return
  end
  waiting = true
  vim.defer_fn(function()
    waiting = false
    last = vim.uv.now()
    tell_selection()
  end, PAUSE - since)
end

-- Extensions decorate the active editor.
local function tell_editors()
  local client = running_client()
  if not client then
    return
  end
  -- Before the editor is active: what an extension does then, it does where
  -- the cursor is.
  tell_selection()
  local visible = {}
  for _, window in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local uri = uri_of(client, vim.api.nvim_win_get_buf(window))
    if uri and not vim.list_contains(visible, uri) then
      table.insert(visible, uri)
    end
  end
  notify(client, 'osscode/didChangeActiveEditor', {
    active = uri_of(client, vim.api.nvim_get_current_buf()) or vim.NIL,
    visible = visible,
  })
end

-- The row (from 1) and the byte of a position of the protocol.
local function cursor_at(buffer, at)
  local row = math.min(at.line, vim.api.nvim_buf_line_count(buffer) - 1)
  local line = line_at(buffer, row)
  local byte = vim.fn.byteidx(line, at.character, true)
  return { row + 1, byte < 0 and #line or byte }
end

-- Selects in the current window; Neovim has one cursor, so only the first of
-- the selections.
local function select_here(selection)
  local buffer = vim.api.nvim_get_current_buf()
  local anchor, active = cursor_at(buffer, selection.anchor), cursor_at(buffer, selection.active)
  if vim.fn.mode():find('^[vV\22]') then
    vim.cmd('normal! \27')
  end
  local function before(at)
    -- The last character of the selection is the one before its end.
    if at[2] > 0 then
      return { at[1], at[2] + vim.str_utf_start(line_at(buffer, at[1] - 1), at[2]) - 1 }
    end
    return at[1] > 1 and { at[1] - 1, #line_at(buffer, at[1] - 2) } or at
  end
  if anchor[1] == active[1] and anchor[2] == active[2] then
    vim.api.nvim_win_set_cursor(0, active)
    return
  end
  local forward = anchor[1] < active[1] or (anchor[1] == active[1] and anchor[2] < active[2])
  vim.api.nvim_win_set_cursor(0, forward and anchor or before(anchor))
  vim.cmd('normal! v')
  vim.api.nvim_win_set_cursor(0, forward and before(active) or active)
end

-- Answers `select`: whether a window shows the document.
function M.select(params)
  local buffer = vim.uri_to_bufnr(params.uri)
  local window = vim.api.nvim_get_current_buf() == buffer and vim.api.nvim_get_current_win()
    or vim.fn.win_findbuf(buffer)[1]
  if not window or not params.selections[1] then
    return { done = false }
  end
  local ok = pcall(vim.api.nvim_win_call, window, function()
    select_here(params.selections[1])
    tell_selection('command')
  end)
  return { done = ok }
end

-- Shows a document in the current window, its range selected.
function M.show(params)
  local ok = pcall(function()
    local buffer = vim.uri_to_bufnr(params.uri)
    -- `:edit` on the buffer shown would read the file again, or refuse when
    -- it has changes.
    if vim.api.nvim_get_current_buf() ~= buffer then
      if vim.api.nvim_buf_is_loaded(buffer) then
        vim.cmd.buffer(buffer)
      else
        vim.cmd.edit(vim.fn.fnameescape(vim.uri_to_fname(params.uri)))
      end
    end
    if params.selection then
      select_here({ anchor = params.selection.start, active = params.selection['end'] })
      tell_selection('command')
    end
  end)
  return { done = ok }
end

function M.setup()
  local group = vim.api.nvim_create_augroup('osscode_editors', { clear = true })
  vim.api.nvim_create_autocmd({ 'LspAttach', 'BufEnter', 'WinEnter', 'WinClosed' }, {
    group = group,
    -- Once the event is over: the document is open for the server then.
    callback = vim.schedule_wrap(tell_editors),
  })
  vim.api.nvim_create_autocmd({ 'CursorMoved', 'CursorMovedI', 'ModeChanged' }, {
    group = group,
    callback = cursor_moved,
  })
end

return M
