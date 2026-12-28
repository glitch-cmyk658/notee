-- NoteE-aware syntax highlighting for markdown buffers.
--
-- The markdown syntax highlighter does not know about NoteE: directive lines
-- (`@property`, `@trigger`, ...) are plain text and `@py ... @end` bodies are
-- parsed as markdown paragraphs (inline code spans, links, emphasis and their
-- conceal marks bleed into Python code). This module scans the buffer with
-- the same structural rules as the Rust parser and paints:
--   * directive names / double-quoted strings / numbers on `@` lines, and
--   * Python treesitter captures inside `@py` blocks, layered above the
--     markdown treesitter highlights.
-- It degrades silently when no python treesitter parser/query is available.

local M = {}

local ns = vim.api.nvim_create_namespace("notee_syntax")
local timers = {}

-- Priorities (Neovim defaults: treesitter=100, semantic_tokens=125,
-- diagnostics=150, user=200). Everything NoteE paints stays below diagnostics
-- so error underlines/undercurls still show; `nocombine` highlight groups
-- replace leaked markdown_inline attributes (link underline, emphasis italic,
-- heading bold) instead of merely merging on top of them.
local BASE_PRIORITY = 140
local TOKEN_PRIORITY = 145
local CONCEAL_PRIORITY = 148

local CONCEAL_CHARS = {
  ["`"] = true,
  ["*"] = true,
  ["_"] = true,
  ["~"] = true,
  ["["] = true,
  ["]"] = true,
  ["("] = true,
  [")"] = true,
  ["\\"] = true,
  ["!"] = true,
  ["<"] = true,
  [">"] = true,
  ["&"] = true,
}

local function uv()
  return vim.uv or vim.loop
end

local function utf8_len(byte)
  if not byte then
    return 1
  elseif byte >= 0xF0 then
    return 4
  elseif byte >= 0xE0 then
    return 3
  elseif byte >= 0xC0 then
    return 2
  end
  return 1
end

-- Resolve a highlight group through its final target (`synIDtrans`) and make
-- a private `nocombine` copy so our extmarks fully replace lower-priority
-- markdown_inline attributes. Copies are refreshed on every pass so theme
-- changes (e.g. Noctalia wallpaper palette reloads) are picked up.
local function make_style_resolver()
  local cache = {}
  local function attrs_of(source)
    local ok, attrs = pcall(function()
      local id = vim.api.nvim_get_hl_id_by_name(source)
      if id == 0 then
        return nil
      end
      local trans = vim.fn.synIDtrans(id)
      if trans == 0 then
        return nil
      end
      return vim.api.nvim_get_hl(0, { id = trans })
    end)
    if not ok or type(attrs) ~= "table" or next(attrs) == nil then
      return nil
    end
    return attrs
  end
  local function wrapper(source, prefix)
    local key = prefix .. "|" .. source
    local hit = cache[key]
    if hit ~= nil then
      return hit or nil
    end
    local attrs = attrs_of(source)
    if not attrs then
      cache[key] = false
      return nil
    end
    local name = "NoteeSyntax" .. prefix .. "_" .. source:gsub("[^%w]", "_")
    local copy = vim.deepcopy(attrs)
    copy.link = nil
    copy.nocombine = true
    vim.api.nvim_set_hl(0, name, copy)
    cache[key] = name
    return name
  end
  return wrapper
end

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

local function set_span(buf, row, scol, ecol, group, priority, raw_len)
  scol = math.max(0, math.min(scol, raw_len))
  ecol = math.max(0, math.min(ecol, raw_len))
  if ecol <= scol then
    return
  end
  vim.api.nvim_buf_set_extmark(buf, ns, row, scol, {
    end_col = ecol,
    hl_group = group,
    priority = priority,
  })
end

-- Reveal characters that markdown_inline may conceal on NoteE lines. With
-- `conceal = false` Neovim shows the original character with its real
-- highlight (a same-character conceal replacement would be drawn in the
-- `Conceal` group and override our token colors).
local function add_reveal_marks(buf, row, line, off, raw_len)
  local j = 1
  local len = #line
  while j <= len do
    local byte = line:byte(j)
    local ch = line:sub(j, j)
    if byte < 128 and CONCEAL_CHARS[ch] then
      local col = off + j - 1
      if col < raw_len then
        vim.api.nvim_buf_set_extmark(buf, ns, row, col, {
          end_col = col + 1,
          conceal = false,
          priority = CONCEAL_PRIORITY,
        })
      end
    end
    j = j + utf8_len(byte)
  end
end

