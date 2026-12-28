-- Optional marksman LSP compatibility shim.
--
-- marksman parses plain Markdown, so it reports "Link to non-existent ..." for
-- NoteE wikilinks that resolve successfully (for example links by title
-- fallback or with spaces). This adapter wraps the client's
-- `textDocument/publishDiagnostics` handler and drops only those false
-- positives that NoteE's own index resolved. Every step is fail-open: if a
-- future Neovim/marksman changes handler layout, diagnostics pass through
-- untouched and the rest of the plugin keeps working.

local M = {}

--- Install the filter on a marksman client. Idempotent; no-op for other
--- clients or clients that are missing the expected handler slot.
---@param client table|nil
---@return boolean installed
function M.install(client)
  if not client or client.name ~= "marksman" or client._notee_diag_filter then
    return false
  end
  local handlers = type(client.handlers) == "table" and client.handlers or {}
  client.handlers = handlers
  local original = handlers["textDocument/publishDiagnostics"]
    or vim.lsp.handlers["textDocument/publishDiagnostics"]
  if type(original) ~= "function" then
    return false
  end
  client._notee_diag_filter = true
  handlers["textDocument/publishDiagnostics"] = function(err, result, ctx, config)
    if result and result.diagnostics and #result.diagnostics > 0 and result.uri then
      local ok, buf = pcall(function()
        return vim.fn.bufnr(vim.uri_to_fname(result.uri))
      end)
      if ok and buf and buf > 0 and vim.api.nvim_buf_is_loaded(buf) and vim.b[buf].notee_attached then
        local filter_ok, filtered = pcall(
          require("notee.links").filter_marksman_diagnostics,
          buf,
          result.diagnostics
        )
        if filter_ok and type(filtered) == "table" and #filtered ~= #result.diagnostics then
          result = vim.tbl_extend("force", {}, result, { diagnostics = filtered })
        end
      end
    end
    return original(err, result, ctx, config)
  end
  return true
end

return M
