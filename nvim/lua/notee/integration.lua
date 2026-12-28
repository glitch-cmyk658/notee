-- Public host-integration API for people wiring NoteE into their own Neovim
-- configuration (blink.cmp, render-markdown.nvim, completion autocmds).
--
-- Prefer this module over reaching into `notee.complete.*` / `notee.markdown`
-- internals directly; `notee.complete.active*` / `lsp_active*` and
-- `notee.markdown.custom_handlers` remain available for compatibility.
--
--   local notee = require("notee.integration")
--   notee.complete(buf, row, col) -- "link" | "lsp" | nil
--   notee.markdown_handlers()     -- render-markdown `custom_handlers` table

local M = {}

--- Completion context at `(buf, row, col)`; omitted arguments use the current
--- buffer/cursor.
---@param buf integer|nil
---@param row integer|nil 1-based line
---@param col integer|nil 0-based byte column
---@return "link"|"lsp"|nil
function M.complete(buf, row, col)
  local complete = require("notee.complete")
  if complete.active_at(buf, row, col) then
    return "link"
  end
  if complete.lsp_active_at(buf, row, col) then
    return "lsp"
  end
  return nil
end

--- `custom_handlers` table for render-markdown.nvim. Returns a valid no-op
--- handler table when render-markdown is not installed.
---@return table
function M.markdown_handlers()
  return require("notee.markdown").custom_handlers()
end

return M
