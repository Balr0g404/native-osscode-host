-- `osscode/ask`: what an extension asks the person, shown with Neovim's own
-- UI (`vim.ui.input`, `vim.ui.select`, the registers...), so any picker
-- plugin that replaces those is used too.
--
-- The LSP client wants an answer back from a request handler, so the handler
-- waits for the person with `vim.wait`, which keeps Neovim running meanwhile.

local M = {}

-- Runs `start(done)`, where `done(value)` hands over what the person chose,
-- and waits for it. `nil` when they gave up.
local function wait_for(start)
  local finished, value = false, nil
  start(function(chosen)
    value, finished = chosen, true
  end)
  vim.wait(10 * 60 * 1000, function()
    return finished
  end, 20)
  return value
end

local function with_owner(params, text)
  return string.format('[%s] %s', params.extension or '?', text or '')
end

local function input(params)
  local text = wait_for(function(done)
    local prompt = with_owner(params, params.prompt or params.title or '')
    if params.validation_message then
      prompt = params.validation_message .. '\n' .. prompt
    end
    if params.password then
      done(vim.fn.inputsecret(prompt .. ': '))
    else
      vim.ui.input({ prompt = prompt .. ': ', default = params.value }, done)
    end
  end)
  return { text = text }
end

local function labels(items)
  local shown = {}
  for index, item in ipairs(items) do
    if not item.separator then
      local label = item.label
      if item.description then
        label = label .. '  ' .. item.description
      end
      table.insert(shown, { index = index - 1, label = label })
    end
  end
  return shown
end

local function quick_pick(params)
  local shown = labels(params.items or {})
  local prompt = with_owner(params, params.title or params.placeholder or '')
  local function pick_one(entries, header)
    return wait_for(function(done)
      vim.ui.select(entries, {
        prompt = header,
        format_item = function(entry)
          return entry.label
        end,
      }, done)
    end)
  end
  if not params.can_pick_many then
    local chosen = pick_one(shown, prompt)
    return { choices = chosen and { chosen.index } or {} }
  end
  -- Several: pick and unpick until "Done".
  local ticked = {}
  for _, entry in ipairs(shown) do
    ticked[entry.index] = (params.items[entry.index + 1] or {}).picked or false
  end
  while true do
    local entries = { { index = -1, label = '>> Done' } }
    for _, entry in ipairs(shown) do
      table.insert(entries, { index = entry.index, label = (ticked[entry.index] and '[x] ' or '[ ] ') .. entry.label })
    end
    local chosen = pick_one(entries, prompt)
    if not chosen then
      return { choices = {} }
    end
    if chosen.index == -1 then
      break
    end
    ticked[chosen.index] = not ticked[chosen.index]
  end
  local chosen = {}
  for _, entry in ipairs(shown) do
    if ticked[entry.index] then
      table.insert(chosen, entry.index)
    end
  end
  return { choices = chosen }
end

local function message(params)
  local level = ({ information = vim.log.levels.INFO, warning = vim.log.levels.WARN, error = vim.log.levels.ERROR })[params.severity]
  local text = with_owner(params, params.message) .. (params.detail and ('\n' .. params.detail) or '')
  local buttons = params.items or {}
  if #buttons == 0 then
    vim.notify(text, level)
    return { choices = {} }
  end
  local entries = {}
  for index, label in ipairs(buttons) do
    table.insert(entries, { index = index - 1, label = label })
  end
  local chosen = wait_for(function(done)
    vim.ui.select(entries, {
      prompt = text,
      format_item = function(entry)
        return entry.label
      end,
    }, done)
  end)
  return { choices = chosen and { chosen.index } or {} }
end

local function path_of(uri)
  return vim.uri_to_fname(uri)
end

-- The loaded buffer of a document, by its exact name (`vim.fn.bufnr` takes a
-- pattern, and `a.txt` would find `a.txt.bak`).
local function loaded_buffer(uri)
  local buffer = vim.uri_to_bufnr(uri)
  return vim.api.nvim_buf_is_loaded(buffer) and buffer or nil
end

local function file_dialog(params, saving)
  local default = params.default_uri and path_of(params.default_uri) or ''
  local label = params.title or (saving and 'Save as' or (params.can_select_folders and not params.can_select_files) and 'Open folder' or 'Open file')
  local text = wait_for(function(done)
    vim.ui.input({ prompt = with_owner(params, label) .. ': ', default = default, completion = 'file' }, done)
  end)
  if not text or text == '' then
    return { uris = {} }
  end
  return { uris = { vim.uri_from_fname(vim.fn.fnamemodify(text, ':p')) } }
end