local function paint_directive(buf, row, raw, wrapper)
  local line, off = strip_bom(raw, row)
  local raw_len = #raw
  if #line == 0 then
    return
  end
  local base = wrapper("Normal", "Base")
  if base then
    set_span(buf, row, off, off + #line, base, BASE_PRIORITY, raw_len)
  end
  add_reveal_marks(buf, row, line, off, raw_len)

  local body = line:sub(2)
  local ws = body:find("%s")
  local keyword = ws and body:sub(1, ws - 1) or body
  local name_end = 1 + #keyword
  local directive_group = wrapper("NoteeDirective", "Dir")
  if directive_group then
    set_span(buf, row, off, off + name_end, directive_group, TOKEN_PRIORITY, raw_len)
  end
  local string_group = wrapper("NoteeString", "Dir")
  local number_group = wrapper("NoteeNumber", "Dir")

  local i = name_end + 1
  local len = #line
  while i <= len do
    local byte = line:byte(i)
    if byte == 34 then -- double quote
      local start = i
      local j = i + 1
      local closed = false
      while j <= len do
        local b = line:byte(j)
        if b == 92 then -- backslash escape
          j = j + 1
          if j <= len then
            j = j + utf8_len(line:byte(j))
          end
        elseif b == 34 then
          j = j + 1
          closed = true
          break
        else
          j = j + utf8_len(b)
        end
      end
      local stop = closed and (j - 1) or len
      if string_group then
        set_span(buf, row, off + start - 1, off + stop, string_group, TOKEN_PRIORITY, raw_len)
      end
      i = closed and j or (len + 1)
    elseif byte >= 48 and byte <= 57 then
      local prev = i > 1 and line:byte(i - 1) or 0
      local is_ident = prev == 95
        or (prev >= 48 and prev <= 57)
        or (prev >= 65 and prev <= 90)
        or (prev >= 97 and prev <= 122)
      if is_ident then
        i = i + 1
      else
        local start = i
        local j = i
        while j <= len do
          local b = line:byte(j)
          if b >= 48 and b <= 57 then
            j = j + 1
          else
            break
          end
        end
        local nextb = j <= len and line:byte(j) or 0
        local next_ident = nextb == 95
          or (nextb >= 65 and nextb <= 90)
          or (nextb >= 97 and nextb <= 122)
        if next_ident then
          i = j
        else
          if number_group then
            set_span(
              buf,
              row,
              off + start - 1,
              off + j - 1,
              number_group,
              TOKEN_PRIORITY,
              raw_len
            )
          end
          i = j
        end
      end
    else
      i = i + utf8_len(byte)
    end
  end
end

local function skip_capture(name)
  if not name or name == "" then
    return true
  end
  local first = name:sub(1, 1)
  if first == "_" or first == "#" then
    return true
  end
  return name == "spell"
    or name == "nospell"
    or name == "none"
    or name == "conceal"
    or name == "conceal_lines"
end

-- Overwrite the given span in a sorted, non-overlapping segment list. Later
-- captures win, matching treesitter capture precedence, without relying on
-- Neovim's tie-breaking between overlapping extmarks.
local function add_segment(segments, s, e, name)
  if e <= s then
    return segments
  end
  local out = {}
  for _, seg in ipairs(segments) do
    if seg.e <= s or seg.s >= e then
      out[#out + 1] = seg
    else
      if seg.s < s then
        out[#out + 1] = { s = seg.s, e = s, name = seg.name }
      end
      if seg.e > e then
        out[#out + 1] = { s = e, e = seg.e, name = seg.name }
      end
    end
  end
  out[#out + 1] = { s = s, e = e, name = name }
  table.sort(out, function(a, b)
    if a.s == b.s then
      return a.e < b.e
    end
    return a.s < b.s
  end)
  return out
end

local function paint_python_block(buf, block, wrapper)
  local rows, raws, offs, lines = block.rows, block.raws, block.offs, block.lines
  local count = #rows
  if count == 0 then
    return
  end

  local base = wrapper("Normal", "Base")
  local segments = {}
  for i = 1, count do
    segments[i] = {}
    local raw = raws[i]
    local raw_len = #raw
    if base and raw_len > 0 then
      set_span(buf, rows[i], 0, raw_len, base, BASE_PRIORITY, raw_len)
    end
    add_reveal_marks(buf, rows[i], lines[i], offs[i], raw_len)
  end

  local code = table.concat(lines, "\n")
  local ok_parser, parser = pcall(vim.treesitter.get_string_parser, code, "python")
  local ok_parse, trees = false, nil
  if ok_parser and parser then
    ok_parse, trees = pcall(function()
      return parser:parse()
    end)
  end
  local tree = ok_parse and trees and trees[1]
  local ok_query, query = pcall(vim.treesitter.query.get, "python", "highlights")
  if tree and ok_query and query then
    pcall(function()
      for id, node in query:iter_captures(tree:root(), code) do
        local name = query.captures[id]
        if not skip_capture(name) then
          local group = wrapper("@" .. name .. ".python", "Py")
          if group then
            local sr, sc, er, ec = node:range()
            local first = math.max(0, math.min(sr, count - 1))
            local last = math.max(0, math.min(er, count - 1))
            for idx = first, last do
              local s = idx == sr and (offs[idx + 1] + sc) or 0
              local e = idx == er and (offs[idx + 1] + ec) or #raws[idx + 1]
              if idx == er and er > count - 1 then
                e = #raws[idx + 1]
              end
              if idx == sr and sr < 0 then
                s = 0
              end
              s = math.max(0, math.min(s, #raws[idx + 1]))
              e = math.max(0, math.min(e, #raws[idx + 1]))
              if e > s then
                segments[idx + 1] = add_segment(segments[idx + 1], s, e, group)
              end
            end
          end
        end
      end
    end)
  end

  for i = 1, count do
    local segs = segments[i]
    if #segs > 0 then
      table.sort(segs, function(a, b)
        return a.s < b.s
      end)
      local merged = {}
      for _, seg in ipairs(segs) do
        local last = merged[#merged]
        if last and last.name == seg.name and last.e == seg.s then
          last.e = seg.e
        else
          merged[#merged + 1] = { s = seg.s, e = seg.e, name = seg.name }
        end
      end
      for _, seg in ipairs(merged) do
        set_span(buf, rows[i], seg.s, seg.e, seg.name, TOKEN_PRIORITY, #raws[i])
      end
    end
  end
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

local function apply(buf)
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  local wrapper = make_style_resolver()
  local structure = scan(lines)

  for _, item in ipairs(structure.directives) do
    paint_directive(buf, item.row, item.raw, wrapper)
  end
  for _, item in ipairs(structure.blocks) do
    paint_python_block(buf, item, wrapper)
  end
end

local function cancel_timer(buf)
  local timer = timers[buf]
  if timer then
    timers[buf] = nil
    if not timer:is_closing() then
      timer:stop()
      timer:close()
    end
  end
end

local function schedule_refresh(buf, delay)
  cancel_timer(buf)
  local timer = uv().new_timer()
  timers[buf] = timer
  timer:start(
    delay,
    0,
    vim.schedule_wrap(function()
      if timers[buf] == timer then
        timers[buf] = nil
      end
      if not timer:is_closing() then
        timer:close()
      end
      if vim.api.nvim_buf_is_valid(buf) and vim.api.nvim_buf_is_loaded(buf) then
        apply(buf)
      end
    end)
  )
end

function M.refresh(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  cancel_timer(buf)
  apply(buf)
end

local colorscheme_hooked = false

function M.attach(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  if vim.b[buf].notee_syntax_attached then
    M.refresh(buf)
    return
  end
  vim.b[buf].notee_syntax_attached = true
  if not colorscheme_hooked then
    colorscheme_hooked = true
    vim.api.nvim_create_autocmd("ColorScheme", {
      group = vim.api.nvim_create_augroup("NoteESyntaxColorscheme", { clear = true }),
      callback = function()
        for _, candidate in ipairs(vim.api.nvim_list_bufs()) do
          if
            vim.api.nvim_buf_is_valid(candidate)
            and vim.api.nvim_buf_is_loaded(candidate)
            and vim.b[candidate].notee_syntax_attached
          then
            M.refresh(candidate)
          end
        end
      end,
      desc = "NoteE: refresh syntax highlight colors after colorscheme change",
    })
  end
  local group = vim.api.nvim_create_augroup("NoteeSyntaxBuf" .. buf, { clear = true })
  vim.api.nvim_create_autocmd({ "TextChanged", "TextChangedI" }, {
    group = group,
    buffer = buf,
    callback = function()
      schedule_refresh(buf, 60)
    end,
    desc = "NoteE: refresh syntax highlighting (debounced)",
  })
  vim.api.nvim_create_autocmd({ "InsertLeave", "BufWritePost", "BufReadPost" }, {
    group = group,
    buffer = buf,
    callback = function()
      M.refresh(buf)
    end,
    desc = "NoteE: refresh syntax highlighting",
  })
  vim.api.nvim_create_autocmd({ "BufWipeout", "BufDelete" }, {
    group = group,
    buffer = buf,
    callback = function()
      cancel_timer(buf)
      vim.schedule(function()
        pcall(vim.api.nvim_del_augroup_by_id, group)
      end)
    end,
    desc = "NoteE: clean up syntax highlighting",
  })
  M.refresh(buf)
end

return M
