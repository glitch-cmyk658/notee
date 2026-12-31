local expected = dofile("nvim/tests/language_fixture.lua")
local debug_dir = vim.fn.getcwd() .. "/target/debug"
if vim.uv.fs_stat(debug_dir .. "/notee") then
  vim.env.PATH = debug_dir .. ":" .. (vim.env.PATH or "")
end
local root = vim.fn.tempname()
vim.fn.mkdir(root, "p")
vim.fn.writefile({}, root .. "/.notee")
local report = root .. "/report.md"
local item = root .. "/item.md"
vim.fn.writefile({
  "# Report",
  '@query items = tag="cost" sort=path',
  "@py",
  'with open("runs", "a") as f: f.write(".")',
  'print("\\x1b[2J[[total]]", len(items))',
  "@end",
}, report)
vim.fn.writefile({ '@property tag="cost"', "# Item" }, item)
local result = vim.system({ "notee", "--root", root, "run", report }):wait()
assert(result.code == 0, result.stderr)
vim.cmd("filetype plugin indent on")
require("notee").setup({ lsp = false })
vim.cmd.edit(vim.fn.fnameescape(report))
local buf = vim.api.nvim_get_current_buf()
local ns = vim.api.nvim_get_namespaces().notee_preview
local function virtual()
  local lines = {}
  for _, mark in ipairs(vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, { details = true })) do
    for _, line in ipairs(mark[4].virt_lines) do
      lines[#lines + 1] = line[1][1]
    end
  end
  return table.concat(lines, "\n")
end
local function wait_for(message)
  assert(vim.wait(3000, function() return virtual():find(message, 1, true) ~= nil end, 10),
    "expected " .. message .. ", got " .. virtual())
end
local matched = expected("已记录的输入未变", "Recorded inputs unchanged")
local dirty = expected("有未保存的笔记", "Unsaved notes")
local stale = expected("已过期", "Stale")
wait_for(matched)
assert(virtual():find("[[total]] 1", 1, true) and not virtual():find("\27", 1, true))
assert(not vim.bo[buf].modified and #vim.api.nvim_list_wins() == 1)
assert(vim.fn.exists(":NoteePreview") == 2)
vim.cmd("NoteePreview")
assert(vim.wait(3000, function()
  for _, b in ipairs(vim.api.nvim_list_bufs()) do
    if vim.bo[b].filetype == "notee-output" then
      return table.concat(vim.api.nvim_buf_get_lines(b, 0, -1, false), "\n"):find("[[total]] 1", 1, true)
    end
  end
end, 10))
assert(vim.api.nvim_get_current_buf() == buf)
vim.cmd("NoteeClear")
vim.cmd.split(vim.fn.fnameescape(item))
vim.api.nvim_buf_set_lines(0, 1, 2, false, { "# Changed" })
vim.api.nvim_exec_autocmds("TextChanged", { buffer = 0 })
wait_for(dirty)
vim.cmd("silent write")
wait_for(stale)
vim.cmd("close")
wait_for(stale)
vim.api.nvim_buf_set_lines(buf, 0, 1, false, { "# Unsaved" })
vim.api.nvim_exec_autocmds("TextChanged", { buffer = buf })
wait_for(dirty)
assert(vim.fn.readfile(report)[1] == "# Report")
assert(vim.fn.readfile(root .. "/runs")[1] == ".")
assert(#vim.fn.readfile(root .. "/.state/history.jsonl") == 1)
vim.fn.delete(root, "rf")
print("NoteE preview headless tests passed")
