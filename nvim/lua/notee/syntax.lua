local tr = require("notee.language").text
-- NoteE-aware syntax highlighting for markdown buffers.
--
-- The markdown syntax highlighter does not know about NoteE: directive lines
-- (`@property`, `@trigger`, ...) are plain text and `@py ... @end` bodies are
-- parsed as markdown paragraphs (inline code spans, links, emphasis and their
-- conceal marks bleed into Python code). This module scans the buffer with
-- the same structural rules as the Rust parser and paints:
--   * directive names / double-quoted strings / numbers on `@` lines, and
--   * Python treesitter captures inside `@py` blocks, layered above the
--     markdown treesitter highlights.
-- It degrades silently when no python treesitter parser/query is available.

local M = {}

local scan = require("notee.syntax.scan")
local paint = require("notee.syntax.paint")

local timers = {}

local function uv()
  return vim.uv or vim.loop
end

local function cancel_timer(buf)
  local timer = timers[buf]
  if timer then
    timers[buf] = nil
    if not timer:is_closing() then
      timer:stop()
      timer:close()
    end
  end
end

local function schedule_refresh(buf, delay)
  cancel_timer(buf)
  local timer = uv().new_timer()
  timers[buf] = timer
  timer:start(
    delay,
    0,
    vim.schedule_wrap(function()
      if timers[buf] == timer then
        timers[buf] = nil
      end
      if not timer:is_closing() then
        timer:close()
      end
      if vim.api.nvim_buf_is_valid(buf) and vim.api.nvim_buf_is_loaded(buf) then
        paint.apply(buf)
      end
    end)
  )
end

function M.refresh(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  cancel_timer(buf)
  paint.apply(buf)
end

local colorscheme_hooked = false

function M.attach(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  if vim.b[buf].notee_syntax_attached then
    M.refresh(buf)
    return
  end
  vim.b[buf].notee_syntax_attached = true
  if not colorscheme_hooked then
    colorscheme_hooked = true
    vim.api.nvim_create_autocmd("ColorScheme", {
      group = vim.api.nvim_create_augroup("NoteESyntaxColorscheme", { clear = true }),
      callback = function()
        for _, candidate in ipairs(vim.api.nvim_list_bufs()) do
          if
            vim.api.nvim_buf_is_valid(candidate)
            and vim.api.nvim_buf_is_loaded(candidate)
            and vim.b[candidate].notee_syntax_attached
          then
            M.refresh(candidate)
          end
        end
      end,
      desc = tr("NoteE: 切换配色后刷新语法高亮颜色", "NoteE: refresh syntax highlight colors after colorscheme change"),
    })
  end
  local group = vim.api.nvim_create_augroup("NoteeSyntaxBuf" .. buf, { clear = true })
  vim.api.nvim_create_autocmd({ "TextChanged", "TextChangedI" }, {
    group = group,
    buffer = buf,
    callback = function()
      schedule_refresh(buf, 60)
    end,
    desc = tr("NoteE: 延迟刷新语法高亮", "NoteE: refresh syntax highlighting (debounced)"),
  })
  vim.api.nvim_create_autocmd({ "InsertLeave", "BufWritePost", "BufReadPost" }, {
    group = group,
    buffer = buf,
    callback = function()
      M.refresh(buf)
    end,
    desc = tr("NoteE: 刷新语法高亮", "NoteE: refresh syntax highlighting"),
  })
  vim.api.nvim_create_autocmd({ "BufWipeout", "BufDelete" }, {
    group = group,
    buffer = buf,
    callback = function()
      cancel_timer(buf)
      vim.schedule(function()
        pcall(vim.api.nvim_del_augroup_by_id, group)
      end)
    end,
    desc = tr("NoteE: 清理语法高亮", "NoteE: clean up syntax highlighting"),
  })
  M.refresh(buf)
end

function M.py_rows(buf)
  return scan.py_rows(buf)
end

return M
