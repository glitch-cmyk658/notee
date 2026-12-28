-- Structural scanning shared with the Rust parser rules: fence/@py detection
-- and the directive/block/py_rows view of a note buffer.

local M = {}

-- Mirror crates/notee-core/src/markdown.rs: only spaces count for fence indent.
local function leading_spaces(line)
  local n = 0
  while n < #line and line:byte(n + 1) == 32 do
    n = n + 1
  end
  return n
end

local function fence_open(line)
  local indent = leading_spaces(line)
  if indent > 3 then
    return nil
  end
  local rest = line:sub(indent + 1)
  local ch = rest:sub(1, 1)
  if ch ~= "`" and ch ~= "~" then
    return nil
  end
  local len = 0
  while rest:byte(len + 1) == ch:byte() do
    len = len + 1
  end
  if len < 3 then
    return nil
  end
  if ch == "`" and rest:find("`", len + 1, true) then
    return nil
  end
  return { ch = ch, len = len }
end

local function fence_close(line, fence)
  local indent = leading_spaces(line)
  if indent > 3 then
    return false
  end
  local rest = line:sub(indent + 1)
  local count = 0
  while rest:byte(count + 1) == fence.ch:byte() do
    count = count + 1
  end
  if count < fence.len then
    return false
  end
  return rest:sub(count + 1):match("^%s*$") ~= nil
end

local function is_py_open(line)
  if line:sub(1, 1) ~= "@" then
    return false
  end
  local body = line:sub(2)
  local ws = body:find("%s")
  local keyword, rest
  if ws then
    keyword, rest = body:sub(1, ws - 1), body:sub(ws)
  else
    keyword, rest = body, ""
  end
  return keyword == "py" and rest:match("^%s*$") ~= nil
end

local function is_py_end(line)
  return (line:gsub("%s+$", "")) == "@end"
end

-- Returns the stripped line and the byte offset of the original line content
-- (3 when a UTF-8 BOM is present on the first line).
local function strip_bom(raw, row)
  if row == 0 and raw:sub(1, 3) == "\239\187\191" then
    return raw:sub(4), 3
  end
  return raw, 0
end

-- Scan NoteE structure with the same rules as the Rust parser. Returns:
--   * directives: rows starting with a column-0 `@` outside fences/`@py`
--     (including the `@py` and `@end` lines themselves),
--   * blocks: `@py` bodies with their rows/raw lines/offsets, and
--   * py_rows: a 0-based row set for lines that belong to a `@py` body.
local function scan(lines)
  local fence = nil
  local in_py = false
  local directives = {}
  local block = nil
  local blocks = {}
  local py_rows = {}
  for row = 0, #lines - 1 do
    local raw = lines[row + 1]
    local line, off = strip_bom(raw, row)
    if in_py then
      if is_py_end(line) then
        in_py = false
        if block then
          table.insert(blocks, block)
          block = nil
        end
        table.insert(directives, { row = row, raw = raw })
      else
        py_rows[row] = true
        table.insert(block.rows, row)
        table.insert(block.raws, raw)
        table.insert(block.offs, off)
        table.insert(block.lines, line)
      end
    elseif fence then
      if fence_close(line, fence) then
        fence = nil
      end
    else
      local open = fence_open(line)
      if open then
        fence = open
      elseif is_py_open(line) then
        in_py = true
        block = { rows = {}, raws = {}, offs = {}, lines = {} }
        table.insert(directives, { row = row, raw = raw })
      elseif line:sub(1, 1) == "@" then
        table.insert(directives, { row = row, raw = raw })
      end
    end
  end
  if block then
    table.insert(blocks, block)
  end
  return {
    directives = directives,
    blocks = blocks,
    py_rows = py_rows,
  }
end

-- 0-based row set of lines inside NoteE `@py` bodies (excluding `@py`/`@end`).
function M.py_rows(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return {}
  end
  local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  return scan(lines).py_rows
end

M.scan = scan
M.strip_bom = strip_bom

return M
