-- Headless tests for NoteE wikilink completion (no user config required).
-- Run from the repo root:
--   nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/complete_headless.lua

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

local root = vim.fn.tempname()
vim.fn.mkdir(root, "p")
vim.fn.writefile({}, root .. "/.notee")
vim.cmd("filetype plugin indent on")

local function write(rel, lines)
  local path = root .. "/" .. rel
  vim.fn.mkdir(vim.fs.dirname(path), "p")
  vim.fn.writefile(lines, path)
  return path
end

write("alpha.md", {
  "# Alpha",
  "## Alpha Heading",
  "## 二级 标题",
  "",
})
write("beta.md", {
  "# Beta Note",
  "## Beta Heading",
  "## 带 空格 的标题",
  "",
})
write("d1/dup.md", { "# Dup One", "" })
write("d2/dup.md", { "# Dup Two", "" })
write("code.md", {
  "# Code",
  "```markdown",
  "## Fake Fence Heading",
  "```",
  "@py",
  "# Fake Py Heading",
  "@end",
  "## Real Heading",
  "",
})

require("notee").setup()
local complete = require("notee.complete")
local integration = require("notee.integration")

-- Blink integration is opt-in by default; absent blink degrades quietly.
check(require("notee").config.complete_keymaps == false, "complete_keymaps defaults to false")
check(require("notee").config.complete_auto_show == false, "complete_auto_show defaults to false")
local blink_adapter = require("notee.adapters.blink")
check(blink_adapter.available() == false, "blink adapter reports unavailable without blink.cmp")
check(blink_adapter.visible() == false, "blink adapter visible() is false without blink.cmp")
check(blink_adapter.show({ "notee" }) == false, "blink adapter show() degrades without blink.cmp")

local function open(path)
  vim.cmd("edit " .. vim.fn.fnameescape(path))
  return vim.api.nvim_get_current_buf()
end

local function set_lines(lines)
  vim.api.nvim_buf_set_lines(0, 0, -1, false, lines)
end

local function apply(item)
  local edits = {}
  if item.additionalTextEdits then
    vim.list_extend(edits, vim.deepcopy(item.additionalTextEdits))
  end
  table.insert(edits, vim.deepcopy(item.textEdit))
  vim.lsp.util.apply_text_edits(edits, vim.api.nvim_get_current_buf(), "utf-8")
  return vim.api.nvim_buf_get_lines(0, 0, 1, false)[1]
end

local function find(items, label)
  for _, item in ipairs(items) do
    if item.label == label then
      return item
    end
  end
  return nil
end

local alpha = open(root .. "/alpha.md")
local buf = vim.api.nvim_get_current_buf()
check(buf == alpha and vim.b[buf].notee_attached == true, "alpha attached")

