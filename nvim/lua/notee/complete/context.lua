-- Wikilink context parsing and `notee lsp` completion-line classification.

local M = {}

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

--- Parse the wikilink being edited before byte column `col` (0-based, `row` 1-based).
function M.context(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  if not row or not col then
    if vim.api.nvim_get_current_buf() ~= buf then
      return nil
    end
    row, col = unpack(vim.api.nvim_win_get_cursor(0))
  end
  local line = vim.api.nvim_buf_get_lines(buf, row - 1, row, false)[1]
  if not line then
    return nil
  end
  local start, init = nil, 1
  while true do
    local s = line:sub(1, col):find("[[", init, true)
    if not s then
      break
    end
    start, init = s, s + 1
  end
  if not start then
    return nil
  end
  local inner = line:sub(start + 2, col)
  if inner:find("]]", 1, true) or inner:find("[[", 1, true) or inner:find("|", 1, true) then
    return nil
  end
  local has_close = line:find("]]", col + 1, true) ~= nil
  local hash = inner:find("#", 1, true)
  local boundary = nil
  for _, needle in ipairs(hash and { "|", "]]" } or { "#", "|", "]]" }) do
    local s = line:find(needle, col + 1, true)
    if s and (not boundary or s < boundary) then
      boundary = s
    end
  end
  return {
    kind = hash and "heading" or "file",
    target = hash and trim(inner:sub(1, hash - 1)) or nil,
    prefix = hash and inner:sub(hash + 1) or inner,
    start_col = start + 1,
    end_col = boundary and boundary - 1 or col,
    add_closing = not has_close and boundary == nil,
    link_start = start,
    line = line,
    row = row,
    col = col,
  }
end

function M.active_at(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  return vim.api.nvim_buf_is_valid(buf)
    and vim.b[buf].notee_attached
    and vim.bo[buf].filetype:match("^markdown")
    and M.context(buf, row, col) ~= nil
end

function M.active(buf)
  return M.active_at(buf)
end

local function fence_open(line)
  local spaces, rest = line:match("^( *)(.*)$")
  if #spaces > 3 or rest == "" then
    return nil
  end
  local ch = rest:sub(1, 1)
  if ch ~= "`" and ch ~= "~" then
    return nil
  end
  local count = 0
  while rest:sub(count + 1, count + 1) == ch do
    count = count + 1
  end
  if count < 3 then
    return nil
  end
  if ch == "`" and rest:sub(count + 1):find("`", 1, true) then
    return nil
  end
  return { ch = ch, len = count }
end

local function fence_close(line, fence)
  local spaces, rest = line:match("^( *)(.*)$")
  if #spaces > 3 then
    return false
  end
  local count = 0
  while rest:sub(count + 1, count + 1) == fence.ch do
    count = count + 1
  end
  return count >= fence.len and rest:sub(count + 1):match("^%s*$") ~= nil
end

local function py_open(line)
  local body = line:match("^@(.*)$")
  if not body then
    return false
  end
  local keyword, rest = body:match("^([^%s]*)(.*)$")
  return keyword == "py" and rest:match("^%s*$") ~= nil
end

--- Classify 1-based line `row`: "code" for Python code inside an
--- `@py ... @end` block (an unclosed trailing block counts too), "directive"
--- for `@...` lines and the closing `@end`, "fence" for fenced code, or
--- "text". Mirrors the Rust LSP side (`py_code_flags`) so blink and
--- `notee lsp` agree on where Python is active.
local function line_kind(buf, row)
  local lines = vim.api.nvim_buf_get_lines(buf, 0, row, false)
  local fence, in_py = nil, false
  for idx, raw in ipairs(lines) do
    local line = idx == 1 and (raw:match("^\239\187\191(.*)$") or raw) or raw
    local target = idx == #lines
    if in_py then
      if line:match("^@end%s*$") then
        in_py = false
        if target then
          return "directive"
        end
      elseif target then
        return "code"
      end
    elseif fence then
      if fence_close(line, fence) then
        fence = nil
      end
      if target then
        return "fence"
      end
    else
      local open = fence_open(line)
      if open then
        fence = open
        if target then
          return "fence"
        end
      elseif py_open(line) then
        in_py = true
        if target then
          return "directive"
        end
      elseif target then
        return line:sub(1, 1) == "@" and "directive" or "text"
      end
    end
  end
  return "text"
end

--- True when the cursor is in a context whose completion is served by
--- `notee lsp`: a NoteE directive line (`@...`, column 1+) or any line of
--- Python code inside an `@py ... @end` block. Used by blink.cmp configs
--- that otherwise keep markdown completion quiet.
function M.lsp_active_at(buf, row, col)
  buf = buf or vim.api.nvim_get_current_buf()
  if
    not vim.api.nvim_buf_is_valid(buf)
    or not vim.b[buf].notee_attached
    or not vim.bo[buf].filetype:match("^markdown")
  then
    return false
  end
  local ok, notee = pcall(require, "notee")
  if ok and notee.config and notee.config.lsp == false then
    return false
  end
  if
    type(vim.lsp.get_clients) ~= "function"
    or #vim.lsp.get_clients({ bufnr = buf, name = "notee" }) == 0
  then
    return false
  end
  if not row or not col then
    if vim.api.nvim_get_current_buf() ~= buf then
      return false
    end
    row, col = unpack(vim.api.nvim_win_get_cursor(0))
  end
  local line = vim.api.nvim_buf_get_lines(buf, row - 1, row, false)[1]
  if not line then
    return false
  end
  local kind = line_kind(buf, row)
  if kind == "code" then
    return true
  end
  local offset = 0
  if row == 1 and line:sub(1, 3) == "\239\187\191" then
    line = line:sub(4)
    offset = 3
  end
  if kind ~= "directive" or line:sub(1, 1) ~= "@" then
    return false
  end
  local relative = col - offset
  if relative < 1 or relative > #line then
    return false
  end
  return true
end

function M.lsp_active(buf)
  return M.lsp_active_at(buf)
end

return M
