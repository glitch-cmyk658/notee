-- Headless tests for the NoteE language server integration (no user config
-- required). Run from the repo root:
--   nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/lsp_headless.lua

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
vim.env.XDG_CONFIG_HOME = root .. "/config"
vim.fn.mkdir(vim.env.XDG_CONFIG_HOME .. "/notee", "p")
vim.fn.writefile({'language = "en"'}, vim.env.XDG_CONFIG_HOME .. "/notee/settings.toml")
vim.fn.writefile({}, root .. "/.notee")
vim.cmd("filetype plugin indent on")

local function write(rel, lines)
  local path = root .. "/" .. rel
  vim.fn.mkdir(vim.fs.dirname(path), "p")
  vim.fn.writefile(lines, path)
  return path
end

local alpha = write("alpha.md", { "# Alpha", "## Alpha Heading", "" })
local doc = write("doc.md", {
  '@property collection="学习" tag="期末"',
  "# Doc",
  "",
  "See [[alpha]] and [[Alpha#Alpha Heading]] and [[missing]].",
  "",
  "Anchored [[alpha#Missing]].",
})

local function wait_for(fn, msg, timeout)
  local ok = vim.wait(timeout or 5000, fn, 10)
  check(ok, msg)
  return ok
end

local function notee_diags(buf)
  return vim.diagnostic.get(buf, { source = "notee" })
end

require("notee").setup()
vim.cmd("edit " .. vim.fn.fnameescape(doc))
local buf = vim.api.nvim_get_current_buf()
check(vim.b[buf].notee_attached == true, "doc buffer attached")
check(vim.b[buf].notee_root == vim.fs.normalize(root), "vault root recorded on buffer")

wait_for(function()
  return #vim.lsp.get_clients({ bufnr = buf, name = "notee" }) > 0
end, "notee language server client attached")
local client = vim.lsp.get_clients({ bufnr = buf, name = "notee" })[1]
check(client ~= nil, "notee client is available")
wait_for(function()
  return client ~= nil and client.initialized == true
end, "notee client initialized")

local uri = vim.uri_from_bufnr(buf)
local function request(method, line, character)
  local response = client:request_sync(method, {
    textDocument = { uri = uri },
    position = { line = line, character = character },
  }, 3000, buf)
  check(response ~= nil and response.err == nil, method .. " failed: " .. vim.inspect(response))
  return response and response.result or nil
end

