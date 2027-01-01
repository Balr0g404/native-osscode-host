-- `osscode/statusItem`: what extensions put in the status bar
-- (docs/EDITOR-PROTOCOL.md, "The status bar"), as a text for a status line:
--
--   vim.o.statusline = '%f %m%=%{v:lua.require("osscode.status").text()}'
--
-- `:OsscodeStatus` lists the items, and runs the command of the one picked.
-- Progress is Neovim's own: `vim.lsp.status()`.

local M = {}

local items = {} -- by key: { extension, item, state }

-- The items in the order of the bar: the left ones, then the right ones, those
-- of a higher priority first.
local function sorted()
  local all = vim.tbl_values(items)
  table.sort(all, function(a, b)
    if a.state.alignment ~= b.state.alignment then
      return a.state.alignment == 'left'
    end
    if a.state.priority ~= b.state.priority then
      return a.state.priority > b.state.priority
    end
    return a.extension .. a.item < b.extension .. b.item
  end)
  return all
end

-- A terminal has not VS Code's icons: `$(sync~spin) 3` is `3`.
local function plain(text)
  return vim.trim((text:gsub('%$%([%w~-]+%)', ''):gsub('%s+', ' ')))
end

local function label(entry)
  local text = plain(entry.state.text)
  return text ~= '' and text or entry.state.name or entry.state.command or entry.extension
end

function M.text()
  local texts = {}
  for _, entry in ipairs(sorted()) do
    local text = plain(entry.state.text)
    if text ~= '' then
      table.insert(texts, text)
    end
  end
  return table.concat(texts, ' | ')
end

-- The handler of `osscode/statusItem`: an item as it is now, or its end.
function M.on_item(_, params)
  local key = params.extension .. '/' .. params.item
  items[key] = type(params.state) == 'table' and params or nil
  vim.cmd('redrawstatus!')
end

function M.pick()
  local all = sorted()
  if #all == 0 then
    vim.notify('osscode: nothing in the status bar', vim.log.levels.INFO)
    return
  end
  vim.ui.select(all, {
    prompt = 'Status bar',
    format_item = function(entry)
      return label(entry) .. ' (' .. entry.extension .. ')'
    end,
  }, function(entry)
    local client = vim.lsp.get_clients({ name = 'osscode' })[1]
    if entry and client then
      client:request('osscode/statusExecute', { extension = entry.extension, item = entry.item }, function(err)
        if err then
          vim.notify('osscode: ' .. (err.message or vim.inspect(err)), vim.log.levels.ERROR)
        end
      end)
    end
  end)
end

function M.setup()
  vim.api.nvim_create_user_command('OsscodeStatus', M.pick, {})
end

return M
