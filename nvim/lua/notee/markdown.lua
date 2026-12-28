-- render-markdown.nvim integration for NoteE buffers.
--
-- render-markdown parses the buffer with the plain markdown treesitter
-- grammar, so a column-0 `# ...` comment inside a `@py` ... `@end` block looks
-- like an ATX heading: it gets a heading border, background band and its `#`
-- is replaced by an icon. NoteE treats everything between `@py` and `@end` as
-- Python. This module provides a `custom_handlers.markdown` implementation
-- that mirrors render-markdown's builtin markdown handler but skips heading
-- nodes whose rows fall inside `@py` bodies.
--
-- Usage (in the render-markdown.nvim plugin spec):
--
--   opts = function(_, opts)
--     opts.custom_handlers = require("notee.markdown").custom_handlers()
--     return opts
--   end
--
-- The handler is a no-op when render-markdown.nvim is not installed, and it
-- follows the same "plain markdown" behaviour for every other node.

local syntax = require("notee.syntax")

local M = {}

local QUERY = [[
    (fenced_code_block) @code

    [
        (thematic_break)
        (minus_metadata)
        (plus_metadata)
    ] @dash

    (document) @document

    (link_reference_definition (link_label) @footnote)

    [
        (atx_heading)
        (setext_heading)
    ] @heading

    (list_item) @list

    (section (paragraph) @paragraph)

    (block_quote) @quote

    (section) @section

    (pipe_table) @table
]]

local builtin = nil

-- Load render-markdown's internal renderers lazily, only when a NoteE markdown
-- buffer is actually rendered by render-markdown.
local function load()
  if builtin ~= nil then
    return builtin or nil
  end
  local ok, mods = pcall(function()
    return {
      Context = require("render-markdown.request.context"),
      Marks = require("render-markdown.lib.marks"),
      query = require("render-markdown.core.ts").parse("markdown", QUERY),
      renders = {
        code = require("render-markdown.render.markdown.code"),
        dash = require("render-markdown.render.markdown.dash"),
        document = require("render-markdown.render.markdown.document"),
        footnote = require("render-markdown.render.common.footnote"),
        heading = require("render-markdown.render.markdown.heading"),
        list = require("render-markdown.render.markdown.list"),
        paragraph = require("render-markdown.render.markdown.paragraph"),
        quote = require("render-markdown.render.markdown.quote"),
        section = require("render-markdown.render.markdown.section"),
        table = require("render-markdown.render.markdown.table"),
      },
    }
  end)
  if not ok or type(mods) ~= "table" then
    builtin = false
    return nil
  end
  builtin = mods
  return builtin
end

local function parse(ctx)
  local env = load()
  if not env then
    return {}
  end
  local py_rows = syntax.py_rows(ctx.buf)
  local context = env.Context.get(ctx.buf)
  local marks = env.Marks.new(context, false)
  context.view:nodes(ctx.root, env.query, function(capture, node)
    -- `# ...` comments at column 0 of a `@py` body are Python comments, not
    -- markdown headings: skip their heading decorations (icon, border, band).
    if capture == "heading" and py_rows[node.start_row] then
      return
    end
    local render = env.renders[capture]
    assert(render, ("unhandled markdown capture: %s"):format(capture))
    render:execute(context, marks, node)
  end)
  return marks:get()
end

--- Build the `custom_handlers` table for render-markdown.nvim.
---@return table<string, { parse: fun(ctx: table): table[] }>
function M.custom_handlers()
  return {
    markdown = { parse = parse },
  }
end

M.parse = parse

return M
