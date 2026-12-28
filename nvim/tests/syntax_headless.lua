-- Headless tests for NoteE-aware syntax highlighting (no user config required).
-- Run from the repo root:
--   nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/syntax_headless.lua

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

local note = write("syntax.md", {
  '@property collection="AI笔记" tag="自动化","示例"',
  "@trigger every day 09:00",
  "# 标题",
  '\\@property not="directive"',
  "",
  "```md",
  '@property fake',
  "```",
  '    @property not="indented"',
  "    ```",
  '@property after-indented-fence',
  "    ```",
  "  @py",
  "  not a py block",
  "",
  "@py",
  "import subprocess",
  'health = Path.home() / "bin" / "health"',
  'result = subprocess.run([str(health), "--no-color"], capture_output=True, text=True, timeout=25)',
  "if result.returncode == 0:",
  '    print(f"每日体检：有 {result.returncode} 级提示")',
  "# 注释",
  "@end",
  "@unknown bad",
  "",
  "@py",
  "tail = 1",
})

require("notee").setup({ lsp = false })
vim.cmd("edit " .. vim.fn.fnameescape(note))
local buf = vim.api.nvim_get_current_buf()
local syntax = require("notee.syntax")
syntax.refresh(buf)
check(vim.b[buf].notee_syntax_attached == true, "syntax highlighting attached")

local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
local function row_of(needle)
  for index, line in ipairs(lines) do
    if line == needle then
      return index - 1
    end
  end
  for index, line in ipairs(lines) do
    if line:find(needle, 1, true) then
      return index - 1
    end
  end
  error("line not found: " .. needle)
end
local function col_of(line, needle)
  local index = assert(line:find(needle, 1, true))
  return index - 1
end

local syntax_ns = vim.api.nvim_get_namespaces()["notee_syntax"]
check(syntax_ns ~= nil, "notee_syntax namespace exists")

local function resolved_fg(name)
  local ok, fg = pcall(function()
    local id = vim.api.nvim_get_hl_id_by_name(name)
    local trans = vim.fn.synIDtrans(id)
    return vim.api.nvim_get_hl(0, { id = trans }).fg
  end)
  return ok and fg or nil
end

