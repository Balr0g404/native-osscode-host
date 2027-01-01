-- Debuggers of extensions (docs/EDITOR-PROTOCOL.md, "Debugging"), for
-- nvim-dap: each type an extension debugs is one of its adapters, so that
-- `launch.json` works as it is, and a file of a language with a debugger can
-- be debugged without one. Does nothing when nvim-dap is not installed.

local M = {}

local debuggers = {}
local registered = {} -- the adapters this made, by type: those of the person stay

local function dap()
  local found, module = pcall(require, 'dap')
  return found and module or nil
end

M.available = function()
  return dap() ~= nil
end

local function client()
  return vim.lsp.get_clients({ name = 'osscode' })[1]
end

-- An adapter of nvim-dap: the extension runs the real one, and says where.
local function adapter(callback, configuration)
  local osscode = client()
  if not osscode then
    vim.notify('osscode: the server is not running', vim.log.levels.WARN)
    return
  end
  local params = { command = 'osscode.debug.start', arguments = { configuration } }
  osscode:request('workspace/executeCommand', params, function(err, address)
    if err then
      vim.notify('osscode: ' .. (err.message or vim.inspect(err)), vim.log.levels.ERROR)
    elseif type(address) == 'table' then
      callback({ type = 'server', host = address.host, port = address.port })
    end
  end)
end

-- What nvim-dap offers for a buffer: its language's debuggers, which find out
-- what to run as they do in VS Code without a `launch.json`.
local function configurations(bufnr)
  local osscode = client()
  local filetype = vim.bo[bufnr].filetype
  local language = osscode and osscode.get_language_id and osscode.get_language_id(bufnr, filetype) or filetype
  local found = {}
  for _, debugger in ipairs(debuggers) do
    if registered[debugger.type] and vim.tbl_contains(debugger.languages, language) then
      table.insert(found, {
        type = debugger.type,
        request = 'launch',
        name = debugger.label .. ' (' .. debugger.extension .. ')',
        __osscode = { empty = true },
      })
    end
  end
  return found
end

-- `osscode/debuggers`: all there are.
function M.on_debuggers(_, params)
  local module = dap()
  if not module then
    return
  end
  for kind in pairs(registered) do
    module.adapters[kind] = nil
  end
  debuggers, registered = params.debuggers, {}
  for _, debugger in ipairs(debuggers) do
    if module.adapters[debugger.type] == nil then
      module.adapters[debugger.type] = adapter
      registered[debugger.type] = true
    end
  end
  if module.providers then
    module.providers.configs['osscode'] = configurations
  end
end

-- `osscode/startDebugging`: an extension starts a session.
function M.on_start(_, params)
  local module = dap()
  if not module then
    return false
  end
  vim.schedule(function()
    module.run(params.configuration, { new = true })
  end)
  return true
end

return M