-- Valid note: no diagnostics.
local ok = wait_for(function()
  return #vim.lsp.get_clients({ bufnr = buf, name = "notee" }) == 1
end, "single notee client")
check(ok and #notee_diags(buf) == 0, "valid note has no notee diagnostics")

-- Live diagnostics: editing the buffer updates without saving.
vim.api.nvim_buf_set_lines(buf, 0, -1, false, { "@unknown thing", "", "# Doc", "", "see [[alpha]]" })
wait_for(function()
  return #notee_diags(buf) == 1
end, "live diagnostic appears after buffer edit")
local diags = notee_diags(buf)
check(#diags == 1, "one diagnostic for @unknown, got " .. #diags)
if diags[1] then
  check(diags[1].lnum == 0, "diagnostic line is 0-based line 0, got " .. tostring(diags[1].lnum))
  check(diags[1].severity == vim.diagnostic.severity.ERROR, "diagnostic severity is error")
  check(diags[1].source == "notee", "diagnostic source is notee")
  check(tostring(diags[1].message):find("unknown directive", 1, true) ~= nil, "diagnostic message")
end

-- All errors are reported at once, then cleared when fixed.
vim.api.nvim_buf_set_lines(buf, 0, -1, false, {
  "@unknown thing",
  "# Doc",
  '@trigger cron="99 99 * * *"',
  '@property collection="学习"',
  "",
})
wait_for(function()
  return #notee_diags(buf) == 2
end, "both syntax errors reported at once")
diags = notee_diags(buf)
check(#diags == 2, "two diagnostics, got " .. #diags)
local lnum_set = {}
for _, diag in ipairs(diags) do
  lnum_set[diag.lnum] = true
end
check(lnum_set[0] == true and lnum_set[2] == true, "diagnostic lines 0 and 2: " .. vim.inspect(lnum_set))

vim.api.nvim_buf_set_lines(buf, 0, -1, false, {
  '@property collection="学习" tag="期末"',
  "# Doc",
  "",
  "See [[alpha]] and [[Alpha#Alpha Heading]] and [[missing]].",
  "",
  "Anchored [[alpha#Missing]].",
})
wait_for(function()
  return #notee_diags(buf) == 0
end, "diagnostics clear after fixing the note")

-- Hover on a directive.
local hover = request("textDocument/hover", 0, 1)
check(hover ~= nil, "hover result returned")
local hover_value = hover and hover.contents and hover.contents.value or ""
check(hover_value:find("@property", 1, true) ~= nil, "hover shows @property docs: " .. tostring(hover_value))
check(hover_value:find("collection", 1, true) ~= nil, "hover mentions collection")

-- Hover and definition on a resolved wikilink.
local link_line = 3
local alpha_start = "See [[alpha]] and [[Alpha#Alpha Heading]] and [[missing]]."
local alpha_col = link_line and (alpha_start:find("[[alpha]]", 1, true) + 3)
local hover = request("textDocument/hover", link_line, alpha_col)
local link_hover = hover and hover.contents and hover.contents.value or ""
check(link_hover:find("alpha.md", 1, true) ~= nil, "link hover shows target: " .. tostring(link_hover))
local definition = request("textDocument/definition", link_line, alpha_col)
check(
  definition ~= nil and definition.uri == vim.uri_from_fname(alpha),
  "definition resolves [[alpha]] to alpha.md: " .. vim.inspect(definition)
)

-- Definition into a heading anchor.
local heading_start = alpha_start:find("[[Alpha#Alpha Heading]]", 1, true)
local heading_col = heading_start + 3
local definition = request("textDocument/definition", link_line, heading_col)
check(
  definition ~= nil
    and definition.uri == vim.uri_from_fname(alpha)
    and definition.range.start.line == 1,
  "definition resolves heading anchor to line 2: " .. vim.inspect(definition)
)

-- Broken link has no definition.
local missing_col = alpha_start:find("[[missing]]", 1, true) + 3
local definition = request("textDocument/definition", link_line, missing_col)
check(definition == nil, "broken link has no definition, got " .. vim.inspect(definition))

-- Existing note + missing heading must not jump to line 1.
local anchor_line = "Anchored [[alpha#Missing]]."
local anchor_col = anchor_line:find("[[alpha#Missing]]", 1, true) + 3
local definition = request("textDocument/definition", 5, anchor_col)
check(definition == nil, "missing heading has no definition, got " .. vim.inspect(definition))

-- Completion: directive arguments and collection values.
local completion = request("textDocument/completion", 0, 10)
local labels = {}
for _, item in ipairs(completion or {}) do
  labels[item.label] = true
end
check(labels["collection"] == true and labels["tag"] == true, "key completion: " .. vim.inspect(labels))

local quote_col = 22 -- `@property collection="|`
local completion = request("textDocument/completion", 0, quote_col)
local labels = {}
for _, item in ipairs(completion or {}) do
  labels[item.label] = true
end
check(labels["学习"] == true, "collection value completion: " .. vim.inspect(labels))

-- Blink configs can ask `notee.complete.lsp_active*` whether the cursor is in
-- a context served by the LSP: directive lines and Python code in @py blocks
-- (so markdown can stay quiet elsewhere).
local complete = require("notee.complete")
vim.api.nvim_win_set_cursor(0, { 1, 2 })
check(complete.lsp_active() == true, "lsp_active on a directive line")
check(complete.lsp_active_at(buf, 1, 1) == true, "lsp_active_at directive line col 1")
check(
  require("notee.integration").complete(buf, 1, 1) == "lsp",
  "integration.complete reports lsp context on a directive line"
)
check(complete.lsp_active_at(buf, 1, 0) == false, "lsp_active_at col 0 is not completion")
check(complete.lsp_active_at(buf, 2, 0) == false, "lsp_active_at plain markdown is false")
check(complete.active() == false, "wikilink completion inactive outside [[")
require("notee").config.lsp = false
check(complete.lsp_active_at(buf, 1, 1) == false, "lsp_active_at false when lsp disabled")
require("notee").config.lsp = true

-- Directives and Python code inside @py are served by the LSP; fenced code
-- stays quiet.
local code = write("code.md", {
  '@input greeting="hi"',
  "@py",
  "print(greeting.upper())",
  "def helper(x: int) -> str:",
  "    return str(x)",
  "@end",
  "```md",
  '@property collection="in-fence"',
  "```",
  "# Code",
})
vim.cmd("edit " .. vim.fn.fnameescape(code))
local code_buf = vim.api.nvim_get_current_buf()
wait_for(function()
  return #vim.lsp.get_clients({ bufnr = code_buf, name = "notee" }) > 0
end, "code note attaches the notee client")
vim.wait(150, function()
  return #notee_diags(code_buf) > 0
end, 10)
check(#notee_diags(code_buf) == 0, "code blocks have no directive diagnostics")
check(complete.lsp_active_at(code_buf, 1, 1) == true, "lsp_active on @input directive")
check(complete.lsp_active_at(code_buf, 2, 1) == true, "lsp_active on @py opener")
check(complete.lsp_active_at(code_buf, 3, 0) == true, "lsp_active_at true on @py code col 0")
check(complete.lsp_active_at(code_buf, 4, 1) == true, "lsp_active_at true in @py code")
check(complete.lsp_active_at(code_buf, 5, 0) == true, "lsp_active_at true on indented @py code")
check(complete.lsp_active_at(code_buf, 6, 1) == true, "lsp_active_at on @end directive")
check(complete.lsp_active_at(code_buf, 7, 1) == false, "lsp_active_at false on fence opener")
check(complete.lsp_active_at(code_buf, 8, 1) == false, "lsp_active_at false inside fence")
check(complete.lsp_active_at(code_buf, 9, 1) == false, "lsp_active_at false on fence closer")
check(complete.lsp_active_at(code_buf, 10, 1) == false, "lsp_active_at false on prose/heading")
vim.api.nvim_win_set_cursor(0, { 4, 4 })
check(complete.lsp_active() == true, "lsp_active inside @py code")
local code_uri = vim.uri_from_bufnr(code_buf)
for _, method in ipairs({ "textDocument/hover", "textDocument/completion" }) do
  for _, line in ipairs({ 6, 7 }) do
    local response = client:request_sync(method, {
      textDocument = { uri = code_uri },
      position = { line = line, character = 1 },
    }, 3000, code_buf)
    check(
      response ~= nil and response.err == nil and response.result == nil,
      method .. " inside fence (line " .. line .. "): " .. vim.inspect(response)
    )
  end
end

local function has_python_lsp()
  if vim.fn.executable("basedpyright-langserver") == 1 or vim.fn.executable("pyright-langserver") == 1 then
    return true
  end
  local home = vim.env.HOME or ""
  return vim.uv.fs_stat(home .. "/.local/bin/basedpyright-langserver") ~= nil
    or vim.uv.fs_stat(home .. "/.local/bin/pyright-langserver") ~= nil
end

if has_python_lsp() then
  local py_line = "print(greeting.upper())"
  local greeting_col = py_line:find("greeting", 1, true) + 1
  -- The Python server starts asynchronously; poll until it is ready.
  local response
  vim.wait(8000, function()
    response = client:request_sync("textDocument/hover", {
      textDocument = { uri = code_uri },
      position = { line = 2, character = greeting_col },
    }, 8000, code_buf)
    return response ~= nil and response.err == nil and response.result ~= nil
  end, 150)
  local value = response
    and response.result
    and response.result.contents
    and response.result.contents.value
    or ""
  check(
    response ~= nil and response.err == nil and type(value) == "string" and value:find("greeting", 1, true) ~= nil,
    "python hover inside @py: " .. vim.inspect(response)
  )
  local dot_col = py_line:find("greeting.", 1, true) - 1 + #"greeting."
  local completion
  vim.wait(8000, function()
    completion = client:request_sync("textDocument/completion", {
      textDocument = { uri = code_uri },
      position = { line = 2, character = dot_col },
    }, 5000, code_buf)
    local items = completion and completion.result
    if type(items) == "table" and items.items then
      items = items.items
    end
    for _, item in ipairs(type(items) == "table" and items or {}) do
      if item.label == "upper" then
        return true
      end
    end
    return false
  end, 150)
  local items = completion and completion.result
  if type(items) == "table" and items.items then
    items = items.items
  end
  local labels = {}
  for _, item in ipairs(type(items) == "table" and items or {}) do
    labels[item.label] = true
  end
  check(
    completion ~= nil and completion.err == nil and labels["upper"] == true,
    "python completion inside @py: " .. vim.inspect(completion)
  )
end

-- An unclosed trailing @py block is Python code up to EOF (blank lines too).
vim.api.nvim_buf_set_lines(code_buf, -1, -1, false, { "", "@py", "", "print(1)" })
check(complete.lsp_active_at(code_buf, 13, 0) == true, "lsp_active_at true on blank line in unclosed @py")
check(complete.lsp_active_at(code_buf, 14, 0) == true, "lsp_active_at true in unclosed @py")

-- First-line BOM is stripped before directive checks (matching the parser/LSP).
vim.api.nvim_buf_set_lines(code_buf, 0, -1, false, {
  "\239\187\191@property collection=\"学习\"",
  "# bom",
})
vim.wait(50)
check(complete.lsp_active_at(code_buf, 1, 4) == true, "lsp_active_at on BOM directive line")
check(complete.lsp_active_at(code_buf, 1, 3) == false, "lsp_active_at on @ after BOM at col 0 is false")
check(complete.lsp_active_at(code_buf, 1, 1) == false, "lsp_active_at inside BOM bytes is false")
check(complete.lsp_active_at(code_buf, 1, 0) == false, "lsp_active_at col 0 on BOM directive is false")

-- Diagnostics for a note that fails to parse on open (didOpen path).
local client_id = client.id
vim.fn.writefile({ "@notify old", "# Broken", "" }, root .. "/broken.md")
vim.cmd("edit " .. vim.fn.fnameescape(root .. "/broken.md"))
local broken_buf = vim.api.nvim_get_current_buf()
wait_for(function()
  return #vim.lsp.get_clients({ bufnr = broken_buf, name = "notee" }) > 0
end, "second note reuses/attaches the notee client")
local broken_clients = vim.lsp.get_clients({ bufnr = broken_buf, name = "notee" })
check(
  #broken_clients == 1 and broken_clients[1].id == client_id,
  "second note reuses the same notee client: " .. vim.inspect(broken_clients)
)
wait_for(function()
  return #notee_diags(broken_buf) == 1
end, "invalid note gets diagnostics on open")

for _, active in ipairs(vim.lsp.get_clients({ name = "notee" })) do
  active:stop(true)
end
vim.wait(200, function()
  return #vim.lsp.get_clients({ name = "notee" }) == 0
end, 10)
check(complete.lsp_active_at(buf, 1, 1) == false, "lsp_active_at false after client stops")
vim.fn.delete(root, "rf")

if #failures > 0 then
  io.stderr:write(("%d failure(s)\n"):format(#failures))
  os.exit(1)
end
print("Notee lsp headless tests passed")