-- [[be + <Tab> -> [[beta]] (cursor should stay before closing brackets)
set_lines({ "[[be" })
vim.api.nvim_win_set_cursor(0, { 1, 4 })
local ctx = complete.context(buf, 1, 4)
check(ctx ~= nil and ctx.kind == "file", "detects open file link")
check(integration.complete(buf, 1, 4) == "link", "integration.complete reports link context")
check(ctx and ctx.prefix == "be", "file prefix is 'be'")
check(ctx and ctx.start_col == 2 and ctx.end_col == 4, "file replace range is [2, 4)")
check(ctx and ctx.add_closing == true, "closing ]] is appended")
local items = complete.items(buf, 1, 4)
local beta = find(items, "beta")
check(beta ~= nil, "suggests beta by filename")
check(find(items, "alpha") == nil, "does not suggest the current note")
check(find(items, "dup") ~= nil, "suggests duplicate filename")
local dups = {}
for _, item in ipairs(items) do
  if item.label == "dup" then
    table.insert(dups, item)
  end
end
check(#dups == 2, "both duplicates are offered")
check(
  dups[1] and dups[1].labelDetails and dups[1].labelDetails.description == "d1",
  "duplicate shows its folder"
)
if beta then
  check(beta.data and beta.data.notee_auto_close == 2, "beta item moves cursor before ]]")
  check(apply(beta) == "[[beta]]", "accepting beta inserts filename and ]]")
end

-- Existing closing brackets: no extra ]] inserted
set_lines({ "[[be]]" })
vim.api.nvim_win_set_cursor(0, { 1, 4 })
items = complete.items(buf, 1, 4)
beta = find(items, "beta")
check(
  beta ~= nil and not (beta.data and beta.data.notee_auto_close),
  "no auto-close when ]] exists"
)
if beta then
  check(apply(beta) == "[[beta]]", "accepting inside [[be]] keeps existing ]]")
end

-- Existing anchor: filename completion replaces only the filename part
set_lines({ "[[be#Beta Heading]]" })
vim.api.nvim_win_set_cursor(0, { 1, 4 })
items = complete.items(buf, 1, 4)
beta = find(items, "beta")
check(beta ~= nil, "suggests file before existing #anchor")
if beta then
  check(apply(beta) == "[[beta#Beta Heading]]", "keeps existing #anchor")
end

-- [[beta# -> headings of beta.md
set_lines({ "[[beta#" })
vim.api.nvim_win_set_cursor(0, { 1, 7 })
ctx = complete.context(buf, 1, 7)
check(ctx ~= nil and ctx.kind == "heading" and ctx.target == "beta", "detects heading link")
items = complete.items(buf, 1, 7)
check(find(items, "Beta Heading") ~= nil, "suggests beta heading")
check(find(items, "带 空格 的标题") ~= nil, "suggests heading with spaces/CJK")
local heading = find(items, "Beta Heading")
if heading then
  check(apply(heading) == "[[beta#Beta Heading]]", "accepting heading closes the link")
end

-- Whitespace around # is normalized when accepting a heading
set_lines({ "[[beta #" })
vim.api.nvim_win_set_cursor(0, { 1, 8 })
ctx = complete.context(buf, 1, 8)
check(ctx and ctx.kind == "heading" and ctx.target == "beta", "space before # still finds target")
items = complete.items(buf, 1, 8)
heading = find(items, "Beta Heading")
check(heading ~= nil, "suggests headings with space before #")
if heading then
  check(apply(heading) == "[[beta#Beta Heading]]", "accepting removes the space before #")
end

set_lines({ "[[beta #Beta Heading]]" })
vim.api.nvim_win_set_cursor(0, { 1, 10 })
items = complete.items(buf, 1, 10)
heading = find(items, "带 空格 的标题")
if heading then
  check(
    apply(heading) == "[[beta#带 空格 的标题]]",
    "re-accepting heading normalizes existing spaced link"
  )
end

-- Existing heading range is replaced
set_lines({ "[[beta#Old Heading]]" })
vim.api.nvim_win_set_cursor(0, { 1, 8 })
items = complete.items(buf, 1, 8)
heading = find(items, "Beta Heading")
check(heading ~= nil, "suggests headings while editing existing anchor")
if heading then
  check(
    apply(heading) == "[[beta#Beta Heading]]",
    "accepting replaces the whole old anchor"
  )
end

-- [[# -> headings of the current note
set_lines({ "[[#", "## Alpha Heading", "## 二级 标题" })
vim.api.nvim_win_set_cursor(0, { 1, 3 })
ctx = complete.context(buf, 1, 3)
check(ctx and ctx.kind == "heading" and ctx.target == "", "local heading link target is empty")
items = complete.items(buf, 1, 3)
check(find(items, "Alpha Heading") ~= nil, "suggests current-note heading")
check(find(items, "二级 标题") ~= nil, "suggests CJK heading")

-- Headings inside fenced code and @py blocks are not offered by completion.
set_lines({ "[[code#" })
vim.api.nvim_win_set_cursor(0, { 1, 7 })
items = complete.items(buf, 1, 7)
check(find(items, "Real Heading") ~= nil, "suggests real heading outside code")
check(find(items, "Fake Fence Heading") == nil, "ignores fenced heading")
check(find(items, "Fake Py Heading") == nil, "ignores @py heading")

-- Inside alias part: no completion
set_lines({ "[[beta|显示" })
vim.api.nvim_win_set_cursor(0, { 1, 9 })
check(complete.context(buf, 1, 9) == nil, "no completion inside alias part")

-- Outside a link: no completion
set_lines({ "plain text" })
vim.api.nvim_win_set_cursor(0, { 1, 5 })
check(complete.context(buf, 1, 5) == nil, "no context outside [[...")
check(complete.active(buf) == false, "active() is false outside links")
check(integration.complete(buf, 1, 5) == nil, "integration.complete is nil outside NoteE contexts")
check(
  type(integration.markdown_handlers().markdown.parse) == "function",
  "integration.markdown_handlers exposes markdown.parse"
)

-- Without blink.cmp, insert-mode keymaps must not shadow the user's keys.
complete.apply_keymaps(buf)
local has_tab = false
for _, map in ipairs(vim.api.nvim_buf_get_keymap(buf, "i")) do
  if map.lhs == "<Tab>" then
    has_tab = true
  end
end
check(not has_tab, "insert keymaps are skipped when blink.cmp is unavailable")

-- Blink source adapter
set_lines({ "[[be" })
vim.api.nvim_win_set_cursor(0, { 1, 4 })
check(complete.active(buf) == true, "active() is true inside link")
local blink_source = require("notee.complete.blink").new({})
check(blink_source:enabled() == true, "blink source enabled inside link")
local triggers = blink_source:get_trigger_characters()
check(vim.tbl_contains(triggers, "[") and vim.tbl_contains(triggers, "#"), "trigger chars")
local got = nil
blink_source:get_completions({ bufnr = buf, cursor = { 1, 4 } }, function(resp)
  got = resp
end)
check(got ~= nil and find(got.items, "beta") ~= nil, "blink adapter returns items")
check(got and got.is_incomplete_forward == false, "blink adapter caches the full list")

vim.fn.delete(root, "rf")

if #failures > 0 then
  io.stderr:write(("%d failure(s)\n"):format(#failures))
  os.exit(1)
end
print("Notee completion headless tests passed")
