-- Minimal nvim config for NoteE quick notes (used by `notee quick`).
-- Keeps the floating window clean and autosaves so closing the kitty window
-- with the compositor's Mod+Q never loses the draft.
vim.o.number = false
vim.o.relativenumber = false
vim.o.wrap = true
vim.o.linebreak = true
vim.o.laststatus = 0
vim.o.showtabline = 0
vim.o.showmode = false
vim.o.ruler = false
vim.o.cmdheight = 1
vim.o.signcolumn = "no"
vim.o.conceallevel = 0
vim.o.shiftwidth = 2
vim.o.expandtab = true
vim.o.cursorline = true
vim.o.autowriteall = true
vim.o.updatetime = 150
vim.o.shortmess = vim.o.shortmess .. "I"

local function save_draft()
  if vim.api.nvim_buf_get_name(0) == "" then
    return
  end
  if vim.bo.modified then
    vim.cmd("silent! write")
  end
end

vim.api.nvim_create_autocmd(
  { "TextChanged", "TextChangedI", "TextChangedP", "InsertLeave", "FocusLost", "BufLeave", "VimLeavePre" },
  { callback = save_draft }
)

vim.api.nvim_echo(
  { { "随手记：写完按 Mod+Q 关闭窗口，然后选合集（Esc 跳过，草稿保留）", "Comment" } },
  false,
  {}
)
