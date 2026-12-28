-- Completion item construction for wikilinks and headings.

local context = require("notee.complete.context")

local M = {}

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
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
  local ctx = vim.b[buf].notee_attached and context.context(buf, row, col) or nil
  if not ctx then
    return {}
  end
  return ctx.kind == "heading" and heading_items(buf, ctx) or file_items(buf, ctx)
end

return M