local function show_document(params)
  local ok = pcall(function()
    vim.cmd.edit(vim.fn.fnameescape(path_of(params.uri)))
    local range = params.selection
    if range then
      vim.api.nvim_win_set_cursor(0, { range.start.line + 1, range.start.character })
      if range['end'].line ~= range.start.line or range['end'].character ~= range.start.character then
        vim.cmd('normal! v')
        vim.api.nvim_win_set_cursor(0, { range['end'].line + 1, math.max(range['end'].character - 1, 0) })
      end
    end
  end)
  return { done = ok }
end

local function save_documents(params)
  local ok = pcall(function()
    if params.uri then
      local buffer = loaded_buffer(params.uri)
      if not buffer then
        error('not open')
      end
      vim.api.nvim_buf_call(buffer, function()
        vim.cmd('silent write')
      end)
    else
      vim.cmd('silent! wall')
    end
  end)
  return { done = ok }
end

local function save_as(params)
  local text = wait_for(function(done)
    vim.ui.input({ prompt = with_owner(params, 'Save as') .. ': ', default = path_of(params.uri), completion = 'file' }, done)
  end)
  if not text or text == '' then
    return { uris = {} }
  end
  local ok = pcall(function()
    local buffer = loaded_buffer(params.uri)
    if not buffer then
      error('not open')
    end
    vim.api.nvim_buf_call(buffer, function()
      vim.cmd('saveas ' .. vim.fn.fnameescape(text))
    end)
  end)
  return { uris = ok and { vim.uri_from_fname(vim.fn.fnamemodify(text, ':p')) } or {} }
end

-- VS Code's language ids that Neovim calls something else.
local FILETYPES = { plaintext = 'text', shellscript = 'sh', jsonc = 'jsonc', csharp = 'cs', makefile = 'make', bat = 'dosbatch' }

local function set_language(params)
  local buffer = loaded_buffer(params.uri)
  if not buffer then
    return { done = false }
  end
  vim.bo[buffer].filetype = FILETYPES[params.language_id] or params.language_id
  return { done = true }
end

local function update_folders(params)
  local client = vim.lsp.get_clients({ name = 'osscode' })[1]
  if not client then
    return { done = false }
  end
  for _, folder in ipairs(params.add or {}) do
    vim.lsp.buf.add_workspace_folder(path_of(folder.uri))
  end
  return { done = true }
end

-- The editor's own commands that extensions run most, as Neovim's.
local COMMANDS = {
  ['workbench.action.files.save'] = 'silent write',
  ['workbench.action.files.saveAll'] = 'silent wall',
  ['workbench.action.closeActiveEditor'] = 'bdelete',
  ['editor.action.formatDocument'] = function()
    vim.lsp.buf.format()
  end,
  ['editor.action.rename'] = function()
    vim.lsp.buf.rename()
  end,
  ['editor.action.revealDefinition'] = function()
    vim.lsp.buf.definition()
  end,
  ['editor.action.quickFix'] = function()
    vim.lsp.buf.code_action()
  end,
  undo = 'undo',
  redo = 'redo',
}

local function execute_command(params)
  local command = COMMANDS[params.command]
  if not command then
    return { text = vim.NIL }
  end
  local ok = pcall(function()
    if type(command) == 'function' then
      command()
    else
      vim.cmd(command)
    end
  end)
  return { text = ok and 'null' or vim.NIL }
end

local KINDS = {
  input_box = input,
  quick_pick = quick_pick,
  message = message,
  open_dialog = function(params)
    return file_dialog(params, false)
  end,
  save_dialog = function(params)
    return file_dialog(params, true)
  end,
  show_document = show_document,
  open_external = function(params)
    local scheme = params.uri:match('^(%a[%w+.-]*):')
    if scheme ~= 'http' and scheme ~= 'https' and scheme ~= 'mailto' then
      return { done = false }
    end
    return { done = vim.ui.open(params.uri) ~= nil }
  end,
  clipboard_read = function()
    return { text = vim.fn.getreg('+') }
  end,
  clipboard_write = function(params)
    vim.fn.setreg('+', params.text)
    return { done = true }
  end,
  save_documents = save_documents,
  save_document_as = save_as,
  update_workspace_folders = update_folders,
  set_language = set_language,
  execute_command = execute_command,
}

-- The handler of `osscode/ask`: what the client answers. A kind it does not
-- know, or a failure, is a dismissal (an empty result).
function M.handler(err, params)
  if err or type(params) ~= 'table' then
    return nil
  end
  local answer = KINDS[params.kind]
  if not answer then
    return nil
  end
  local ok, result = pcall(answer, params)
  if not ok then
    vim.notify('osscode: ' .. tostring(result), vim.log.levels.ERROR)
    return nil
  end
  return result
end

return M
