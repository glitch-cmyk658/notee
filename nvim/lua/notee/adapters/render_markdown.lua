-- Optional render-markdown.nvim adapter.
--
-- render-markdown.nvim does not expose a public API for its builtin markdown
-- node renderers, so `notee.markdown` has to borrow its internal modules. All
-- of those private `require`s live here: if render-markdown is not installed
-- or its internal layout changes, `load()` returns nil and NoteE falls back to
-- its own highlighting without errors.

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

--- Load render-markdown's internal renderers. Returns nil when the plugin is
--- unavailable or incompatible instead of raising.
function M.load()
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
    return nil
  end
  return mods
end

return M
