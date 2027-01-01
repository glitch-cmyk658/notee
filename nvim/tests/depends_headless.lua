local expected = dofile("nvim/tests/language_fixture.lua")
local root = vim.fn.tempname()
vim.fn.mkdir(root, "p")
vim.fn.writefile({}, root .. "/.notee")
local report, source = root .. "/report.md", root .. "/item.md"
vim.fn.writefile({ "# Report", "@depends data = [[Stock]]", "@py",
  'with open("runs", "a") as f: f.write(data["title"] + "\\n")', "@end" }, report)
vim.fn.writefile({ "# Stock", "@py", "open('bad','w')", "@end" }, source)
vim.cmd("filetype plugin indent on")
require("notee").setup({ lsp = false })
vim.cmd.edit(vim.fn.fnameescape(report))
local buf = vim.api.nvim_get_current_buf()
local report_win = vim.api.nvim_get_current_win()
local function output()
  for _, b in ipairs(vim.api.nvim_list_bufs()) do
    if vim.bo[b].filetype == "notee-output" then
      return table.concat(vim.api.nvim_buf_get_lines(b, 0, -1, false), "\n")
    end
  end
  return ""
end
local function runs(count)
  assert(vim.wait(4000, function()
    return vim.fn.filereadable(root .. "/runs") == 1 and #vim.fn.readfile(root .. "/runs") == count
      and output():find(expected("NoteE run · 成功", "NoteE run · ok"), 1, true)
  end, 10), output())
  vim.cmd.NoteeClear()
end
local function virtual()
  local ns = vim.api.nvim_get_namespaces().notee_preview
  return vim.inspect(vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, { details = true }))
end
local function wait_for(s)
  assert(vim.wait(3000, function() return virtual():find(s, 1, true) end, 10), virtual())
end
local prompt, buttons, answer, asks = "", "", 1, 0
vim.fn.confirm = function(text, btns, default)
  assert(default == 1)
  prompt, buttons, asks = text, btns, asks + 1
  return answer
end
vim.cmd.NoteeDeps()
assert(output():find("item.md", 1, true), output())
vim.cmd.NoteeClear()
vim.cmd.NoteeRun()
assert(asks == 1 and prompt:find("data = [[Stock]]", 1, true) and prompt:find("item.md", 1, true), prompt)
assert(buttons == expected("取消(&C)\n运行(&R)", "&Cancel\n&Run"), "localized confirm buttons: " .. tostring(buttons))
assert(vim.fn.filereadable(root .. "/runs") == 0)
answer = 2
vim.cmd.NoteeRun()
runs(1)
vim.cmd.NoteeRun()
runs(2)
assert(asks == 2)
wait_for(expected("已记录的输入未变", "Recorded inputs unchanged"))
vim.cmd.split(vim.fn.fnameescape(source))
local source_win = vim.api.nvim_get_current_win()
vim.cmd.NoteeDependents()
assert(output():find("report.md:2", 1, true), output())
vim.cmd.NoteeClear()
vim.api.nvim_buf_set_lines(0, 0, 1, false, { "# Edited" })
vim.api.nvim_exec_autocmds("TextChanged", { buffer = 0 })
wait_for(expected("有未保存的笔记", "Unsaved notes"))
vim.api.nvim_set_current_win(report_win)
assert(vim.api.nvim_get_current_buf() == buf)
answer = 1
vim.cmd.NoteeRun()
assert(asks == 3 and prompt:find(expected("磁盘内容", "saved files"), 1, true), prompt)
vim.api.nvim_set_current_win(source_win)
vim.cmd("bdelete!")
vim.fn.writefile({ "# Replacement" }, root .. "/Stock.md")
vim.cmd.NoteeRun()
assert(asks == 4 and prompt:find("item.md", 1, true) and prompt:find("Stock.md", 1, true), prompt)
answer = 2
vim.cmd.NoteeRun()
runs(3)
assert(vim.deep_equal(vim.fn.readfile(root .. "/runs"), { "Stock", "Stock", "Replacement" }))
assert(vim.fn.filereadable(root .. "/bad") == 0)
vim.fn.delete(root, "rf")
print("NoteE dependency tests passed")
