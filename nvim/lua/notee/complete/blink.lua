local source = {}

function source.new(opts)
  return setmetatable({ opts = opts or {} }, { __index = source })
end

function source:enabled()
  return require("notee.complete").active()
end

function source:get_trigger_characters()
  return { "[", "#" }
end

function source:get_completions(ctx, callback)
  local ok, items = pcall(require("notee.complete").items, ctx.bufnr, ctx.cursor[1], ctx.cursor[2])
  callback({
    items = ok and items or {},
    is_incomplete_forward = false,
    is_incomplete_backward = false,
  })
end

function source:execute(_ctx, item, callback, default_implementation)
  local auto_close = item.data and item.data.notee_auto_close or 0
  -- Acceptance itself changes the buffer; don't immediately re-open the menu.
  require("notee.complete").suppress(150)
  default_implementation()
  if auto_close > 0 then
    local win = vim.api.nvim_get_current_win()
    local cursor = vim.api.nvim_win_get_cursor(win)
    vim.api.nvim_win_set_cursor(win, { cursor[1], math.max(0, cursor[2] - auto_close) })
  end
  callback()
end

return source
