local tr = require("notee.language").text
-- Public NoteE wikilink/LSP completion API and blink.cmp keymap integration.
-- Parsing lives in `complete.context`, item building in `complete.items`.

local M = {}

local blink = require("notee.adapters.blink")
local context = require("notee.complete.context")
local items = require("notee.complete.items")

local suppress_until, suppress_keys, setup_done, show_pending = 0, false, false, false

local function cfg()
  return require("notee").config or {}
end

M.context = context.context
M.active_at = context.active_at
M.active = context.active
M.lsp_active_at = context.lsp_active_at
M.lsp_active = context.lsp_active
M.items = items.items

function M.suppress(ms)
  suppress_until = math.max(suppress_until, (vim.uv or vim.loop).now() + (ms or 150))
  suppress_keys = true
end

local function maybe_show()
  if not cfg().complete_auto_show then
    return
  end
  local now = (vim.uv or vim.loop).now()
  if show_pending or vim.fn.mode() ~= "i" or suppress_keys or now < suppress_until or not M.active() then
    return
  end
  show_pending = true
  vim.schedule(function()
    show_pending = false
    if not cfg().complete_auto_show then
      return
    end
    local now2 = (vim.uv or vim.loop).now()
    if vim.fn.mode() ~= "i" or suppress_keys or now2 < suppress_until or not M.active() then
      return
    end
    if blink.available() and not blink.visible() then
      blink.show({ "notee" })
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

function M.apply_keymaps(buf)
  if not vim.api.nvim_buf_is_valid(buf) or not blink.available() then
    return
  end
  local function map(lhs, accept, desc)
    vim.keymap.set("i", lhs, function()
      if blink.visible() and accept() then
        return
      end
      feed(lhs)
    end, { buffer = buf, desc = "NoteE: " .. desc })
  end
  map("<Tab>", blink.select_and_accept, tr("接受补全 / Tab", "Accept completion / Tab"))
  map("<S-Tab>", blink.select_prev, tr("上一个补全项", "Previous completion"))
  map("<C-n>", blink.select_next, tr("下一个补全项", "Next completion"))
  map("<C-p>", blink.select_prev, tr("上一个补全项", "Previous completion"))
  local function nav(fn)
    return function()
      fn()
      return true
    end
  end
  map("<Down>", nav(blink.select_next), tr("下一个补全项", "Next completion"))
  map("<Up>", nav(blink.select_prev), tr("上一个补全项", "Previous completion"))
  map("<C-y>", blink.select_and_accept, tr("接受补全", "Accept completion"))
  map("<CR>", function()
    return blink.selected_item() ~= nil and blink.accept()
  end, tr("换行 / 接受选中补全", "New line / accept selected completion"))
  map("<C-e>", blink.hide, tr("关闭补全", "Close completion"))
  vim.keymap.set("i", "<C-space>", function()
    if not blink.available() then
      return
    end
    if M.active(buf) then
      blink.show({ "notee" })
    elseif M.lsp_active_at(buf) then
      blink.show()
    end
  end, { buffer = buf, desc = tr("NoteE: 打开链接/指令补全", "NoteE: Show link and directive completions") })
end

return M
