-- Headless tests for the Notee nvim plugin (no user config required).
-- Run from the repo root:
--   nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/headless.lua

local failures = {}
local function check(cond, msg)
    if not cond then
        table.insert(failures, msg)
        io.stderr:write("FAIL: " .. msg .. "\n")
    end
end

local root = vim.fn.tempname()
vim.fn.mkdir(root, "p")
vim.fn.writefile({}, root .. "/.notee")

-- -u NONE disables filetype detection; the real config has it enabled.
vim.cmd("filetype plugin indent on")

local function write(rel, lines)
    local path = root .. "/" .. rel
    vim.fn.mkdir(vim.fs.dirname(path), "p")
    vim.fn.writefile(lines, path)
    return path
end

local alpha = write("alpha.md", {
    "# Alpha",
    "line2",
    "",
    "link to [[Beta]] and [[missing]] and [[#Alpha Heading]]",
    "title link [[Beta Note]]",
    "## Alpha Heading",
    "",
})
local beta = write("beta.md", {
    "# Beta Note",
    "## Beta Heading",
    "beta body",
    "",
})
local delta = write("delta.md", {
    "# Delta",
    "see [[Beta]]",
    "and [[Beta#Beta Heading]]",
    "",
})
write("dup1.md", { "# Same Title", "" })
write("dup2.md", { "# Same Title", "" })
local dup = write("dup.md", { "# Dup", "[[Same Title]]", "" })

require("notee").setup()
local links = require("notee.links")

local function current_buf()
    return vim.api.nvim_get_current_buf()
end

local function set_cursor_on(text, row)
    local line = vim.api.nvim_buf_get_lines(current_buf(), row - 1, row, false)[1]
    assert(line, "missing line " .. row)
    local s = line:find(text, 1, true)
    assert(s, "text not found on line " .. row .. ": " .. text)
    vim.api.nvim_win_set_cursor(0, { row, s - 1 })
end

vim.cmd("edit " .. vim.fn.fnameescape(alpha))
local buf = current_buf()
check(vim.b[buf].notee_attached == true, "alpha buffer attached")
check(
    vim.b[buf].notee_root == vim.fs.normalize(root),
    "vault root detected: " .. tostring(vim.b[buf].notee_root) .. " vs " .. vim.fs.normalize(root)
)

set_cursor_on("[[Beta]]", 4)
local info = links.link_at_cursor(buf)
check(info and info.link.target == "Beta", "beta link target parsed")
check(info and info.resolved.status == "ok", "beta link resolved")
check(info and info.resolved.entry and info.resolved.entry.stem == "beta", "beta resolved by stem")

set_cursor_on("[[missing]]", 4)
info = links.link_at_cursor(buf)
check(info and info.link.target == "missing", "missing link target parsed")
check(info and info.resolved.status == "broken", "missing link is broken")

set_cursor_on("[[#Alpha Heading]]", 4)
info = links.link_at_cursor(buf)
check(info and info.link.target == "" and info.link.anchor == "Alpha Heading", "local heading parsed")
check(info and info.resolved.status == "ok" and info.resolved.heading_line == 6, "local heading resolved")

set_cursor_on("[[Beta Note]]", 5)
info = links.link_at_cursor(buf)
check(info and info.resolved.status == "ok" and info.resolved.entry.stem == "beta", "title fallback resolved")

