-- VS Code extensions in Neovim, through native-osscode-lsp.
--
--   require('osscode').setup({
--     server = '/path/to/native-osscode-lsp',
--     runtime = '/path/to/native-osscode-host/runtimes/node/host.js',
--     extensions_dir = vim.fn.expand('~/.local/share/osscode/extensions'),
--     filetypes = { 'typescript', 'php', 'vue' },   -- default: every file
--   })
--
-- Language features come through Neovim's own LSP client. What this adds is
-- the answer to `osscode/ask` (the questions extensions ask the person; see
-- docs/EDITOR-PROTOCOL.md), the decorations extensions draw over the text,
-- where the cursor is, a command palette for the extensions' commands
-- (:OsscodeCommands), the panels they fill (:OsscodeViews) and what they put in
-- the status bar (:OsscodeStatus).

local ask = require('osscode.ask')
local decorations = require('osscode.decorations')
local editors = require('osscode.editors')
local debug = require('osscode.debug')
local languages = require('osscode.languages')
local status = require('osscode.status')
local trees = require('osscode.trees')

local M = {}

local config = {}

function M.capabilities()
  local capabilities = vim.lsp.protocol.make_client_capabilities()
  capabilities.experimental = vim.tbl_extend('force', capabilities.experimental or {}, { osscode = { asks = true, decorations = true, trees = true, status = true, languages = true, webviews = 'browser', debug = debug.available() } })
  capabilities.workspace = capabilities.workspace or {}
  capabilities.workspace.applyEdit = true
  return capabilities
end

-- Starts (or reuses) the server for `bufnr`.
function M.start(bufnr)
  local cmd = { config.server, '--runtime', config.runtime, '--extensions-dir', config.extensions_dir }
  return vim.lsp.start({
    name = 'osscode',
    cmd = cmd,
    root_dir = config.root_dir or vim.fn.getcwd(),
    capabilities = M.capabilities(),
    handlers = {
      ['osscode/ask'] = ask.handler,
      ['osscode/decorationType'] = decorations.on_type,
      ['osscode/decorations'] = decorations.on_ranges,
      ['osscode/debuggers'] = debug.on_debuggers,
      ['osscode/startDebugging'] = debug.on_start,
      ['osscode/languageConfiguration'] = languages.on_configuration,
      ['osscode/statusItem'] = status.on_item,
      ['osscode/treeView'] = trees.on_view,
      ['osscode/treeChanged'] = trees.on_changed,
      ['osscode/treeReveal'] = trees.on_reveal,
    },
  }, { bufnr = bufnr })
end

-- The commands the extensions declare, in a picker; the chosen one runs.
function M.commands()
  local client = vim.lsp.get_clients({ name = 'osscode' })[1]
  if not client then
    vim.notify('osscode: the server is not running', vim.log.levels.WARN)
    return
  end
  local commands = vim.tbl_get(client.server_capabilities, 'executeCommandProvider', 'commands') or {}
  vim.ui.select(commands, { prompt = 'Extension command' }, function(command)
    if command then
      client:request('workspace/executeCommand', { command = command, arguments = {} }, function(err, result)
        if err then
          vim.notify('osscode: ' .. (err.message or vim.inspect(err)), vim.log.levels.ERROR)
        elseif result ~= nil then
          vim.notify(vim.inspect(result))
        end
      end)
    end
  end)
end

function M.setup(options)
  config = vim.tbl_extend('force', { filetypes = { '*' } }, options or {})
  assert(config.server and config.runtime and config.extensions_dir, 'osscode: server, runtime and extensions_dir are needed')
  decorations.setup()
  editors.setup()
  languages.setup()
  status.setup()
  trees.setup()
  vim.api.nvim_create_user_command('OsscodeCommands', M.commands, {})
  vim.api.nvim_create_autocmd('FileType', {
    group = vim.api.nvim_create_augroup('osscode', { clear = true }),
    pattern = config.filetypes,
    callback = function(event)
      if vim.bo[event.buf].buftype == '' then
        M.start(event.buf)
      end
    end,
  })
end

return M
