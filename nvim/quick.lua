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

-- Never write synchronously on every keystroke (that stutters in a full
-- LazyVim config). Save on the events that matter and flush on a slow timer
-- as a safety net for a killed terminal.
vim.api.nvim_create_autocmd({ "InsertLeave", "FocusLost", "BufLeave", "VimLeavePre" }, {
  buffer = draft_buf,
  callback = save_draft,
})
local timer = vim.uv.new_timer()
timer:start(
  1000,
  1000,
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

local hint = vim.env.NOTEE_QUICK_LANG == "en"
  and "NoteE Quick note: Exit nvim (:wq / :q) to file your note. Drafts autosave."
  or "NoteE 随手记：退出 nvim（:wq / :q）后选工作区和合集；直接关窗也会自动保存草稿"
vim.notify(hint, vim.log.levels.INFO)
