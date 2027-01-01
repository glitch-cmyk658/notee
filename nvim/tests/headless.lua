-- Headless tests for the Notee nvim plugin (no user config required).
-- Run from the repo root:
--   nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/headless.lua

local expected = dofile("nvim/tests/language_fixture.lua")
local failures = {}
local function check(cond, msg)
    if not cond then
        table.insert(failures, msg)
        io.stderr:write("FAIL: " .. msg .. "\n")
    end
end

-- Prefer the workspace debug binary (tests run from the repo root) over any
-- older `notee` installed on PATH.
local repo_debug = vim.fn.getcwd() .. "/target/debug"
if vim.uv.fs_stat(repo_debug .. "/notee") then
    vim.env.PATH = repo_debug .. ":" .. (vim.env.PATH or "")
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

-- Keymaps are re-applied after scheduled LSP attach callbacks, not polled on
-- every CursorMoved.
local function buf_map_desc(bufnr, lhs)
    for _, map in ipairs(vim.api.nvim_buf_get_keymap(bufnr, "n")) do
        if map.lhs == lhs then
            return map.desc
        end
    end
    return nil
end
check(buf_map_desc(buf, "<CR>") == expected("NoteE: 打开链接", "NoteE: Open link"), "NoteE K mapping installed at attach")
vim.keymap.set("n", "<CR>", function() end, { buffer = buf, desc = "foreign mapping" })
vim.api.nvim_exec_autocmds("CursorMoved", { buffer = buf })
check(
    buf_map_desc(buf, "<CR>") == "foreign mapping",
    "CursorMoved no longer re-applies NoteE keymaps"
)
local fake_lsp_group = vim.api.nvim_create_augroup("NoteeTestLsp", { clear = true })
vim.api.nvim_create_autocmd("LspAttach", {
    group = fake_lsp_group,
    callback = function(args)
        vim.schedule(function()
            vim.keymap.set("n", "<CR>", function() end, { buffer = args.buf, desc = "fake lsp hover" })
        end)
    end,
})
vim.api.nvim_exec_autocmds("LspAttach", { buffer = buf })
local restored = vim.wait(1000, function()
    return buf_map_desc(buf, "<CR>") == expected("NoteE: 打开链接", "NoteE: Open link")
end, 10)
check(
    restored,
    "scheduled LSP keymaps are re-applied after LspAttach: " .. tostring(buf_map_desc(buf, "<CR>"))
)
vim.api.nvim_del_augroup_by_name("NoteeTestLsp")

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

-- marksman adapter: optional, idempotent, only patches marksman clients.
local marksman = require("notee.adapters.marksman")
local filtered_seen
local marksman_client = {
    name = "marksman",
    handlers = {
        ["textDocument/publishDiagnostics"] = function(_, result)
            filtered_seen = result.diagnostics
        end,
    },
}
check(marksman.install(marksman_client) == true, "marksman adapter installs a handler")
check(marksman.install(marksman_client) == false, "marksman adapter install is idempotent")
marksman_client.handlers["textDocument/publishDiagnostics"](nil, {
    uri = vim.uri_from_bufnr(buf),
    diagnostics = fake_diags,
}, {}, nil)
check(
    filtered_seen ~= nil
        and #filtered_seen == 1
        and filtered_seen[1].message:find("'missing'", 1, true) ~= nil,
    "marksman adapter filters diagnostics through the wrapped handler"
)
check(marksman.install({ name = "pyright" }) == false, "marksman adapter ignores other clients")

set_cursor_on("[[Beta]]", 4)
check(links.jump_at_cursor(buf) == true, "jump_at_cursor returns true")
check(
    vim.fn.fnamemodify(vim.api.nvim_buf_get_name(0), ":t") == "beta.md",
    "jump opens beta.md, got " .. vim.api.nvim_buf_get_name(0)
)

vim.cmd("edit " .. vim.fn.fnameescape(alpha))
buf = current_buf()
set_cursor_on("[[missing]]", 4)
-- A second editor can finish creating the file while the picker is open.
vim.ui.select = function(items, _, on_choice)
    vim.fn.writefile({ "# Other editor" }, root .. "/missing.md")
    on_choice(items[1], 1)
