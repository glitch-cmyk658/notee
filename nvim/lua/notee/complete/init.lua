local M = {}

local suppress_until = 0
local suppress_keys = false
local setup_done = false
local show_pending = false

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function first_after(line, from, needles)
  local best = nil
  for _, needle in ipairs(needles) do
    local s = line:find(needle, from, true)
    if s and (not best or s < best) then
      best = s
    end
  end
  return best
end

--- Parse the wikilink being edited before the cursor.
--- `row` is 1-based (Neovim cursor row), `col` is a 0-based byte offset.
function M.context(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  if not row or not col then
    if vim.api.nvim_get_current_buf() ~= buf then
      return nil
    end
    local cursor = vim.api.nvim_win_get_cursor(0)
    row, col = cursor[1], cursor[2]
  end
  local line = vim.api.nvim_buf_get_lines(buf, row - 1, row, false)[1]
  if not line then
    return nil
  end
  local prefix = line:sub(1, col)
  local start = nil
  local init = 1
  while true do
    local s = prefix:find("[[", init, true)
    if not s then
      break
    end
    start = s
    init = s + 1
  end
  if not start then
    return nil
  end
  local inner = line:sub(start + 2, col)
  if inner:find("]]", 1, true) or inner:find("[[", 1, true) then
    return nil
  end
  if inner:find("|", 1, true) then
    return nil
  end

  local has_close = line:find("]]", col + 1, true) ~= nil
  local hash = inner:find("#", 1, true)
  if hash then
    local target = trim(inner:sub(1, hash - 1))
    local boundary = first_after(line, col + 1, { "|", "]]" })
    local end_col = boundary and (boundary - 1) or col
    return {
      kind = "heading",
      target = target,
      prefix = inner:sub(hash + 1),
      -- Replace from right after `[[` so whitespace around `#` is normalized.
      start_col = start + 1,
      end_col = end_col,
      add_closing = (not has_close) and boundary == nil,
      link_start = start,
      line = line,
      row = row,
      col = col,
    }
  end

  local boundary = first_after(line, col + 1, { "#", "|", "]]" })
  local end_col = boundary and (boundary - 1) or col
  return {
    kind = "file",
    target = nil,
    prefix = inner,
    start_col = start + 1,
    end_col = end_col,
    add_closing = (not has_close) and boundary == nil,
    link_start = start,
    line = line,
    row = row,
    col = col,
  }
end

local function make_item(ctx, text, label_details)
  local new_text = text
  if ctx.kind == "heading" then
    if ctx.target and ctx.target ~= "" then
      new_text = ctx.target .. "#" .. text
    else
      new_text = "#" .. text
    end
  end
  local data = nil
  if ctx.add_closing then
    new_text = new_text .. "]]"
    data = { notee_auto_close = 2 }
  end
  local item = {
    label = text,
    filterText = text,
    sortText = text:lower(),
    kind = vim.lsp.protocol.CompletionItemKind.Text,
    insertTextFormat = vim.lsp.protocol.InsertTextFormat.PlainText,
    textEdit = {
      newText = new_text,
      range = {
        start = { line = ctx.row - 1, character = ctx.start_col },
        ["end"] = { line = ctx.row - 1, character = ctx.end_col },
      },
    },
  }
  if label_details then
    item.labelDetails = label_details
  end
  if data then
    item.data = data
  end
  return item
end

local function file_items(buf, ctx)
  local root = vim.b[buf].notee_root
  if not root then
    return {}
  end
  local links = require("notee.links")
  local index = links.index_for(root)
  local counts = {}
  for _, entry in ipairs(index.notes) do
    local key = entry.stem:lower()
    counts[key] = (counts[key] or 0) + 1
  end
  local current_name = vim.api.nvim_buf_get_name(buf)
  local current = current_name ~= "" and vim.fs.normalize(vim.fn.fnamemodify(current_name, ":p")) or nil
  local root_norm = vim.fs.normalize(root)
  local items, seen = {}, {}
  for _, entry in ipairs(index.notes) do
    local path = vim.fs.normalize(vim.fn.fnamemodify(entry.path, ":p"))
    if path ~= current and not seen[path] then
      seen[path] = true
      local details = nil
      if (counts[entry.stem:lower()] or 0) > 1 then
        local rel = path:sub(#root_norm + 2)
        local dir = vim.fs.dirname(rel)
        details = { description = dir ~= "." and dir or rel }
      end
      table.insert(items, make_item(ctx, entry.stem, details))
    end
  end
  table.sort(items, function(a, b)
    return a.label:lower() < b.label:lower()
  end)
  return items
end

local function heading_lines(buf, root, target)
  local links = require("notee.links")
  if target == "" then
    return vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  end
  local index = links.index_for(root)
  local key = target:lower()
  local candidates = index.by_stem[key]
  if not candidates or #candidates == 0 then
    candidates = index.by_title[key]
  end
  if not candidates or #candidates ~= 1 then
    return nil
  end
  return links.lines_for(candidates[1].path)
end

local function heading_items(buf, ctx)
  local root = vim.b[buf].notee_root
  if not root then
    return {}
  end
  local lines = heading_lines(buf, root, trim(ctx.target or ""))
  if not lines then
    return {}
  end
  local headings = require("notee.links").headings_from_lines(lines)
  local items = {}
  for _, heading in ipairs(headings) do
    table.insert(items, make_item(ctx, heading))
  end
  return items
end

--- Completion items for the wikilink under/around the cursor.
function M.items(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.b[buf].notee_attached then
    return {}
  end
  local ctx = M.context(buf, row, col)
  if not ctx then
    return {}
  end
  if ctx.kind == "heading" then
    return heading_items(buf, ctx)
  end
  return file_items(buf, ctx)
end

--- True when the given position is inside an open wikilink in a NoteE note buffer.
function M.active_at(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return false
  end
  if not vim.bo[buf].filetype:match("^markdown") then
    return false
  end
  return M.context(buf, row, col) ~= nil
end

--- True when the cursor is inside an open wikilink in a NoteE note buffer.
function M.active(buf)
  return M.active_at(buf)
end

--- Avoid re-opening the menu during/right after accepting an item.
function M.suppress(ms)
  local now = (vim.uv or vim.loop).now()
  suppress_until = math.max(suppress_until, now + (ms or 150))
  suppress_keys = true
end

function M.setup()
  if setup_done then
    return
  end
  setup_done = true
  local group = vim.api.nvim_create_augroup("NoteeComplete", { clear = true })
  -- 接受补全之后，直到用户真的再敲下一个字符/重新进入插入模式前，都不自动弹回菜单。
  -- （有些插件/Neovim 会在接受后补发一次 TextChangedI。）
  vim.api.nvim_create_autocmd({ "InsertCharPre", "InsertEnter", "InsertLeave" }, {
    group = group,
    callback = function()
      suppress_keys = false
      suppress_until = 0
    end,
  })
  vim.api.nvim_create_autocmd({ "TextChangedI", "CursorMovedI" }, {
    group = group,
    callback = function()
      if vim.fn.mode() ~= "i" then
        return
      end
      local now = (vim.uv or vim.loop).now()
      if suppress_keys or now < suppress_until then
        return
      end
      local buf = vim.api.nvim_get_current_buf()
      if not M.active(buf) then
        return
      end
      if show_pending then
        return
      end
      show_pending = true
      vim.schedule(function()
        show_pending = false
        if vim.fn.mode() ~= "i" then
          return
        end
        if suppress_keys or (vim.uv or vim.loop).now() < suppress_until then
          return
        end
        local cur = vim.api.nvim_get_current_buf()
        if not M.active(cur) then
          return
        end
        local ok, blink = pcall(require, "blink.cmp")
        if not ok then
          return
        end
        local vis_ok, visible = pcall(blink.is_menu_visible)
        if vis_ok and visible then
          return
        end
        pcall(blink.show, { providers = { "notee" } })
      end)
    end,
  })
end

local function feed(keys)
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes(keys, true, false, true), "n", false)
end

local function visible_blink()
  local ok, blink = pcall(require, "blink.cmp")
  if not ok then
    return nil
  end
  local vis_ok, visible = pcall(blink.is_menu_visible)
  if vis_ok and visible then
    return blink
  end
  return nil
end

--- Insert-mode keys for accepting the link menu even though blink's own
--- keymaps are not installed in markdown buffers (blink is disabled there).
function M.apply_keymaps(buf)
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  -- blink.cmp is an optional dependency. Without it there is no menu to
  -- accept, so don't shadow the user's insert-mode keys at all.
  if not pcall(require, "blink.cmp") then
    return
  end
  vim.keymap.set("i", "<Tab>", function()
    local blink = visible_blink()
    if blink and blink.select_and_accept() then
      return
    end
    feed("<Tab>")
  end, { buffer = buf, desc = "NoteE: 接受补全 / Tab" })
  vim.keymap.set("i", "<S-Tab>", function()
    local blink = visible_blink()
    if blink and blink.select_prev() then
      return
    end
    feed("<S-Tab>")
  end, { buffer = buf, desc = "NoteE: 上一个补全项" })
  vim.keymap.set("i", "<C-n>", function()
    local blink = visible_blink()
    if blink and blink.select_next() then
      return
    end
    feed("<C-n>")
  end, { buffer = buf, desc = "NoteE: 下一个补全项" })
  vim.keymap.set("i", "<C-p>", function()
    local blink = visible_blink()
    if blink and blink.select_prev() then
      return
    end
    feed("<C-p>")
  end, { buffer = buf, desc = "NoteE: 上一个补全项" })
  vim.keymap.set("i", "<Down>", function()
    local blink = visible_blink()
    if blink then
      blink.select_next()
      return
    end
    feed("<Down>")
  end, { buffer = buf, desc = "NoteE: 下一个补全项" })
  vim.keymap.set("i", "<Up>", function()
    local blink = visible_blink()
    if blink then
      blink.select_prev()
      return
    end
    feed("<Up>")
  end, { buffer = buf, desc = "NoteE: 上一个补全项" })
  vim.keymap.set("i", "<C-y>", function()
    local blink = visible_blink()
    if blink and blink.select_and_accept() then
      return
    end
    feed("<C-y>")
  end, { buffer = buf, desc = "NoteE: 接受补全" })
  vim.keymap.set("i", "<CR>", function()
    local blink = visible_blink()
    if blink and blink.get_selected_item() ~= nil and blink.accept() then
      return
    end
    feed("<CR>")
  end, { buffer = buf, desc = "NoteE: 换行 / 接受选中补全" })
  vim.keymap.set("i", "<C-e>", function()
    local blink = visible_blink()
    if blink and blink.hide() then
      return
    end
    feed("<C-e>")
  end, { buffer = buf, desc = "NoteE: 关闭补全" })
  vim.keymap.set("i", "<C-space>", function()
    if not M.active(buf) then
      return
    end
    local ok, blink = pcall(require, "blink.cmp")
    if ok then
      pcall(blink.show, { providers = { "notee" } })
    end
  end, { buffer = buf, desc = "NoteE: 打开链接补全" })
end

return M
