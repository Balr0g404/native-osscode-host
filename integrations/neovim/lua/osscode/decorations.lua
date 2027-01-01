-- `osscode/decorationType` and `osscode/decorations`: what extensions draw
-- over the text (docs/EDITOR-PROTOCOL.md, "Decorations"), as extmarks. Neovim
-- moves them along with the text as the person types.
--
-- A terminal has no borders, margins, fonts or images: colors, bold, italic,
-- underlines and the text before and after a range are drawn, and a line with
-- a gutter icon gets a sign.

local M = {}

local styles = {} -- by type
local namespaces = {} -- by type
local decorated = {} -- by type, then by uri: the ranges

-- The theme colors extensions use most, as Neovim's highlight groups.
local THEME = {
  ['editorError.foreground'] = 'DiagnosticError',
  ['editorWarning.foreground'] = 'DiagnosticWarn',
  ['editorInfo.foreground'] = 'DiagnosticInfo',
  ['editorHint.foreground'] = 'DiagnosticHint',
  ['editorCodeLens.foreground'] = 'LspCodeLens',
  ['editorGhostText.foreground'] = 'NonText',
  ['editorLineNumber.foreground'] = 'LineNr',
}

local function rgb(hex)
  return tonumber(hex:sub(2, 3), 16), tonumber(hex:sub(4, 5), 16), tonumber(hex:sub(6, 7), 16)
end

-- `#rrggbb` of a color of the protocol, its transparency blended into the
-- editor's background.
local function color(value)
  if type(value) == 'table' then
    local group = THEME[value.theme]
    local found = group and vim.api.nvim_get_hl(0, { name = group, link = false }).fg
    return found and string.format('#%06x', found)
  end
  if type(value) ~= 'string' or not value:match('^#%x+$') then
    return nil
  end
  if #value ~= 9 then
    return value
  end
  local alpha = tonumber(value:sub(8, 9), 16) / 255
  local normal = vim.api.nvim_get_hl(0, { name = 'Normal', link = false }).bg
  local under = normal and string.format('#%06x', normal) or (vim.o.background == 'dark' and '#000000' or '#ffffff')
  local r, g, b = rgb(value)
  local ur, ug, ub = rgb(under)
  local function blend(over, below)
    return math.floor(over * alpha + below * (1 - alpha) + 0.5)
  end
  return string.format('#%02x%02x%02x', blend(r, ur), blend(g, ug), blend(b, ub))
end

-- What a style says for the kind of theme in use: `light` and `dark` win over
-- the rest, value by value.
local function themed(style)
  return vim.tbl_deep_extend('force', style or {}, (style or {})[vim.o.background] or {})
end

local groups = {} -- by what they look like

local function group_for(look)
  local line = look.text_decoration or ''
  local weight = look.font_weight or ''
  local attributes = {
    fg = color(look.color),
    bg = color(look.background_color),
    bold = weight == 'bold' or (tonumber(weight) or 0) >= 600 or nil,
    italic = look.font_style == 'italic' or nil,
    underline = line:find('underline', 1, true) and not line:find('wavy', 1, true) or nil,
    undercurl = line:find('wavy', 1, true) and true or nil,
    strikethrough = line:find('line-through', 1, true) and true or nil,
  }
  if next(attributes) == nil then
    return nil
  end
  local key = vim.inspect(attributes)
  if not groups[key] then
    groups[key] = 'OsscodeDecoration' .. (vim.tbl_count(groups) + 1)
    vim.api.nvim_set_hl(0, groups[key], attributes)
  end
  return groups[key]
end

local function byte_position(buffer, position)
  local line = vim.api.nvim_buf_get_lines(buffer, position.line, position.line + 1, false)[1]
  if not line then
    return math.max(vim.api.nvim_buf_line_count(buffer) - 1, 0), 0
  end
  local column = vim.fn.byteidx(line, position.character, true)
  return position.line, column < 0 and #line or column
end

