-- Extra config loaded on top of the user's normal nvim configuration when
-- editing a NoteE quick-note draft (`notee quick`). It deliberately leaves
-- appearance, plugins, keymaps and colorscheme to the user's config; it only
-- adds autosave so quitting nvim or closing the terminal window never loses
-- the draft.
local draft_buf = vim.api.nvim_get_current_buf()

local function save_draft()
  if not vim.api.nvim_buf_is_valid(draft_buf) then
    return
  end
  if not vim.bo[draft_buf].modified then
    return
  end
  vim.api.nvim_buf_call(draft_buf, function()
    vim.cmd("silent! noautocmd write")
  end)
end

-- A draft file should never produce swap-file recovery prompts if the window
-- is killed abruptly.
vim.bo[draft_buf].swapfile = false

vim.api.nvim_create_autocmd(
  { "TextChanged", "TextChangedI", "TextChangedP", "InsertLeave", "FocusLost", "BufLeave", "VimLeavePre" },
  { buffer = draft_buf, callback = save_draft }
)
vim.api.nvim_create_autocmd("VimLeavePre", { callback = save_draft })

-- Belt and suspenders: some events (especially TextChangedI) can be deferred,
-- so also flush periodically while the buffer is dirty.
local timer = vim.uv.new_timer()
timer:start(
  250,
  250,
  vim.schedule_wrap(function()
    save_draft()
  end)
)
vim.api.nvim_create_autocmd("VimLeavePre", {
  callback = function()
    timer:stop()
    timer:close()
  end,
})

vim.notify("NoteE 随手记：退出 nvim（:wq / :q）后选合集；直接关窗也会自动保存草稿", vim.log.levels.INFO)
