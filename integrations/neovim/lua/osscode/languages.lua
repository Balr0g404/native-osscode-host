-- `osscode/languageConfiguration`: what an extension says of a language
-- (docs/EDITOR-PROTOCOL.md, "Language configurations"). Neovim has its own
-- indentation and pairs; what it may lack is how to comment a line (`gc`), in
-- a language it does not know.

local M = {}

local items = {} -- by key: { language, configuration }

local function comment_string(language)
  for _, entry in pairs(items) do
    local comments = entry.language == language and entry.configuration.comments
    if type(comments) == 'table' then
      local line, block = comments.lineComment, comments.blockComment
      if type(line) == 'table' then
        line = line.comment
      end
      if type(line) == 'string' then
        return (line:gsub('%%', '%%%%')) .. ' %s'
      end
      if type(block) == 'table' then
        return (block[1]:gsub('%%', '%%%%')) .. ' %s ' .. (block[2]:gsub('%%', '%%%%'))
      end
    end
  end
end

-- Only where nothing else said it.
local function apply(buffer)
  if vim.bo[buffer].commentstring == '' then
    local found = comment_string(vim.bo[buffer].filetype)
    if found then
      vim.bo[buffer].commentstring = found
    end
  end
end

function M.on_configuration(_, params)
  local key = params.extension .. '/' .. params.item
  items[key] = type(params.configuration) == 'table' and params or nil
  for _, buffer in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(buffer) then
      apply(buffer)
    end
  end
end

function M.setup()
  vim.api.nvim_create_autocmd('FileType', {
    group = vim.api.nvim_create_augroup('osscode-languages', { clear = true }),
    callback = function(event)
      apply(event.buf)
    end,
  })
end

return M