end
check(links.create_from_cursor(buf) == true, "concurrent creation handled")
check(vim.fn.readfile(root .. "/missing.md")[1] == "# Other editor", "preserve concurrent note")
check(current_buf() == buf, "do not jump after failed creation")
vim.fn.delete(root .. "/missing.md")
links.invalidate()
local select_calls = {}
vim.ui.select = function(items, opts, on_choice)
    table.insert(select_calls, { items = items, prompt = opts and opts.prompt })
    check(items[1] == expected("（不归类，放未收纳）", "(Leave in Inbox)"), "localized Inbox choice")
    check(items[#items] == expected("＋ 新建合集…", "+ New collection…"), "localized new collection choice")
    check(
        opts and opts.prompt and opts.prompt:find(expected("选择合集", "Choose a collection"), 1, true) ~= nil,
        "localized collection prompt: " .. tostring(opts and opts.prompt)
    )
    on_choice(items[1], 1)
end
check(links.create_from_cursor(buf) == true, "create_from_cursor returns true")
check(vim.uv.fs_stat(root .. "/missing.md") ~= nil, "new note file missing.md created")
check(
    vim.fn.readfile(root .. "/missing.md")[1] == "# missing",
    "unfiled note starts with title"
)
check(
    vim.api.nvim_buf_get_name(0):match("missing%.md$") ~= nil,
    "jumped to the newly created note"
)
check(#select_calls == 1, "collection picker was shown")

-- Creating a note with a collection writes @property before the title.
vim.cmd("edit " .. vim.fn.fnameescape(alpha))
buf = current_buf()
vim.fn.writefile({ '@property collection="学习"', "# Study", "" }, root .. "/study.md")
vim.fn.writefile({ "# Alpha2", "[[grouped]]", "" }, root .. "/alpha2.md")
links.invalidate()
vim.cmd("edit " .. vim.fn.fnameescape(root .. "/alpha2.md"))
buf = current_buf()
set_cursor_on("[[grouped]]", 2)
vim.ui.select = function(items, opts, on_choice)
    on_choice("学习", 2) -- items[1] 不归类, items[2] 已有合集 "学习"
end
check(links.create_from_cursor(buf) == true, "create_with_collection returns true")
local grouped_lines = vim.fn.readfile(root .. "/grouped.md")
check(
    grouped_lines[1] == '@property collection="学习"',
    "collection property written: " .. tostring(grouped_lines[1])
)
check(grouped_lines[3] == "# grouped", "title line follows property")
check(vim.api.nvim_win_get_cursor(0)[1] == 3, "jumped to the title line after property")

-- A brand-new collection can be typed in.
vim.cmd("edit " .. vim.fn.fnameescape(alpha))
buf = current_buf()
vim.fn.writefile({ "# Alpha3", "[[fresh]]", "" }, root .. "/alpha3.md")
links.invalidate()
vim.cmd("edit " .. vim.fn.fnameescape(root .. "/alpha3.md"))
buf = current_buf()
set_cursor_on("[[fresh]]", 2)
vim.ui.select = function(items, opts, on_choice)
    on_choice(items[#items], #items)
end
vim.ui.input = function(opts, on_confirm)
    on_confirm("新合集")
end
check(links.create_from_cursor(buf) == true, "create_with_new_collection returns true")
check(
    vim.fn.readfile(root .. "/fresh.md")[1] == '@property collection="新合集"',
    "new collection property written"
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
    local bl_buf = vim.api.nvim_win_get_buf(bl_win)
    local float_ns = vim.api.nvim_get_namespaces()["notee_float"]
    local bl_marks = float_ns
        and vim.api.nvim_buf_get_extmarks(bl_buf, float_ns, 0, -1, { details = true })
        or {}
    local bl_hls = {}
    for _, m in ipairs(bl_marks) do
        bl_hls[m[4].hl_group] = true
    end
    check(float_ns ~= nil, "notee_float namespace exists")
    check(bl_hls["NoteePath"] == true, "backlinks highlight paths")
    check(bl_hls["NoteeLine"] == true, "backlinks highlight line numbers")
    check(bl_hls["NoteeHint"] == true, "backlinks highlight footer hint")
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

-- Vault-wide link stats, grouped by collection.
local root2 = vim.fn.tempname()
vim.fn.mkdir(root2, "p")
vim.fn.writefile({}, root2 .. "/.notee")
vim.fn.writefile({
    '@property collection="学习"',
    "# A",
    "## A Heading",
    "[[b]] [[nope]] [[#A Heading]]",
    "```markdown",
    "[[b]]",
    "# Fake Fence Heading",
    "```",
    "@py",
    "# Fake Py Heading",
    "[[b]]",
    "@end",
    "",
}, root2 .. "/a.md")
vim.fn.writefile({
    "# B",
    "## B Heading",
    "[[a#Nope]] and [[a]]",
    "",
}, root2 .. "/b.md")
vim.fn.writefile({ "# C", "orphan", "" }, root2 .. "/c.md")
vim.fn.writefile({ "@notify old", "# Broken", "" }, root2 .. "/broken.md")
links.invalidate()
local stats = links.link_stats(root2)
check(stats.notes == 3, "stats notes: " .. tostring(stats.notes))
check(stats.links == 5, "stats links: " .. tostring(stats.links))
check(stats.resolved == 4, "stats resolved: " .. tostring(stats.resolved))
check(stats.broken == 1, "stats broken: " .. tostring(stats.broken))
check(stats.missing_heading == 1, "stats missing heading: " .. tostring(stats.missing_heading))
check(stats.ambiguous == 0, "stats ambiguous: " .. tostring(stats.ambiguous))
check(stats.orphans == 1, "stats orphans: " .. tostring(stats.orphans))
check(#stats.collections == 2, "stats collections count: " .. tostring(#stats.collections))
check(stats.collections[1].name == "学习", "named collection sorts first")
check(stats.collections[1].notes == 1 and stats.collections[1].links == 3, "学习 stats")
check(stats.collections[2].name == "", "unfiled collection sorts last")
check(stats.collections[2].notes == 2 and stats.collections[2].links == 2, "未收纳 stats")
check(#stats.broken_links == 1, "broken link entries")
check(type(stats.warnings) == "table" and #stats.warnings == 1, "stats warnings: " .. tostring(stats.warnings and #stats.warnings))
check(
    stats.warnings and stats.warnings[1]:find("broken.md", 1, true) ~= nil,
    "stats warnings mention skipped note: " .. tostring(stats.warnings and stats.warnings[1])
)

vim.cmd("edit " .. vim.fn.fnameescape(root2 .. "/a.md"))
buf = current_buf()
check(links.open_stats(buf) == true, "open_stats returns true")
local stats_lines = nil
local stats_win = nil
for _, win in ipairs(vim.api.nvim_list_wins()) do
    if vim.api.nvim_win_get_config(win).relative ~= "" then
        stats_win = win
        stats_lines = vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(win), 0, -1, false)
    end
end
local stats_text = table.concat(stats_lines or {}, "\n")
check(stats_text:find(expected("笔记 3", "Notes 3"), 1, true) ~= nil, "stats float shows totals: " .. stats_text)
check(stats_text:find("学习", 1, true) ~= nil, "stats float shows collection")
check(stats_text:find("a.md:4", 1, true) ~= nil, "stats float lists broken link source")
check(stats_text:find(expected("解析警告", "Parse warnings"), 1, true) ~= nil, "stats float shows warnings section: " .. stats_text)
check(stats_text:find("broken.md", 1, true) ~= nil, "stats float lists skipped note: " .. stats_text)
if stats_win then
    check(vim.wo[stats_win].wrap, "long translated statistics wrap inside the float")
    local float_ns = vim.api.nvim_get_namespaces()["notee_float"]
    local stats_marks = float_ns
        and vim.api.nvim_buf_get_extmarks(
            vim.api.nvim_win_get_buf(stats_win),
            float_ns,
            0,
            -1,
            { details = true }
        )
        or {}
    local stats_hls = {}
    for _, m in ipairs(stats_marks) do
        stats_hls[m[4].hl_group] = true
    end
    check(stats_hls["NoteeHeading"] == true, "stats highlight section headings")
    check(stats_hls["NoteeCollection"] == true, "stats highlight collection names")
    check(stats_hls["NoteeLinkBroken"] == true, "stats highlight broken links")
    check(stats_hls["NoteeWarning"] == true, "stats highlight parse warnings")
    check(stats_hls["NoteeHint"] == true, "stats highlight footer hint")
end
vim.fn.delete(root2, "rf")

-- Full-text search picker (`:NoteeSearch`): uses the Rust CLI for the current vault.
local search = require("notee.search")
write("meta.md", {
    '@property collection="检索合集"',
    "# Zeta",
    "",
})

-- Drop the link-stats float left open above so window focus starts on a note.
for _, win in ipairs(vim.api.nvim_list_wins()) do
    if vim.api.nvim_win_get_config(win).relative ~= "" then
        pcall(vim.api.nvim_win_close, win, true)
    end
end

local function find_float()
    for _, win in ipairs(vim.api.nvim_list_wins()) do
        if
            vim.api.nvim_win_get_config(win).relative ~= ""
            and vim.bo[vim.api.nvim_win_get_buf(win)].filetype == "notee-search"
        then
            return win
        end
    end
end

local function float_text(win)
    return table.concat(vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(win), 0, -1, false), "\n")
end

vim.cmd("edit " .. vim.fn.fnameescape(alpha))
buf = current_buf()
check(search.open(buf, { "Beta" }) == true, "search.open returns true")
local s_win = find_float()
check(s_win ~= nil, "search float opened")
local s_text = s_win and float_text(s_win) or ""
check(s_text:find("alpha.md:4", 1, true) ~= nil, "search lists alpha match: " .. s_text)
check(s_text:find("beta.md:1", 1, true) ~= nil, "search lists beta match")
check(s_text:find("delta.md:2", 1, true) ~= nil, "search lists delta match")
check(s_text:find("j/k", 1, true) ~= nil, "search float shows footer hint")
if s_win then
    local float_ns = vim.api.nvim_get_namespaces()["notee_float"]
    local s_marks = float_ns
        and vim.api.nvim_buf_get_extmarks(
            vim.api.nvim_win_get_buf(s_win),
            float_ns,
            0,
            -1,
            { details = true }
        )
        or {}
    local s_hls = {}
    for _, m in ipairs(s_marks) do
        s_hls[m[4].hl_group] = true
    end
    check(s_hls["NoteePath"] == true, "search highlight paths")
    check(s_hls["NoteeLine"] == true, "search highlight line numbers")
    check(s_hls["NoteeMatch"] == true, "search highlight matched words")
    check(s_hls["NoteeHint"] == true, "search highlight footer hint")
end
local qf = vim.fn.getqflist({ title = 1, items = 1 })
check(
    type(qf.title) == "string" and qf.title == expected("NoteE: 搜索 Beta", "NoteE: search Beta"),
    "search sets quickfix title: " .. tostring(qf.title)
)
local qf_items = qf.items or {}
check(#qf_items == 7, "search quickfix has seven match lines, got " .. #qf_items)
if qf_items[1] then
    check(
        vim.fn.fnamemodify(vim.fn.bufname(qf_items[1].bufnr), ":t") == "beta.md"
            and qf_items[1].lnum == 1,
        "quickfix first entry is beta.md line 1 (most matches first)"
    )
end
-- Enter on the alpha.md:4 row jumps there and closes the float.
if s_win then
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_win_set_cursor(s_win, { 4, 0 })
    vim.api.nvim_feedkeys(
        vim.api.nvim_replace_termcodes("<CR>", true, false, true),
        "mx",
        false
    )
    local jumped = vim.wait(1500, function()
        return vim.api.nvim_buf_get_name(0):match("alpha%.md$") ~= nil and find_float() == nil
    end, 20)
    check(jumped, "Enter on a search result jumps and closes the float")
    check(vim.api.nvim_win_get_cursor(0)[1] == 4, "search jump lands on alpha.md line 4")
end

-- Metadata-only hits (collection/title/filename) still produce a row.
check(search.open(buf, { "meta" }) == true, "search meta-only returns true")
s_win = find_float()
s_text = s_win and float_text(s_win) or ""
check(
    s_text:find(expected("meta.md  (匹配标题/文件名)", "meta.md  (title or filename match)"), 1, true) ~= nil,
    "meta-only search row: " .. s_text
)
if s_win then
    local float_ns = vim.api.nvim_get_namespaces()["notee_float"]
    local meta_marks = vim.api.nvim_buf_get_extmarks(
        vim.api.nvim_win_get_buf(s_win),
        float_ns,
        0,
        -1,
        { details = true }
    )
    local has_meta = false
    for _, m in ipairs(meta_marks) do
        if m[4].hl_group == "NoteeMeta" then
            has_meta = true
        end
    end
    check(has_meta, "meta-only search row is dimmed")
end
qf = vim.fn.getqflist({ title = 1, items = 1 })
check(#(qf.items or {}) == 1, "meta-only search sets one quickfix entry")
if s_win then
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("q", true, false, true), "mx", false)
end

-- --regex and --collection flags are forwarded to notee search.
check(search.open(buf, { "--regex", "^beta body$" }) == true, "search --regex returns true")
s_win = find_float()
s_text = s_win and float_text(s_win) or ""
check(
    s_text:find("beta.md:3", 1, true) ~= nil and s_text:find("alpha.md", 1, true) == nil,
    "regex search only lists the matching line: " .. s_text
)
check(search.open(buf, { "--collection", "检索合集", "Zeta" }) == true, "search --collection returns true")
s_win = find_float()
s_text = s_win and float_text(s_win) or ""
check(
    s_text:find("meta.md:2", 1, true) ~= nil and s_text:find("alpha.md", 1, true) == nil,
    "collection filter limits results: " .. s_text
)
check(search.open(buf, { "--bogus", "x" }) == false, "unknown search flag is rejected")

-- Without a query, :NoteeSearch prompts; cancelling does nothing.
s_win = find_float()
if s_win then
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("q", true, false, true), "mx", false)
end
local asked_prompt = nil
local original_input = vim.ui.input
vim.ui.input = function(opts, cb)
    asked_prompt = opts.prompt
    cb("Beta")
end
check(search.open(buf, {}) == true, "search prompt path returns true")
vim.ui.input = original_input
check(asked_prompt and asked_prompt:find(expected("搜索", "search"), 1, true) ~= nil, "search prompt text shown")
s_win = find_float()
check(s_win ~= nil, "prompted search opens float")
if s_win then
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("q", true, false, true), "mx", false)
end
check(find_float() == nil, "q closes search float")

-- The user command forwards its arguments/flags to the search module.
vim.cmd("NoteeSearch --regex ^beta")
s_win = find_float()
s_text = s_win and float_text(s_win) or ""
check(s_win ~= nil, ":NoteeSearch opens the search float")
check(s_text:find("beta.md:3", 1, true) ~= nil, ":NoteeSearch forwards flags: " .. s_text)
if s_win then
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("q", true, false, true), "mx", false)
end
check(find_float() == nil, ":NoteeSearch float closes with q")

-- `:ns` is the buffer-local abbreviation for `:NoteeSearch` (args allowed).
vim.cmd("edit " .. vim.fn.fnameescape(alpha))
vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes(":ns Beta<CR>", true, false, true), "mx", false)
vim.wait(1500, function()
    return find_float() ~= nil
end, 20)
s_win = find_float()
s_text = s_win and float_text(s_win) or ""
check(s_win ~= nil, ":ns abbreviation opens search float")
check(s_text:find("alpha.md:4", 1, true) ~= nil, ":ns forwards query words: " .. s_text)
if s_win then
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("q", true, false, true), "mx", false)
end
check(find_float() == nil, ":ns search float closes with q")
do
    local ui = require("notee.ui")
    local old = vim.o.ambiwidth
    vim.o.ambiwidth = "double"
    for width = 1, 5 do
        check(ui.width(ui.fit("abcdef", width)) <= width, "double-width ellipsis fits " .. width)
    end
    vim.o.ambiwidth = old
end
-- Narrow terminals clip every search/backlinks row to the float width.
local old_columns, old_lines = vim.o.columns, vim.o.lines
vim.o.columns, vim.o.lines = 60, 24
write("a-very-long-search-result-filename-for-narrow-layout-checks.md", {
    "# Long",
    "beta " .. string.rep("word ", 30),
    "",
})
links.invalidate()
check(search.open(buf, { "beta" }) == true, "narrow search returns true")
s_win = find_float()
check(s_win ~= nil, "narrow search float opened")
if s_win then
    local width = vim.api.nvim_win_get_config(s_win).width
    local function flatten(value)
        if type(value) == "string" then
            return value
        elseif type(value) == "table" then
            local parts = {}
            for _, item in ipairs(value) do
                parts[#parts + 1] = flatten(item)
            end
            return table.concat(parts)
        end
        return ""
    end
    local title = flatten(vim.api.nvim_win_get_config(s_win).title)
    check(vim.fn.strdisplaywidth(title) <= width, "search title fits narrow float: " .. title)
    for _, line in ipairs(vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(s_win), 0, -1, false)) do
        check(
            vim.fn.strdisplaywidth(line) <= width,
            "search row exceeds narrow float width: " .. line
        )
    end
    vim.api.nvim_set_current_win(s_win)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("q", true, false, true), "mx", false)
end
check(find_float() == nil, "narrow search float closes")

vim.cmd("edit " .. vim.fn.fnameescape(beta))
buf = current_buf()
links.toggle_backlinks(buf)
local b_win = nil
for _, win in ipairs(vim.api.nvim_list_wins()) do
    if vim.api.nvim_win_get_config(win).relative ~= "" then
        b_win = win
    end
end
check(b_win ~= nil, "narrow backlinks float opened")
if b_win then
    local width = vim.api.nvim_win_get_config(b_win).width
    for _, line in ipairs(vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(b_win), 0, -1, false)) do
        check(
            vim.fn.strdisplaywidth(line) <= width,
            "backlinks row exceeds narrow float width: " .. line
        )
    end
    links.toggle_backlinks(buf)
end
vim.o.columns, vim.o.lines = old_columns, old_lines
vim.fn.delete(root .. "/a-very-long-search-result-filename-for-narrow-layout-checks.md")
links.invalidate()

-- Force a rebuild of the link index after adding meta.md for later tests.
links.invalidate()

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

-- Unsaved buffer contents are sent to Rust as an overlay for indexing.
vim.cmd("edit " .. vim.fn.fnameescape(alpha))
buf = current_buf()
vim.api.nvim_buf_set_lines(buf, 0, -1, false, {
    "# Alpha Live",
    "[[Beta]] and [[#Live Heading]]",
    "## Live Heading",
    "[[missing-unsaved]]",
    "",
})
links.refresh(buf)
ns = vim.api.nvim_get_namespaces()["notee_links"]
marks = ns and vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, { details = true }) or {}
check(#marks == 3, "overlay refresh marks unsaved links, got " .. #marks)
set_cursor_on("[[Beta]]", 2)
info = links.link_at_cursor(buf)
check(
    info and info.resolved.status == "ok" and info.resolved.entry.stem == "beta",
    "unsaved overlay resolves existing target"
)
set_cursor_on("[[#Live Heading]]", 2)
info = links.link_at_cursor(buf)
check(
    info
        and info.resolved.status == "ok"
        and info.resolved.heading_line == 3
        and info.resolved.entry
        and info.resolved.entry.title == "Alpha Live",
    "unsaved overlay resolves local heading and title"
)
set_cursor_on("[[missing-unsaved]]", 4)
info = links.link_at_cursor(buf)
check(info and info.resolved.status == "broken", "unsaved overlay reports broken link")
-- The vault index on disk was not polluted by the editor overlay.
vim.api.nvim_buf_set_lines(buf, 0, -1, false, vim.fn.readfile(alpha))
links.invalidate()
local disk_index = links.index_for(root)
local disk_alpha = disk_index and links.note_for(disk_index, alpha)
check(
    disk_alpha and disk_alpha.title == "Alpha" and #disk_alpha.links == 4,
    "disk index stays untouched after overlay"
)

-- Stale extmarks are cleared when a note leaves the index (parse failure).
local stale = write("stale.md", { "# Stale", "[[Beta]]", "" })
links.invalidate()
vim.cmd("edit " .. vim.fn.fnameescape(stale))
buf = current_buf()
links.refresh(buf)
ns = vim.api.nvim_get_namespaces()["notee_links"]
marks = ns and vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, {}) or {}
check(#marks == 1, "stale note initially has one link mark, got " .. #marks)
vim.fn.writefile({ "@notify old", "# Stale", "[[Beta]]", "" }, stale)
links.invalidate()
links.refresh(buf)
marks = ns and vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, {}) or {}
check(#marks == 0, "stale extmarks cleared when note leaves index, got " .. #marks)

vim.fn.delete(root, "rf")

if #failures > 0 then
    io.stderr:write(("%d failure(s)\n"):format(#failures))
    os.exit(1)
end
print("Notee nvim headless tests passed")
