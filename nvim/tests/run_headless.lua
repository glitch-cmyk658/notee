-- Headless tests for Notee run/check/clear commands.
-- Run from the repo root (needs `notee` in PATH):
--   nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/run_headless.lua

local expected = dofile("nvim/tests/language_fixture.lua")
local failures = {}
local function check(cond, msg)
  if not cond then
    table.insert(failures, msg)
    io.stderr:write("FAIL: " .. msg .. "\n")
    end
end

local repo_debug = vim.fn.getcwd() .. "/target/debug"
if vim.uv.fs_stat(repo_debug .. "/notee") then
  vim.env.PATH = repo_debug .. ":" .. (vim.env.PATH or "")
end

local function wait_for(predicate, timeout)
  return vim.wait(timeout or 5000, predicate, 20)
end

local function find_output()
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_valid(buf) and vim.bo[buf].filetype == "notee-output" then
      return buf, vim.api.nvim_buf_get_lines(buf, 0, -1, false)
    end
  end
  return nil, nil
end

local function output_text()
  local _, lines = find_output()
  return table.concat(lines or {}, "\n")
end

local root = vim.fn.tempname()
vim.fn.mkdir(root, "p")
vim.fn.writefile({}, root .. "/.notee")
vim.cmd("filetype plugin indent on")

local note = root .. "/hello.md"
vim.fn.writefile({
  "# Hello",
  '@input who="world"',
  '@property collection="test" tag="x"',
  "@py",
  'print(f"hello {who}")',
  "@end",
  "",
}, note)

require("notee").setup()
vim.cmd("edit " .. vim.fn.fnameescape(note))
local note_buf = vim.api.nvim_get_current_buf()
local note_win = vim.api.nvim_get_current_win()
check(vim.b[note_buf].notee_attached == true, "note attached")
check(vim.fn.exists(":NoteeRun") == 2, ":NoteeRun command exists")
check(vim.fn.exists(":NoteeCheck") == 2, ":NoteeCheck command exists")
check(vim.fn.exists(":NoteeClear") == 2, ":NoteeClear command exists")

local abbrevs = vim.api.nvim_buf_call(note_buf, function()
  return vim.fn.execute("abbrev <buffer>")
end)
check(
  abbrevs:find("NoteeRun", 1, true) ~= nil
    and abbrevs:find("NoteeCheck", 1, true) ~= nil
    and abbrevs:find("NoteeClear", 1, true) ~= nil
    and abbrevs:find("NoteeSearch", 1, true) ~= nil,
  "buffer-local command abbreviations ce/ck/co/ns are registered"
)

-- @input parsing is delegated to `notee inspect --json` (Rust is the single
-- source of truth); the Lua plugin only consumes the JSON.
local input_note = root .. "/inputs.md"
vim.fn.writefile({
  "# Inputs",
  "@input needed",
  '@input optional="ok"',
  "@py",
  "print(needed, optional)",
  "@end",
  "",
}, input_note)
local run_mod = require("notee.run")
local required, inputs_err = run_mod.required_inputs(input_note, root)
check(
  required ~= nil and #required == 1 and required[1] == "needed",
  "required_inputs uses `notee inspect`: "
    .. tostring(inputs_err)
    .. " / "
    .. vim.inspect(required)
)
local inspected = run_mod.inspect(input_note, root)
check(
  inspected ~= nil and inspected.title == "Inputs" and #inspected.inputs == 2,
  "inspect returns parsed metadata"
)

-- Headless feedkeys is flaky for cmdline abbreviations; tmux/interactive
-- checks cover `:ce`/`:ck`/`:co`, and here we exercise the underlying commands.
vim.cmd("NoteeRun")
local ok = wait_for(function()
  return output_text():find("hello world", 1, true) ~= nil
end)
check(ok, "NoteeRun printed hello world; output: " .. output_text())
check(output_text():find(expected("NoteE run · 成功", "NoteE run · ok"), 1, true) ~= nil, "run header present: " .. output_text())
check(output_text():find(expected("1 个代码块", "1 block"), 1, true) ~= nil, "singular block label: " .. output_text())
local outbuf = find_output()
check(outbuf ~= nil and #vim.fn.win_findbuf(outbuf) > 0, "output window opened")
check(vim.api.nvim_get_current_buf() == note_buf, "focus returned to the note buffer")

vim.cmd("NoteeCheck")
ok = wait_for(function()
  return output_text():find(expected("NoteE check · 成功", "NoteE check · ok"), 1, true) ~= nil
end)
check(ok, "NoteeCheck ran; output: " .. output_text())
check(output_text():find(expected("（无输出）", "(no output)"), 1, true), "localized empty output")

vim.cmd("NoteeClear")
ok = wait_for(function()
  return find_output() == nil
end)
check(ok, "NoteeClear cleared the output buffer")

local bad = root .. "/bad.md"
vim.fn.writefile({
  "# Bad",
  "@py",
  'print("x")',
  "if True",
  'print("y")',
  "@end",
  "",
}, bad)
vim.cmd("edit " .. vim.fn.fnameescape(bad))
ok = wait_for(function()
  return vim.api.nvim_buf_get_name(0) == bad
end)
check(ok, "opened bad.md")
check(vim.b[vim.api.nvim_get_current_buf()].notee_attached == true, "bad.md attached")

vim.cmd("NoteeRun")
ok = wait_for(function()
  return output_text():find("SyntaxError", 1, true) ~= nil and #vim.fn.getqflist() > 0
end)
check(ok, "syntax error shown in output and quickfix; output: " .. output_text())
local qf = vim.fn.getqflist({ title = 1, items = 1 })
check(qf.title and qf.title:find("NoteE", 1, true) ~= nil, "quickfix title is NoteE")
check(#qf.items >= 1 and qf.items[1].lnum == 4, "quickfix points at line 4")
if #qf.items == 1 then
  check(output_text():find(expected("-- quickfix: 1 个错误", "-- quickfix: 1 error"), 1, true) ~= nil, "singular quickfix label: " .. output_text())
end
check(
  qf.items[1].bufnr and vim.api.nvim_buf_get_name(qf.items[1].bufnr) == bad,
  "quickfix entry points at bad.md"
)
check(output_text():find(expected("NoteE run · 失败", "NoteE run · FAILED"), 1, true) ~= nil, "failure header present")
check(vim.api.nvim_get_current_win() == note_win, "focus still on original note window")
-- Output panel colors the header and section/diagnostic lines.
local out_ns = vim.api.nvim_get_namespaces()["notee_output"]
local failed_buf = find_output()
local out_marks = failed_buf
    and out_ns
    and vim.api.nvim_buf_is_valid(failed_buf)
    and vim.api.nvim_buf_get_extmarks(failed_buf, out_ns, 0, -1, { details = true })
    or {}
local out_hls = {}
for _, m in ipairs(out_marks) do
  out_hls[m[4].hl_group] = true
end
check(out_hls["NoteeOutputErr"] == true, "failed output header uses NoteeOutputErr")
check(out_hls["NoteeHeading"] == true, "output section labels use NoteeHeading")
check(out_hls["NoteeErr"] == true, "output error line uses NoteeErr")

vim.fn.delete(root, "rf")

if #failures > 0 then
  io.stderr:write(("%d failure(s)\n"):format(#failures))
  os.exit(1)
end
print("Notee nvim run/check/clear headless tests passed")
