local M = {}

local suppress_until, suppress_keys, setup_done, show_pending = 0, false, false, false

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

--- Parse the wikilink being edited before byte column `col` (0-based, `row` 1-based).
function M.context(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  if not row or not col then
    if vim.api.nvim_get_current_buf() ~= buf then
      return nil
    end
    row, col = unpack(vim.api.nvim_win_get_cursor(0))
  end
  local line = vim.api.nvim_buf_get_lines(buf, row - 1, row, false)[1]
  if not line then
    return nil
  end
  local start, init = nil, 1
  while true do
    local s = line:sub(1, col):find("[[", init, true)
    if not s then
      break
    end
    start, init = s, s + 1
  end
  if not start then
    return nil
  end
  local inner = line:sub(start + 2, col)
  if inner:find("]]", 1, true) or inner:find("[[", 1, true) or inner:find("|", 1, true) then
    return nil
  end
  local has_close = line:find("]]", col + 1, true) ~= nil
  local hash = inner:find("#", 1, true)
  local boundary = nil
  for _, needle in ipairs(hash and { "|", "]]" } or { "#", "|", "]]" }) do
    local s = line:find(needle, col + 1, true)
    if s and (not boundary or s < boundary) then
      boundary = s
    end
  end
  return {
    kind = hash and "heading" or "file",
    target = hash and trim(inner:sub(1, hash - 1)) or nil,
    prefix = hash and inner:sub(hash + 1) or inner,
    start_col = start + 1,
    end_col = boundary and boundary - 1 or col,
    add_closing = not has_close and boundary == nil,
    link_start = start,
    line = line,
    row = row,
    col = col,
  }
end

local function make_item(ctx, text, details)
  local new_text = ctx.kind == "heading"
      and ((ctx.target and ctx.target ~= "") and (ctx.target .. "#" .. text) or ("#" .. text))
    or text
  local item = {
    label = text,
    filterText = text,
    sortText = text:lower(),
    kind = vim.lsp.protocol.CompletionItemKind.Text,
    insertTextFormat = vim.lsp.protocol.InsertTextFormat.PlainText,
    textEdit = {
      newText = ctx.add_closing and (new_text .. "]]") or new_text,
      range = {
        start = { line = ctx.row - 1, character = ctx.start_col },
        ["end"] = { line = ctx.row - 1, character = ctx.end_col },
      },
    },
    labelDetails = details,
    data = ctx.add_closing and { notee_auto_close = 2 } or nil,
  }
  return item
end

local function file_items(buf, ctx)
  local root = vim.b[buf].notee_root
  local index = root and require("notee.links").index_for(root)
  if not index then
    return {}
  end
  local current_name = vim.api.nvim_buf_get_name(buf)
  local current = current_name ~= "" and vim.fs.normalize(vim.fn.fnamemodify(current_name, ":p")) or nil
  local counts, root_norm = {}, vim.fs.normalize(root)
  for _, e in ipairs(index.notes or {}) do
    local k = e.stem:lower()
    counts[k] = (counts[k] or 0) + 1
  end
  local items, seen = {}, {}
  for _, e in ipairs(index.notes or {}) do
    local path = vim.fs.normalize(e.path)
    if path ~= current and not seen[path] then
      seen[path] = true
      local details = nil
      if (counts[e.stem:lower()] or 0) > 1 then
        local rel = e.rel_path or path:sub(#root_norm + 2)
        local dir = vim.fs.dirname(rel)
        details = { description = dir ~= "." and dir or rel }
      end
      items[#items + 1] = make_item(ctx, e.stem, details)
    end
  end
  table.sort(items, function(a, b)
    return a.label:lower() < b.label:lower()
  end)
  return items
end

local function heading_items(buf, ctx)
  local root = vim.b[buf].notee_root
  if not root then
    return {}
  end
  local items, seen = {}, {}
  for _, h in ipairs(require("notee.links").headings_for(root, trim(ctx.target or ""), buf)) do
    local text = type(h) == "table" and h.text or h
    if text and text ~= "" and not seen[text] then
      seen[text] = true
      items[#items + 1] = make_item(ctx, text)
    end
  end
  return items
end

function M.items(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  local ctx = vim.b[buf].notee_attached and M.context(buf, row, col) or nil
  if not ctx then
    return {}
  end
  return ctx.kind == "heading" and heading_items(buf, ctx) or file_items(buf, ctx)
end

function M.active_at(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  return vim.api.nvim_buf_is_valid(buf)
    and vim.b[buf].notee_attached
    and vim.bo[buf].filetype:match("^markdown")
    and M.context(buf, row, col) ~= nil
end

function M.active(buf)
  return M.active_at(buf)
end

function M.suppress(ms)
  suppress_until = math.max(suppress_until, (vim.uv or vim.loop).now() + (ms or 150))
  suppress_keys = true
end

local function maybe_show()
  local now = (vim.uv or vim.loop).now()
  if show_pending or vim.fn.mode() ~= "i" or suppress_keys or now < suppress_until or not M.active() then
    return
  end
  show_pending = true
  vim.schedule(function()
    show_pending = false
    local now2 = (vim.uv or vim.loop).now()
    if vim.fn.mode() ~= "i" or suppress_keys or now2 < suppress_until or not M.active() then
      return
    end
    local ok, blink = pcall(require, "blink.cmp")
    if not ok then
      return
    end
    local vis_ok, visible = pcall(blink.is_menu_visible)
    if not (vis_ok and visible) then
      pcall(blink.show, { providers = { "notee" } })
    end
  end)
end

function M.setup()
  if setup_done then
    return
  end
  setup_done = true
  local group = vim.api.nvim_create_augroup("NoteeComplete", { clear = true })
  vim.api.nvim_create_autocmd({ "InsertCharPre", "InsertEnter", "InsertLeave" }, {
    group = group,
    callback = function()
      suppress_keys, suppress_until = false, 0
    end,
  })
  vim.api.nvim_create_autocmd({ "TextChangedI", "CursorMovedI" }, { group = group, callback = maybe_show })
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
  return vis_ok and visible and blink or nil
end

function M.apply_keymaps(buf)
  if not vim.api.nvim_buf_is_valid(buf) or not pcall(require, "blink.cmp") then
    return
  end
  local function map(lhs, accept, desc)
    vim.keymap.set("i", lhs, function()
      local b = visible_blink()
      if b and accept(b) then
        return
      end
      feed(lhs)
    end, { buffer = buf, desc = "NoteE: " .. desc })
  end
  map("<Tab>", function(b) return b.select_and_accept() end, "接受补全 / Tab")
  map("<S-Tab>", function(b) return b.select_prev() end, "上一个补全项")
  map("<C-n>", function(b) return b.select_next() end, "下一个补全项")
  map("<C-p>", function(b) return b.select_prev() end, "上一个补全项")
  local function nav(fn)
    return function(b)
      fn(b)
      return true
    end
  end
  map("<Down>", nav(function(b) b.select_next() end), "下一个补全项")
  map("<Up>", nav(function(b) b.select_prev() end), "上一个补全项")
  map("<C-y>", function(b) return b.select_and_accept() end, "接受补全")
  map("<CR>", function(b) return b.get_selected_item() ~= nil and b.accept() end, "换行 / 接受选中补全")
  map("<C-e>", function(b) return b.hide() end, "关闭补全")
  vim.keymap.set("i", "<C-space>", function()
    if M.active(buf) then
      local ok, blink = pcall(require, "blink.cmp")
      if ok then
        pcall(blink.show, { providers = { "notee" } })
      end
    end
  end, { buffer = buf, desc = "NoteE: 打开链接补全" })
end

return M