local function draw(buffer, namespace, style, decoration)
  local own = themed(decoration)
  local row, column = byte_position(buffer, decoration.range.start)
  local end_row, end_column = byte_position(buffer, decoration.range['end'])
  local group = group_for(style)
  vim.api.nvim_buf_set_extmark(buffer, namespace, row, column, {
    end_row = end_row,
    end_col = end_column,
    hl_group = not style.whole_line and group or nil,
    line_hl_group = style.whole_line and group or nil,
    right_gravity = not style.grows_at_start,
    end_right_gravity = style.grows_at_end,
    sign_text = style.gutter_icon and '●' or nil,
    strict = false,
  })
  for side, at in pairs({ before = { row, column }, after = { end_row, end_column } }) do
    local look = vim.tbl_extend('force', style[side] or {}, own[side] or {})
    if look.content_text and look.content_text ~= '' then
      vim.api.nvim_buf_set_extmark(buffer, namespace, at[1], at[2], {
        virt_text = { { look.content_text, group_for(look) } },
        virt_text_pos = 'inline',
        right_gravity = side == 'after',
        strict = false,
      })
    end
  end
end

local function redraw(name, uri)
  local buffer = vim.uri_to_bufnr(uri)
  if not vim.api.nvim_buf_is_loaded(buffer) then
    return
  end
  namespaces[name] = namespaces[name] or vim.api.nvim_create_namespace('osscode/' .. name)
  vim.api.nvim_buf_clear_namespace(buffer, namespaces[name], 0, -1)
  local style = themed(styles[name])
  for _, decoration in ipairs((decorated[name] or {})[uri] or {}) do
    draw(buffer, namespaces[name], style, decoration)
  end
end

local function each_document(name)
  for uri in pairs(decorated[name] or {}) do
    redraw(name, uri)
  end
end

-- The handler of `osscode/decorationType`: a type, or the end of one.
function M.on_type(_, params)
  local name = params.type
  if type(params.style) == 'table' then
    styles[name] = params.style
    each_document(name)
    return
  end
  for uri in pairs(decorated[name] or {}) do
    decorated[name][uri] = {}
    redraw(name, uri)
  end
  styles[name], decorated[name] = nil, nil
end

-- The handler of `osscode/decorations`: the ranges of a type in a document.
function M.on_ranges(_, params)
  if not styles[params.type] then
    return
  end
  decorated[params.type] = decorated[params.type] or {}
  decorated[params.type][params.uri] = params.decorations
  redraw(params.type, params.uri)
end

-- Tells the server which buffers are in front of the person: extensions
-- decorate the active editor.
local function tell_editors()
  local client = vim.lsp.get_clients({ name = 'osscode' })[1]
  if not client or not client.initialized then
    return
  end
  local function uri_of(buffer)
    return vim.lsp.buf_is_attached(buffer, client.id) and vim.uri_from_bufnr(buffer) or nil
  end
  local visible = {}
  for _, window in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local uri = uri_of(vim.api.nvim_win_get_buf(window))
    if uri and not vim.list_contains(visible, uri) then
      table.insert(visible, uri)
    end
  end
  local params = {
    active = uri_of(vim.api.nvim_get_current_buf()) or vim.NIL,
    visible = visible,
  }
  if vim.fn.has('nvim-0.11') == 1 then
    client:notify('osscode/didChangeActiveEditor', params)
  else
    client.notify('osscode/didChangeActiveEditor', params)
  end
end

function M.setup()
  local group = vim.api.nvim_create_augroup('osscode_decorations', { clear = true })
  vim.api.nvim_create_autocmd({ 'LspAttach', 'BufEnter', 'WinEnter', 'WinClosed' }, {
    group = group,
    -- Once the event is over: the document is open for the server then.
    callback = vim.schedule_wrap(tell_editors),
  })
  vim.api.nvim_create_autocmd('LspDetach', {
    group = group,
    callback = function(event)
      local client = vim.lsp.get_client_by_id(event.data.client_id)
      if client and client.name == 'osscode' then
        for name, uris in pairs(decorated) do
          uris[vim.uri_from_bufnr(event.buf)] = nil
          pcall(redraw, name, vim.uri_from_bufnr(event.buf))
        end
      end
    end,
  })
  -- Colors depend on the theme.
  vim.api.nvim_create_autocmd({ 'ColorScheme', 'OptionSet' }, {
    group = group,
    callback = function(event)
      if event.event == 'OptionSet' and event.match ~= 'background' then
        return
      end
      groups = {}
      for name in pairs(styles) do
        each_document(name)
      end
    end,
  })
end

return M