-- Returns the NoteE syntax marks covering `col` on `row`: token marks
-- (`NoteeSyntaxBase_Normal` for the base layer, `NoteeSyntax*` wrappers for
-- tokens) and reveal marks (conceal == false).
local function covering(row, col)
  local base, token, reveal = {}, {}, false
  for _, m in ipairs(
    vim.api.nvim_buf_get_extmarks(buf, syntax_ns, { row, 0 }, { row, -1 }, { details = true, overlap = true })
  ) do
    local d = m[4]
    local s = m[3]
    local e = d.end_col or #lines[row + 1]
    if s <= col and col < e then
      if d.conceal == false then
        reveal = true
      end
      if type(d.hl_group) == "string" and d.hl_group:sub(1, 11) == "NoteeSyntax" then
        if d.hl_group == "NoteeSyntaxBase_Normal" then
          base[#base + 1] = d.hl_group
        else
          token[#token + 1] = d.hl_group
        end
      end
    end
  end
  return token, base, reveal
end

local function expect_token(row, col, pattern, source, label)
  local tokens, base = covering(row, col)
  local found = nil
  for _, name in ipairs(tokens) do
    if name:match(pattern) then
      found = name
      break
    end
  end
  if not found then
    check(false, ("%s: no token matching %q at row %d col %d (tokens=%s base=%s)"):format(
      label,
      pattern,
      row,
      col,
      vim.inspect(tokens),
      vim.inspect(base)
    ))
    return
  end
  check(true, label)
  if source then
    check(
      resolved_fg(found) == resolved_fg(source),
      ("%s: %s fg matches %s"):format(label, found, source)
    )
  end
end

-- Directive line: name / string / number roles and default remainder.
local prop_row = row_of('@property collection="AI笔记"')
local prop_line = lines[prop_row + 1]
expect_token(
  prop_row,
  col_of(prop_line, "@property"),
  "NoteeSyntaxDir_NoteeDirective$",
  "NoteeDirective",
  "@property name highlighted"
)
expect_token(
  prop_row,
  col_of(prop_line, '"AI笔记"') + 1,
  "NoteeSyntaxDir_NoteeString$",
  "NoteeString",
  "@property string highlighted"
)
local collection_col = col_of(prop_line, "collection")
local collection_tokens, collection_base = covering(prop_row, collection_col)
check(#collection_tokens == 0, "@property keys stay default (no token highlight)")
check(#collection_base == 1, "@property line has base layer")
local trigger_row = row_of("@trigger every day 09:00")
local trigger_line = lines[trigger_row + 1]
expect_token(
  trigger_row,
  col_of(trigger_line, "@trigger"),
  "NoteeSyntaxDir_NoteeDirective$",
  "NoteeDirective",
  "@trigger name highlighted"
)
expect_token(
  trigger_row,
  col_of(trigger_line, "09"),
  "NoteeSyntaxDir_NoteeNumber$",
  "NoteeNumber",
  "@trigger time number highlighted"
)
expect_token(
  trigger_row,
  col_of(trigger_line, ":00") + 1,
  "NoteeSyntaxDir_NoteeNumber$",
  "NoteeNumber",
  "@trigger minutes highlighted"
)

-- Escaped directive, fenced block, and indented @py stay ordinary markdown.
local escaped_row = row_of('\\@property not="directive"')
local escaped_tokens, escaped_base, escaped_reveal = covering(escaped_row, col_of(lines[escaped_row + 1], "@property"))
check(#escaped_tokens == 0 and #escaped_base == 0, "backslash-escaped @property is not a directive")
check(not escaped_reveal, "escaped directive gets no reveal marks")

local fake_row = row_of("@property fake")
local fake_tokens, fake_base = covering(fake_row, col_of(lines[fake_row + 1], "@property"))
check(#fake_tokens == 0 and #fake_base == 0, "@property inside fenced code is not highlighted")

local indented_prop_row = row_of('    @property not="indented"')
local indented_prop_tokens, indented_prop_base =
  covering(indented_prop_row, col_of(lines[indented_prop_row + 1], "@property"))
check(
  #indented_prop_tokens == 0 and #indented_prop_base == 0,
  "4-space-indented @property is not a directive"
)
local after_fence_row = row_of("@property after-indented-fence")
expect_token(
  after_fence_row,
  col_of(lines[after_fence_row + 1], "@property"),
  "NoteeSyntaxDir_NoteeDirective$",
  "NoteeDirective",
  "4-space-indented fence does not hide following @property"
)

local indented_py_row = row_of("  @py")
local indented_py_tokens, indented_py_base = covering(indented_py_row, col_of(lines[indented_py_row + 1], "@py"))
check(#indented_py_tokens == 0 and #indented_py_base == 0, "indented @py is not a directive")
local after_indented = row_of("  not a py block")
local after_tokens, after_base = covering(after_indented, col_of(lines[after_indented + 1], "not"))
check(#after_tokens == 0 and #after_base == 0, "indented @py does not open a Python block")

-- @py block: directives, Python captures, conceal reveal, and diagnostics layer.
local py_row = row_of("@py")
expect_token(py_row, 0, "NoteeSyntaxDir_NoteeDirective$", "NoteeDirective", "@py opening highlighted")
local import_row = row_of("import subprocess")
expect_token(
  import_row,
  col_of(lines[import_row + 1], "import"),
  "NoteeSyntaxPy_.*keyword_import",
  "@keyword.import.python",
  "Python import keyword highlighted"
)
local path_row = row_of('health = Path.home() / "bin" / "health"')
local path_line = lines[path_row + 1]
expect_token(
  path_row,
  col_of(path_line, "Path"),
  "NoteeSyntaxPy_",
  "@type.python",
  "PascalCase type highlighted"
)
expect_token(
  path_row,
  col_of(path_line, "home"),
  "NoteeSyntaxPy_",
  "@function.method.call.python",
  "method call highlighted"
)
expect_token(
  path_row,
  col_of(path_line, '"bin"') + 1,
  "NoteeSyntaxPy_.*string",
  "@string.python",
  "Python string highlighted"
)
local run_row = row_of("result = subprocess.run")
local run_line = lines[run_row + 1]
expect_token(
  run_row,
  col_of(run_line, "str("),
  "NoteeSyntaxPy_",
  "@type.builtin.python",
  "builtin str highlighted"
)
local bracket_col = col_of(run_line, "[")
expect_token(
  run_row,
  bracket_col,
  "NoteeSyntaxPy_.*punctuation_bracket",
  "@punctuation.bracket.python",
  "list bracket keeps punctuation color"
)
local _, _, bracket_reveal = covering(run_row, bracket_col)
check(bracket_reveal, "list bracket has conceal=false reveal mark")
expect_token(
  run_row,
  col_of(run_line, "True"),
  "NoteeSyntaxPy_.*boolean",
  "@boolean.python",
  "Python True highlighted"
)
expect_token(
  run_row,
  col_of(run_line, "25"),
  "NoteeSyntaxPy_.*number",
  "@number.python",
  "Python number highlighted"
)
local print_row = row_of("print(f")
local print_line = lines[print_row + 1]
expect_token(
  print_row,
  col_of(print_line, "print"),
  "NoteeSyntaxPy_.*builtin",
  "@function.builtin.python",
  "builtin print highlighted"
)
local comment_row = row_of("# 注释")
expect_token(
  comment_row,
  col_of(lines[comment_row + 1], "注释"),
  "NoteeSyntaxPy_.*comment",
  "@comment.python",
  "Python comment highlighted"
)
local end_row = row_of("@end")
expect_token(end_row, 0, "NoteeSyntaxDir_NoteeDirective$", "NoteeDirective", "@end highlighted")
local unknown_row = row_of("@unknown bad")
expect_token(
  unknown_row,
  col_of(lines[unknown_row + 1], "@unknown"),
  "NoteeSyntaxDir_NoteeDirective$",
  "NoteeDirective",
  "unknown directive still highlighted as directive"
)

-- Unclosed @py block runs through the end of the file.
local tail_row = row_of("tail = 1")
expect_token(
  tail_row,
  col_of(lines[tail_row + 1], "1"),
  "NoteeSyntaxPy_.*number",
  "@number.python",
  "unclosed @py block highlights to EOF"
)

-- Debounced TextChanged refresh picks up edits.
local new_line = "@trigger at 23:45"
vim.api.nvim_buf_set_lines(buf, escaped_row, escaped_row, -1, { new_line })
vim.cmd("doautocmd TextChanged")
local refreshed = vim.wait(2000, function()
  local tokens, base = covering(escaped_row, col_of(new_line, "23"))
  return #tokens > 0 or #base > 1
end, 20)
check(refreshed, "TextChanged debounce refreshes syntax highlighting")
local new_tokens = covering(escaped_row, col_of(new_line, "23"))
local found_number = false
for _, name in ipairs(new_tokens) do
  if name:match("NoteeSyntaxDir_NoteeNumber$") then
    found_number = true
  end
end
check(found_number, "edited directive number gets highlighted after debounce")

-- py_rows mirrors the @py structure used by the markdown integration.
local current_lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
local function current_row_of(needle)
  for index, line in ipairs(current_lines) do
    if line == needle then
      return index - 1
    end
  end
  for index, line in ipairs(current_lines) do
    if line:find(needle, 1, true) then
      return index - 1
    end
  end
  error("buffer line not found: " .. needle)
end
local py_open_row = current_row_of("@py")
local py_end_row = current_row_of("@end")
local py_comment_row = current_row_of("# 注释")
local indented_py_row = current_row_of("  @py")
local py_rows = syntax.py_rows(buf)
check(py_rows[py_open_row] == nil, "py_rows excludes the @py line")
check(py_rows[py_open_row + 1] == true, "py_rows includes @py body rows")
check(py_rows[py_comment_row] == true, "py_rows includes column-0 comment rows")
check(py_rows[py_end_row] == nil, "py_rows excludes the @end line")
check(py_rows[escaped_row] == nil, "py_rows excludes directive rows")
check(py_rows[indented_py_row] == nil, "py_rows ignores indented @py")
check(py_rows[current_row_of("tail = 1")] == true, "py_rows includes unclosed @py tail")

-- render-markdown handler: no render-markdown installed -> graceful no-op.
local handlers = require("notee.markdown").custom_handlers()
check(type(handlers.markdown.parse) == "function", "custom_handlers exposes markdown.parse")
local no_plugin = require("notee.markdown").parse({ buf = buf })
check(type(no_plugin) == "table" and #no_plugin == 0, "markdown handler degrades without render-markdown")

-- render-markdown handler with mocked internals: skips headings inside @py.
do
  local mocked = {}
  local function inject(name, mod)
    mocked[name] = package.loaded[name]
    package.loaded[name] = mod
  end
  local calls = {}
  local heading_row = current_row_of("# 标题")
  local function fake_render(name)
    return {
      execute = function(_, _, _, node)
        calls[#calls + 1] = ("%s:%d"):format(name, node.start_row)
      end,
    }
  end
  inject("render-markdown.request.context", {
    get = function()
      return {
        view = {
          nodes = function(_, _, _, cb)
            cb("heading", { start_row = py_comment_row })
            cb("heading", { start_row = heading_row })
            cb("paragraph", { start_row = 4 })
          end,
        },
      }
    end,
  })
  local rendered_marks = { { start_row = heading_row } }
  inject("render-markdown.lib.marks", {
    new = function()
      return {
        get = function()
          return rendered_marks
        end,
      }
    end,
  })
  inject("render-markdown.core.ts", {
    parse = function()
      return {}
    end,
  })
  for _, name in ipairs({ "code", "dash", "document", "heading", "list", "paragraph", "quote", "section", "table" }) do
    inject("render-markdown.render.markdown." .. name, fake_render(name))
  end
  inject("render-markdown.render.common.footnote", fake_render("footnote"))

  package.loaded["notee.markdown"] = nil
  local md = require("notee.markdown")
  local marks = md.parse({ buf = buf })
  check(marks == rendered_marks, "markdown handler returns builtin renderer marks")
  local seen = table.concat(calls, ",")
  check(not seen:find("heading:" .. py_comment_row, 1, true), "markdown handler skips heading inside @py")
  check(seen:find("heading:" .. heading_row, 1, true) ~= nil, "markdown handler keeps regular heading")
  check(seen:find("paragraph:4", 1, true) ~= nil, "markdown handler keeps other captures")

  for name, mod in pairs(mocked) do
    package.loaded[name] = mod
  end
  package.loaded["notee.markdown"] = nil
  require("notee.markdown")
end

vim.fn.delete(root, "rf")

if #failures > 0 then
  io.stderr:write(("%d failure(s)\n"):format(#failures))
  os.exit(1)
end
print("Notee nvim syntax highlighting headless tests passed")