local ns = vim.api.nvim_get_namespaces()["notee_links"]
check(ns ~= nil, "notee_links namespace exists")
local marks = ns and vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, { details = true }) or {}
check(#marks == 4, "expected 4 link extmarks, got " .. #marks)

local line_links = links.line_links(buf, 3)
check(#line_links == 3, "line_links finds the 3 links on alpha line 4")
check(line_links[1].resolved.status == "ok", "line_links resolves Beta")
local fake_diags = {
  {
    message = "Link to non-existent heading 'Alpha Heading' in document 'alpha '",
    range = { start = { line = 3, character = 0 }, ["end"] = { line = 3, character = 10 } },
  },
  {
    message = "Link to non-existent document 'missing'",
    range = { start = { line = 3, character = 0 }, ["end"] = { line = 3, character = 10 } },
  },
}
local kept = links.filter_marksman_diagnostics(buf, fake_diags)
check(#kept == 1 and kept[1].message:find("'missing'", 1, true) ~= nil, "marksman filter drops resolved link diagnostics only")

set_cursor_on("[[Beta]]", 4)
links.update_hover(buf)
check(
    type(vim.b[buf].notee_hover) == "string" and vim.b[buf].notee_hover:find("Beta Note", 1, true),
    "hover shows target title: " .. tostring(vim.b[buf].notee_hover)
)

check(links.preview_at_cursor(buf) == true, "preview_at_cursor returns true")
local preview_win = nil
for _, win in ipairs(vim.api.nvim_list_wins()) do
    if vim.api.nvim_win_get_config(win).relative ~= "" then
        preview_win = win
    end
end
check(preview_win ~= nil, "preview floating window opened")
links.close_floats()

check(links.jump_at_cursor(buf) == true, "jump_at_cursor returns true")
check(
    vim.fn.fnamemodify(vim.api.nvim_buf_get_name(0), ":t") == "beta.md",
    "jump opens beta.md, got " .. vim.api.nvim_buf_get_name(0)
)

vim.cmd("edit " .. vim.fn.fnameescape(alpha))
buf = current_buf()
set_cursor_on("[[missing]]", 4)
check(links.create_from_cursor(buf) == true, "create_from_cursor returns true")
check(vim.uv.fs_stat(root .. "/missing.md") ~= nil, "new note file missing.md created")
check(
    vim.api.nvim_buf_get_name(0):match("missing%.md$") ~= nil,
    "jumped to the newly created note"
)

vim.cmd("edit " .. vim.fn.fnameescape(dup))
buf = current_buf()
set_cursor_on("[[Same Title]]", 2)
info = links.link_at_cursor(buf)
check(info and info.resolved.status == "ambiguous", "duplicate title is ambiguous")

links.invalidate()
vim.cmd("edit " .. vim.fn.fnameescape(beta))
buf = current_buf()
links.toggle_backlinks(buf)
local float_lines = nil
for _, win in ipairs(vim.api.nvim_list_wins()) do
    if vim.api.nvim_win_get_config(win).relative ~= "" then
        float_lines = vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(win), 0, -1, false)
    end
end
check(float_lines ~= nil, "backlinks floating window opened")
local joined = table.concat(float_lines or {}, "\n")
check(joined:find("alpha.md", 1, true) ~= nil, "backlinks include alpha.md: " .. joined)
check(joined:find("delta.md", 1, true) ~= nil, "backlinks include delta.md: " .. joined)
local bl_win = nil
for _, win in ipairs(vim.api.nvim_list_wins()) do
    if vim.api.nvim_win_get_config(win).relative ~= "" then
        bl_win = win
    end
end
check(bl_win ~= nil, "backlinks window found")
if bl_win then
    vim.api.nvim_set_current_win(bl_win)
    vim.api.nvim_win_set_cursor(bl_win, { 1, 0 })
    vim.api.nvim_feedkeys(
        vim.api.nvim_replace_termcodes("<CR>", true, false, true),
        "mx",
        false
    )
    local jumped = vim.wait(1500, function()
        return vim.api.nvim_buf_get_name(0):match("alpha%.md$") ~= nil
    end, 20)
    check(jumped, "Enter on a backlink jumps to its source note")
    check(
        vim.api.nvim_buf_get_name(0):match("alpha%.md$") ~= nil
        and vim.api.nvim_win_get_cursor(0)[1] == 4,
        "backlink jump lands on alpha.md line 4"
    )
end

-- delta.md link by filename and to a heading
links.invalidate()
vim.cmd("edit " .. vim.fn.fnameescape(delta))
buf = current_buf()
check(vim.b[buf].notee_attached == true, "delta buffer attached")
set_cursor_on("[[Beta#Beta Heading]]", 3)
check(links.jump_at_cursor(buf) == true, "heading link jump returns true")
check(
    vim.fn.fnamemodify(vim.api.nvim_buf_get_name(0), ":t") == "beta.md",
    "heading link opens beta.md"
)
check(vim.api.nvim_win_get_cursor(0)[1] == 2, "heading link jumps to heading line 2")

vim.fn.delete(root, "rf")

if #failures > 0 then
    io.stderr:write(("%d failure(s)\n"):format(#failures))
    os.exit(1)
end
print("Notee nvim headless tests passed")
