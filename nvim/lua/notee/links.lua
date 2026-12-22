local M = {}

local ns = vim.api.nvim_create_namespace("notee_links")
local cache = {}
local preview = { win = nil, buf = nil }
local backlinks = { win = nil, buf = nil }

local function cfg()
  return require("notee").config
end

local function uv()
  return vim.uv or vim.loop
end

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function normalize(path)
  if not path or path == "" then
    return path
  end
  return vim.fs.normalize(vim.fn.fnamemodify(path, ":p"))
end

local function realpath(path)
  if not path or path == "" then
    return path
  end
  return uv().fs_realpath(path) or normalize(path)
end

function M.find_vault(path)
  if not path or path == "" then
    return nil
  end
  local dir = vim.fs.dirname(normalize(path))
  while dir and dir ~= "" do
    if uv().fs_stat(dir .. "/.notee") then
      return dir
    end
    local parent = vim.fs.dirname(dir)
    if not parent or parent == dir then
      break
    end
    dir = parent
  end
  return nil
end

local function title_from_lines(lines)
  local in_code = false
  local in_fence = false
  local fence_char = nil
  for _, line in ipairs(lines) do
    if in_code then
      if line:match("^@end%s*$") then
        in_code = false
      end
    elseif in_fence then
      local t = trim(line)
      if (fence_char == "`" and t:match("^```")) or (fence_char == "~" and t:match("^~~~")) then
        in_fence = false
      end
    else
      local t = trim(line)
      if t:match("^```") or t:match("^~~~") then
        in_fence = true
        fence_char = t:sub(1, 1)
      elseif t == "@py" then
        in_code = true
      elseif t:sub(1, 1) == "@" then
        -- file-level directive; not title text
      elseif t ~= "" then
        if t:sub(1, 2) == "\\@" then
          t = "@" .. t:sub(3)
        end
        local heading = t:match("^#+%s+(.+)$")
        if heading then
          t = trim(heading)
        end
        if t ~= "" then
          return t
        end
      end
    end
  end
  return nil
end

local function unescape_value(value)
  return (value:gsub("\\(.)", function(ch)
    if ch == "n" then
      return "\n"
    elseif ch == "t" then
      return "\t"
    end
    return ch
  end))
end

-- Extract `collection=...` from the last `@property` directive outside code
-- fences and @py blocks. Mirrors the NoteE parser's quoting rules enough for
-- stats/tabs; the Rust core remains the source of truth for queries.
local function property_collection(lines)
  local in_code = false
  local in_fence = false
  local fence_char = nil
  local collection = nil
  for _, line in ipairs(lines) do
    if in_code then
      if line:match("^@end%s*$") then
        in_code = false
      end
    elseif in_fence then
      local t = trim(line)
      if (fence_char == "`" and t:match("^```")) or (fence_char == "~" and t:match("^~~~")) then
        in_fence = false
      end
    else
      local t = trim(line)
      if t:match("^```") or t:match("^~~~") then
        in_fence = true
        fence_char = t:sub(1, 1)
      elseif t == "@py" then
        in_code = true
      else
        local rest = t:match("^@property%s+(.+)$")
        if rest then
          local i = 1
          while i <= #rest do
            while i <= #rest and (rest:sub(i, i):match("%s") or rest:sub(i, i) == ",") do
              i = i + 1
            end
            local key_start = i
            while i <= #rest and not rest:sub(i, i):match("[=%s,]") do
              i = i + 1
            end
            local key = rest:sub(key_start, i - 1)
            if rest:sub(i, i) == "=" then
              i = i + 1
              local value = ""
              if rest:sub(i, i) == '"' then
                i = i + 1
                local buf = {}
                while i <= #rest do
                  local ch = rest:sub(i, i)
                  if ch == "\\" and i < #rest then
                    table.insert(buf, rest:sub(i, i + 1))
                    i = i + 2
                  elseif ch == '"' then
                    break
                  else
                    table.insert(buf, ch)
                    i = i + 1
                  end
                end
                if rest:sub(i, i) == '"' then
                  i = i + 1
                end
                value = unescape_value(table.concat(buf))
              else
                local value_start = i
                while i <= #rest and not rest:sub(i, i):match("[%s,]") do
                  i = i + 1
                end
                value = rest:sub(value_start, i - 1)
              end
              if key == "collection" then
                collection = value
              end
            elseif key ~= "" then
              -- bare token without '=': parser would reject it; ignore for index.
            end
          end
        end
      end
    end
  end
  return collection
end

local function scan_dir(dir, out)
  for name, kind in vim.fs.dir(dir) do
    if name:sub(1, 1) ~= "." and name ~= "node_modules" and name ~= "target" then
      local full = dir .. "/" .. name
      if kind == "directory" then
        scan_dir(full, out)
      elseif kind == "file" and name:lower():match("%.md$") then
        table.insert(out, full)
      end
    end
  end
end

local function build_index(root)
  local paths = {}
  scan_dir(root, paths)
  local notes = {}
  local by_stem = {}
  local by_title = {}
  for _, path in ipairs(paths) do
    local ok, lines = pcall(vim.fn.readfile, path)
    if ok then
      local stem = vim.fn.fnamemodify(path, ":t:r")
      local title = title_from_lines(lines) or stem
      local entry = {
        path = path,
        stem = stem,
        title = title,
        collection = property_collection(lines),
      }
      table.insert(notes, entry)
      local stem_key = stem:lower()
      local title_key = title:lower()
      by_stem[stem_key] = by_stem[stem_key] or {}
      table.insert(by_stem[stem_key], entry)
      by_title[title_key] = by_title[title_key] or {}
      table.insert(by_title[title_key], entry)
    end
  end
  return {
    time = uv().now(),
    notes = notes,
    by_stem = by_stem,
    by_title = by_title,
  }
end

local function get_index(root)
  local key = normalize(root)
  local now = uv().now()
  local entry = cache[key]
  if entry and now - entry.time < 5000 then
    return entry
  end
  entry = build_index(key)
  cache[key] = entry
  return entry
end

function M.index_for(root)
  return get_index(root)
end

function M.invalidate()
  cache = {}
end

local function loaded_buffer_for(path)
  local target = normalize(path)
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(buf) then
      local name = vim.api.nvim_buf_get_name(buf)
      if name ~= "" and normalize(name) == target then
        return buf
      end
    end
  end
  return nil
end

local function lines_for(path)
  local buf = loaded_buffer_for(path)
  if buf then
    return vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  end
  local ok, lines = pcall(vim.fn.readfile, path)
  if ok then
    return lines
  end
  return {}
end

function M.lines_for(path)
  return lines_for(path)
end

function M.headings_from_lines(lines)
  local out, seen = {}, {}
  for _, line in ipairs(lines) do
    local h = line:match("^%s*#+%s+(.-)%s*#*%s*$")
    if h then
      h = trim(h)
      if h ~= "" and not seen[h] then
        seen[h] = true
        table.insert(out, h)
      end
    end
  end
  return out
end

local function parse_link(inner)
  local raw = trim(inner)
  local target_part = raw
  local pipe = raw:find("|", 1, true)
  if pipe then
    target_part = trim(raw:sub(1, pipe - 1))
  end
  local name, anchor = target_part, nil
  local hash = target_part:find("#", 1, true)
  if hash then
    name = trim(target_part:sub(1, hash - 1))
    anchor = trim(target_part:sub(hash + 1))
    if anchor == "" then
      anchor = nil
    end
  end
  return { raw = raw, target = name, anchor = anchor }
end

local function link_label(link)
  if link.target == "" and link.anchor then
    return "#" .. link.anchor
  end
  return link.target
end

local function link_span_at(buf, row0, col0)
  local line = vim.api.nvim_buf_get_lines(buf, row0, row0 + 1, false)[1]
  if not line then
    return nil
  end
  local init = 1
  while true do
    local s, e = line:find("%[%[.-%]%]", init)
    if not s then
      return nil
    end
    if col0 >= s - 1 and col0 < e then
      local link = parse_link(line:sub(s + 2, e - 2))
      link.line = line
      link.start_col = s - 1
      link.end_col = e
      return link
    end
    init = e + 1
  end
end

local function find_heading(lines, anchor)
  if not anchor or anchor == "" then
    return nil
  end
  for i, line in ipairs(lines) do
    local h = line:match("^%s*#+%s+(.-)%s*#*%s*$")
    if h then
      h = trim(h)
      if h == anchor then
        return i
      end
    end
  end
  return nil
end

local function resolve(root, from_path, link)
  if not root then
    return { status = "broken" }
  end
  local index = get_index(root)
  if link.target == "" then
    local lines = lines_for(from_path)
    local stem = vim.fn.fnamemodify(from_path, ":t:r")
    local entry = {
      path = normalize(from_path),
      stem = stem,
      title = title_from_lines(lines) or stem,
    }
    if link.anchor then
      local lnum = find_heading(lines, link.anchor)
      if lnum then
        return {
          status = "ok",
          local_path = from_path,
          entry = entry,
          heading = link.anchor,
          heading_line = lnum,
          heading_missing = false,
        }
      end
      return { status = "broken", reason = "heading" }
    end
    return { status = "broken" }
  end

  local target_key = link.target:lower()
  local candidates = index.by_stem[target_key]
  if not candidates or #candidates == 0 then
    candidates = index.by_title[target_key]
  end
  if not candidates or #candidates == 0 then
    return { status = "broken" }
  end
  if #candidates > 1 then
    return { status = "ambiguous", matches = candidates }
  end
  local entry = candidates[1]
  local result = { status = "ok", entry = entry }
  if link.anchor then
    local lines = lines_for(entry.path)
    result.heading = link.anchor
    result.heading_line = find_heading(lines, link.anchor)
    result.heading_missing = result.heading_line == nil
  end
  return result
end

local function context_at_cursor(buf)
  if not buf or not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  if vim.api.nvim_get_current_buf() ~= buf then
    return nil
  end
  local cursor = vim.api.nvim_win_get_cursor(0)
  local link = link_span_at(buf, cursor[1] - 1, cursor[2])
  if not link then
    return nil
  end
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  return {
    buf = buf,
    link = link,
    resolved = resolve(root, note_path, link),
    root = root,
    note_path = note_path,
  }
end

function M.link_at_cursor(buf)
  local ctx = context_at_cursor(buf or vim.api.nvim_get_current_buf())
  if not ctx then
    return nil
  end
  return { link = ctx.link, resolved = ctx.resolved }
end

function M.attach(_buf) end

function M.refresh(buf)
  if not buf or not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return
  end
  local root = vim.b[buf].notee_root
  local from_path = vim.api.nvim_buf_get_name(buf)
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  for row0, line in ipairs(lines) do
    local init = 1
    while true do
      local s, e = line:find("%[%[.-%]%]", init)
      if not s then
        break
      end
      local link = parse_link(line:sub(s + 2, e - 2))
      local res = resolve(root, from_path, link)
      local hl = (res.status == "ok" and not res.heading_missing) and "NoteeLink"
        or "NoteeLinkBroken"
      pcall(vim.api.nvim_buf_set_extmark, buf, ns, row0 - 1, s - 1, {
        end_col = e,
        hl_group = hl,
        priority = 200,
      })
      init = e + 1
    end
  end
end

function M.update_hover(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return
  end
  if vim.fn.mode() ~= "n" then
    return
  end
  local ctx = context_at_cursor(buf)
  local text, hl = nil, "Comment"
  if ctx then
    local link = ctx.link
    local res = ctx.resolved
    if res.status == "ok" then
      local title = (res.entry and res.entry.title) or "笔记"
      local path = res.local_path or (res.entry and res.entry.path)
      local lines = lines_for(path)
      local preview_lines = {}
      local skipped_title = false
      for _, line in ipairs(lines) do
        local t = trim(line)
        if t ~= "" and t:sub(1, 1) ~= "@" then
          local clean = trim(t:gsub("^#+%s*", ""))
          if not skipped_title and clean == title then
            skipped_title = true
          else
            if #clean > 60 then
              clean = clean:sub(1, 59) .. "…"
            end
            table.insert(preview_lines, clean)
            if #preview_lines >= 2 then
              break
            end
          end
        end
      end
      local suffix = #preview_lines > 0 and (" · " .. table.concat(preview_lines, " · ")) or ""
      text = ("NoteE [[%s]] → %s%s"):format(link_label(link), title, suffix)
      if res.heading_missing then
        text = text .. (" · 找不到标题 `#%s`"):format(res.heading or "")
        hl = "WarningMsg"
      end
    elseif res.status == "ambiguous" then
      local names = {}
      for i, entry in ipairs(res.matches) do
        if i > 3 then
          break
        end
        table.insert(names, vim.fn.fnamemodify(entry.path, ":t"))
      end
      text = ("NoteE [[%s]] → 匹配到多篇笔记：%s"):format(
        link_label(link),
        table.concat(names, ", ")
      )
      hl = "WarningMsg"
    else
      text = ("NoteE [[%s]] → 目标不存在，按 n 新建"):format(link_label(link))
      hl = "WarningMsg"
    end
    if #text > 240 then
      text = text:sub(1, 239) .. "…"
    end
  end
  local last = vim.b[buf].notee_hover or ""
  local echo_hover = cfg().echo_hover
  local changed = false
  if text then
    vim.b[buf].notee_hover = text
    if text ~= last then
      changed = true
      if echo_hover then
        vim.api.nvim_echo({ { text, hl } }, false, {})
      end
    end
  elseif last ~= "" then
    vim.b[buf].notee_hover = ""
    changed = true
    if echo_hover then
      vim.api.nvim_echo({ { "" } }, false, {})
    end
  end
  if changed then
    pcall(function()
      require("lualine").refresh({ place = { "statusline" } })
    end)
  end
end

local function jump_to(path, lnum)
  local target = normalize(path)
  local current = normalize(vim.api.nvim_buf_get_name(0))
  vim.cmd("normal! m'")
  if target ~= current then
    vim.cmd("hide edit " .. vim.fn.fnameescape(target))
  end
  vim.api.nvim_win_set_cursor(0, { math.max(1, lnum or 1), 0 })
  pcall(vim.cmd, "normal! zz")
end

function M.jump_at_cursor(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local ctx = context_at_cursor(buf)
  if not ctx then
    return false
  end
  local res = ctx.resolved
  if res.status == "ambiguous" then
    vim.api.nvim_echo(
      { { ("NoteE: `[[%s]]` 匹配到多篇笔记，无法跳转"):format(link_label(ctx.link)), "WarningMsg" } },
      true,
      {}
    )
    return true
  end
  if res.status ~= "ok" then
    vim.api.nvim_echo(
      { { ("NoteE: `[[%s]]` 目标不存在，按 n 新建"):format(link_label(ctx.link)), "WarningMsg" } },
      true,
      {}
    )
    return true
  end
  local path = res.local_path or (res.entry and res.entry.path)
  if not path then
    return true
  end
  if res.heading then
    local lines = lines_for(path)
    local lnum = res.heading_line or find_heading(lines, res.heading)
    if not lnum then
      vim.api.nvim_echo(
        { { ("NoteE: 找不到标题 `#%s`"):format(res.heading), "WarningMsg" } },
        true,
        {}
      )
      return true
    end
    jump_to(path, lnum)
  else
    jump_to(path, 1)
  end
  return true
end

local function close_preview()
  local win, buf = preview.win, preview.buf
  preview.win, preview.buf = nil, nil
  if win and vim.api.nvim_win_is_valid(win) then
    pcall(vim.api.nvim_win_close, win, true)
  end
  if buf and vim.api.nvim_buf_is_valid(buf) then
    pcall(vim.api.nvim_buf_delete, buf, { force = true })
  end
end

local function close_backlinks()
  local win, buf = backlinks.win, backlinks.buf
  backlinks.win, backlinks.buf = nil, nil
  if win and vim.api.nvim_win_is_valid(win) then
    pcall(vim.api.nvim_win_close, win, true)
  end
  if buf and vim.api.nvim_buf_is_valid(buf) then
    pcall(vim.api.nvim_buf_delete, buf, { force = true })
  end
end

function M.close_floats()
  close_preview()
  close_backlinks()
end

local function open_float(buf, title, lines, filetype, max_width_ratio, max_height_ratio, cap_width)
  vim.bo[buf].modifiable = true
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
  if filetype then
    vim.bo[buf].filetype = filetype
  end
  local max_width = math.max(20, math.min(vim.o.columns - 4, math.floor(vim.o.columns * max_width_ratio), cap_width))
  local max_height = math.max(3, math.min(vim.o.lines - 4, math.floor(vim.o.lines * max_height_ratio)))
  local height = math.max(1, math.min(#lines, max_height))
  local width = math.min(max_width, math.max(20, vim.o.columns - 4))
  local row = math.max(0, math.floor((vim.o.lines - height) / 2) - 1)
  local col = math.max(0, math.floor((vim.o.columns - width) / 2))
  return vim.api.nvim_open_win(buf, true, {
    relative = "editor",
    width = width,
    height = height,
    row = row,
    col = col,
    border = "rounded",
    title = title,
    title_pos = "center",
    style = "minimal",
  })
end

function M.preview_at_cursor(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local ctx = context_at_cursor(buf)
  if not ctx then
    return false
  end
  local res = ctx.resolved
  if res.status == "ambiguous" then
    vim.api.nvim_echo(
      { { ("NoteE: `[[%s]]` 匹配到多篇笔记，无法预览"):format(link_label(ctx.link)), "WarningMsg" } },
      true,
      {}
    )
    return true
  end
  if res.status ~= "ok" then
    vim.api.nvim_echo(
      { { ("NoteE: `[[%s]]` 目标不存在，按 n 新建"):format(link_label(ctx.link)), "WarningMsg" } },
      true,
      {}
    )
    return true
  end
  local path = res.local_path or (res.entry and res.entry.path)
  local lines = lines_for(path)
  if #lines == 0 then
    lines = { "(空笔记)" }
  end
  local max_lines = cfg().preview_lines or 60
  local truncated = #lines > max_lines
  if truncated then
    lines = vim.list_slice(lines, 1, max_lines)
  end
  local display_lines = vim.deepcopy(lines)
  if truncated then
    table.insert(display_lines, "")
    table.insert(display_lines, "… (truncated; open the note to see more)")
  end
  close_preview()
  local pbuf = vim.api.nvim_create_buf(false, true)
  vim.bo[pbuf].buftype = "nofile"
  vim.bo[pbuf].bufhidden = "wipe"
  vim.bo[pbuf].swapfile = false
  vim.bo[pbuf].modifiable = false
  local title = (res.entry and res.entry.title) or vim.fn.fnamemodify(path, ":t:r")
  local win = open_float(pbuf, " NoteE · " .. title .. " ", display_lines, "markdown", 0.8, 0.7, 110)
  preview.win, preview.buf = win, pbuf
  vim.wo[win].wrap = true
  vim.wo[win].linebreak = true
  vim.wo[win].number = false
  vim.wo[win].relativenumber = false
  vim.wo[win].signcolumn = "no"
  vim.keymap.set("n", "q", close_preview, { buffer = pbuf, nowait = true, desc = "NoteE: 关闭预览" })
  vim.keymap.set("n", "<Esc>", close_preview, { buffer = pbuf, nowait = true, desc = "NoteE: 关闭预览" })
  if res.heading then
    local lnum = res.heading_line or find_heading(display_lines, res.heading)
    if lnum and lnum <= #display_lines then
      pcall(vim.api.nvim_win_set_cursor, win, { lnum, 0 })
    elseif res.heading_missing then
      vim.api.nvim_echo(
        { { ("NoteE: 找不到标题 `#%s`"):format(res.heading), "WarningMsg" } },
        true,
        {}
      )
    end
  end
  return true
end

local function collect_backlinks(note_path, root)
  local index = get_index(root)
  local target_real = realpath(note_path)
  local all = {}
  local seen = {}
  for _, entry in ipairs(index.notes) do
    table.insert(all, entry.path)
    seen[normalize(entry.path)] = true
  end
  local current_norm = normalize(note_path)
  if not seen[current_norm] then
    table.insert(all, note_path)
  end
  local entries = {}
  for _, src_path in ipairs(all) do
    local lines = lines_for(src_path)
    for i, line in ipairs(lines) do
      local init = 1
      while true do
        local s, e = line:find("%[%[.-%]%]", init)
        if not s then
          break
        end
        local link = parse_link(line:sub(s + 2, e - 2))
        local res = resolve(root, src_path, link)
        if res.status == "ok" and normalize(src_path) ~= current_norm then
          local dest = res.local_path or (res.entry and res.entry.path)
          if dest and realpath(dest) == target_real then
            table.insert(entries, {
              source = src_path,
              lnum = i,
              line = trim(line),
            })
          end
        end
        init = e + 1
      end
    end
  end
  table.sort(entries, function(a, b)
    if a.source == b.source then
      return a.lnum < b.lnum
    end
    return a.source < b.source
  end)
  return entries
end

-- Vault-wide wikilink statistics, grouped by collection.
function M.link_stats(root)
  local index = get_index(root)
  local stats = {
    root = normalize(root),
    notes = #index.notes,
    links = 0,
    resolved = 0,
    broken = 0,
    ambiguous = 0,
    missing_heading = 0,
    orphans = 0,
    collections = {},
    broken_links = {},
  }
  local by_collection = {}
  local function collection_stats(name)
    local key = name or ""
    local entry = by_collection[key]
    if not entry then
      entry = {
        name = key,
        notes = 0,
        links = 0,
        broken = 0,
        ambiguous = 0,
        missing_heading = 0,
      }
      by_collection[key] = entry
    end
    return entry
  end
  local inbound = {}
  for _, note in ipairs(index.notes) do
    local cstats = collection_stats(note.collection)
    cstats.notes = cstats.notes + 1
    for lnum, line in ipairs(lines_for(note.path)) do
      local init = 1
      while true do
        local s, e = line:find("%[%[.-%]%]", init)
        if not s then
          break
        end
        local link = parse_link(line:sub(s + 2, e - 2))
        stats.links = stats.links + 1
        cstats.links = cstats.links + 1
        local res = resolve(root, note.path, link)
        if res.status == "ok" then
          stats.resolved = stats.resolved + 1
          if res.heading_missing then
            stats.missing_heading = stats.missing_heading + 1
            cstats.missing_heading = cstats.missing_heading + 1
          end
          local dest = res.local_path or (res.entry and res.entry.path)
          if dest then
            local key = normalize(dest)
            if key ~= normalize(note.path) then
              inbound[key] = (inbound[key] or 0) + 1
            end
          end
        elseif res.status == "ambiguous" then
          stats.ambiguous = stats.ambiguous + 1
          cstats.ambiguous = cstats.ambiguous + 1
        else
          stats.broken = stats.broken + 1
          cstats.broken = cstats.broken + 1
          if res.reason == "heading" then
            stats.missing_heading = stats.missing_heading + 1
            cstats.missing_heading = cstats.missing_heading + 1
          end
          table.insert(stats.broken_links, {
            source = note.path,
            lnum = lnum,
            label = link_label(link),
            target = link.target,
            anchor = link.anchor,
          })
        end
        init = e + 1
      end
    end
  end
  for _, note in ipairs(index.notes) do
    if (inbound[normalize(note.path)] or 0) == 0 then
      stats.orphans = stats.orphans + 1
    end
  end
  for _, cstats in pairs(by_collection) do
    table.insert(stats.collections, cstats)
  end
  table.sort(stats.collections, function(a, b)
    if (a.name == "") ~= (b.name == "") then
      return a.name ~= ""
    end
    return a.name < b.name
  end)
  table.sort(stats.broken_links, function(a, b)
    if a.source == b.source then
      return a.lnum < b.lnum
    end
    return a.source < b.source
  end)
  return stats
end

local function display_pad(s, width)
  local w = vim.fn.strdisplaywidth(s)
  if w >= width then
    return s
  end
  return s .. string.rep(" ", width - w)
end

local function relative_to_root(root, path)
  local nr = normalize(root):gsub("/$", "")
  local np = normalize(path)
  if np:sub(1, #nr + 1) == nr .. "/" then
    return np:sub(#nr + 2)
  end
  return np
end

function M.open_stats(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  if not root then
    vim.api.nvim_echo({ { "NoteE: 当前 buffer 不在 NoteE 笔记库内", "WarningMsg" } }, true, {})
    return false
  end
  local stats = M.link_stats(root)
  local lines = {
    ("笔记 %d · 链接 %d · 已解析 %d · 坏链 %d · 多义 %d · 缺标题 %d · 孤儿 %d"):format(
      stats.notes,
      stats.links,
      stats.resolved,
      stats.broken,
      stats.ambiguous,
      stats.missing_heading,
      stats.orphans
    ),
    "",
    "按合集",
  }
  local name_width = 8
  for _, cstats in ipairs(stats.collections) do
    local name = cstats.name == "" and "（未收纳）" or cstats.name
    name_width = math.max(name_width, vim.fn.strdisplaywidth(name) + 2)
  end
  for _, cstats in ipairs(stats.collections) do
    local name = cstats.name == "" and "（未收纳）" or cstats.name
    table.insert(
      lines,
      ("  %s%d 篇   %d 链接   坏链 %d   多义 %d   缺标题 %d"):format(
        display_pad(name, name_width),
        cstats.notes,
        cstats.links,
        cstats.broken,
        cstats.ambiguous,
        cstats.missing_heading
      )
    )
  end
  if #stats.collections == 0 then
    table.insert(lines, "  （空库）")
  end
  table.insert(lines, "")
  table.insert(lines, "坏链（Enter 跳到来源行）")
  local broken_rows = {}
  if #stats.broken_links == 0 then
    table.insert(lines, "  （没有坏链）")
  else
    for _, entry in ipairs(stats.broken_links) do
      table.insert(
        lines,
        ("  %s:%d  [[%s]]"):format(relative_to_root(root, entry.source), entry.lnum, entry.label)
      )
      broken_rows[#lines] = entry
    end
  end
  table.insert(lines, "")
  table.insert(lines, "q / Esc 关闭")

  close_preview()
  close_backlinks()
  local sbuf = vim.api.nvim_create_buf(false, true)
  vim.bo[sbuf].buftype = "nofile"
  vim.bo[sbuf].bufhidden = "wipe"
  vim.bo[sbuf].swapfile = false
  vim.bo[sbuf].modifiable = false
  local win = open_float(
    sbuf,
    (" NoteE 链接统计 · %s "):format(vim.fn.fnamemodify(root, ":~:.")),
    lines,
    nil,
    0.8,
    0.75,
    110
  )
  vim.wo[win].wrap = false
  vim.wo[win].number = false
  vim.wo[win].relativenumber = false
  vim.wo[win].signcolumn = "no"
  local function close()
    if vim.api.nvim_win_is_valid(win) then
      pcall(vim.api.nvim_win_close, win, true)
    end
  end
  vim.keymap.set("n", "q", close, { buffer = sbuf, nowait = true, desc = "NoteE: 关闭链接统计" })
  vim.keymap.set("n", "<Esc>", close, { buffer = sbuf, nowait = true, desc = "NoteE: 关闭链接统计" })
  vim.keymap.set("n", "<CR>", function()
    local lnum = vim.api.nvim_win_get_cursor(0)[1]
    local entry = broken_rows[lnum]
    if not entry then
      return
    end
    vim.schedule(function()
      close()
      jump_to(entry.source, entry.lnum)
    end)
  end, { buffer = sbuf, nowait = true, desc = "NoteE: 跳到坏链来源" })
  return true
end

local function open_backlinks(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  if not root or note_path == "" then
    vim.api.nvim_echo({ { "NoteE: 当前 buffer 不是 NoteE 笔记", "WarningMsg" } }, true, {})
    return
  end
  local entries = collect_backlinks(note_path, root)
  local lines = {}
  for idx, entry in ipairs(entries) do
    local rel = vim.fn.fnamemodify(entry.source, ":~:.")
    local context = entry.line
    if #context > 90 then
      context = context:sub(1, 89) .. "…"
    end
    table.insert(lines, ("%2d. %s:%d  %s"):format(idx, rel, entry.lnum, context))
  end
  if #lines == 0 then
    lines = { "(没有反向链接)" }
  end
  table.insert(lines, "")
  table.insert(lines, "j/k 选择 · Enter 跳转 · q 关闭")
  local note_title = title_from_lines(lines_for(note_path)) or vim.fn.fnamemodify(note_path, ":t:r")
  close_backlinks()
  local bbuf = vim.api.nvim_create_buf(false, true)
  vim.bo[bbuf].buftype = "nofile"
  vim.bo[bbuf].bufhidden = "wipe"
  vim.bo[bbuf].swapfile = false
  vim.bo[bbuf].modifiable = false
  local win = open_float(
    bbuf,
    (" NoteE 反向链接 · %s · %d "):format(note_title, #entries),
    lines,
    "notee-backlinks",
    0.6,
    0.5,
    100
  )
  backlinks.win, backlinks.buf = win, bbuf
  vim.wo[win].wrap = false
  vim.wo[win].number = false
  vim.wo[win].relativenumber = false
  vim.wo[win].signcolumn = "no"

  local function close()
    close_backlinks()
  end
  vim.keymap.set("n", "q", close, { buffer = bbuf, nowait = true, desc = "NoteE: 关闭反向链接" })
  vim.keymap.set("n", "<Esc>", close, { buffer = bbuf, nowait = true, desc = "NoteE: 关闭反向链接" })
  vim.keymap.set("n", "<C-b>", close, { buffer = bbuf, nowait = true, desc = "NoteE: 关闭反向链接" })
  vim.keymap.set("n", "<CR>", function()
    local lnum = vim.api.nvim_win_get_cursor(0)[1]
    local entry = entries[lnum]
    if not entry then
      return
    end
    vim.schedule(function()
      close_backlinks()
      jump_to(entry.source, entry.lnum)
    end)
  end, { buffer = bbuf, nowait = true, desc = "NoteE: 跳到反向链接" })
end

function M.toggle_backlinks(buf)
  if backlinks.win and vim.api.nvim_win_is_valid(backlinks.win) then
    close_backlinks()
    return
  end
  open_backlinks(buf or vim.api.nvim_get_current_buf())
end

function M.create_from_cursor(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local ctx = context_at_cursor(buf)
  if not ctx then
    return false
  end
  local res = ctx.resolved
  if res.status == "ok" then
    return false
  end
  if res.status == "ambiguous" then
    vim.api.nvim_echo(
      { { ("NoteE: `[[%s]]` 匹配到多篇笔记，不能新建"):format(link_label(ctx.link)), "WarningMsg" } },
      true,
      {}
    )
    return true
  end
  local target = ctx.link.target
  if not target or target == "" then
    vim.api.nvim_echo({ { "NoteE: 本地标题链接无法新建笔记", "WarningMsg" } }, true, {})
    return true
  end
  local safe = target:gsub("[/\\]", "-"):gsub("%s+", " "):gsub("^%.+", "")
  safe = trim(safe)
  if safe == "" then
    vim.api.nvim_echo({ { "NoteE: 链接目标无效", "WarningMsg" } }, true, {})
    return true
  end
  local root = ctx.root
  if not root then
    vim.api.nvim_echo({ { "NoteE: 找不到笔记库根目录", "WarningMsg" } }, true, {})
    return true
  end
  local path = normalize(root .. "/" .. safe .. ".md")
  if uv().fs_stat(path) then
    vim.api.nvim_echo(
      { { ("NoteE: 文件已存在：%s"):format(path), "WarningMsg" } },
      true,
      {}
    )
    return true
  end
  local index = get_index(root)
  local collections, seen_collections = {}, {}
  for _, entry in ipairs(index.notes) do
    if entry.collection and entry.collection ~= "" and not seen_collections[entry.collection] then
      seen_collections[entry.collection] = true
      table.insert(collections, entry.collection)
    end
  end
  table.sort(collections)
  local options = { "（不归类，放未收纳）" }
  for _, name in ipairs(collections) do
    table.insert(options, name)
  end
  table.insert(options, "＋ 新建合集…")

  local function finish(collection)
    if collection == nil then
      return
    end
    local lines
    local title_line
    if collection ~= "" then
      local escaped = collection:gsub("\\", "\\\\"):gsub('"', '\\"')
      lines = { ('@property collection="%s"'):format(escaped), "", "# " .. target, "" }
      title_line = 3
    else
      lines = { "# " .. target, "" }
      title_line = 1
    end
    local ok, err = pcall(vim.fn.writefile, lines, path)
    if not ok then
      vim.api.nvim_echo(
        { { ("NoteE: 创建笔记失败：%s"):format(tostring(err)), "ErrorMsg" } },
        true,
        {}
      )
      return
    end
    M.invalidate()
    jump_to(path, title_line)
    vim.api.nvim_echo(
      { { ("NoteE: 已创建 %s"):format(vim.fn.fnamemodify(path, ":~:.")), "Comment" } },
      false,
      {}
    )
  end

  local function ask_new_collection()
    vim.ui.input({ prompt = "新合集名：" }, function(input)
      if input == nil then
        return
      end
      local name = trim(input)
      if name == "" then
        return
      end
      finish(name)
    end)
  end

  vim.ui.select(options, {
    prompt = ("为 `[[%s]]` 选择合集："):format(target),
  }, function(choice, idx)
    if choice == nil then
      return
    end
    if idx == #options then
      ask_new_collection()
    elseif idx == 1 then
      finish("")
    else
      finish(choice)
    end
  end)
  return true
end

function M.line_links(buf, row0)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return {}
  end
  local line = vim.api.nvim_buf_get_lines(buf, row0, row0 + 1, false)[1]
  if not line then
    return {}
  end
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  if not root then
    return {}
  end
  local out = {}
  local init = 1
  while true do
    local s, e = line:find("%[%[.-%]%]", init)
    if not s then
      break
    end
    local link = parse_link(line:sub(s + 2, e - 2))
    table.insert(out, {
      start_col = s - 1,
      end_col = e,
      link = link,
      resolved = resolve(root, note_path, link),
    })
    init = e + 1
  end
  return out
end

local function marksman_quoted_values(message)
  local out = {}
  for q in message:gmatch("'([^']*)'") do
    local t = trim(q):lower()
    if t ~= "" then
      table.insert(out, t)
    end
  end
  return out
end

local function drop_marksman_diagnostic(buf, d)
  local msg = d.message or ""
  if not msg:match("^Link to non%-existent") then
    return false
  end
  local row0 = d.range and d.range.start and d.range.start.line
  if not row0 then
    return false
  end
  local quoted = marksman_quoted_values(msg)
  for _, item in ipairs(M.line_links(buf, row0)) do
    local res = item.resolved
    if res.status == "ok" and not res.heading_missing then
      local target = trim(item.link.target or ""):lower()
      local anchor = (item.link.anchor or ""):lower()
      for _, q in ipairs(quoted) do
        if (target ~= "" and target == q) or (anchor ~= "" and anchor == q) then
          return true
        end
      end
    end
  end
  return false
end

--- Drop Marksman's "Link to non-existent ..." diagnostics for links that NoteE
--- resolves (e.g. `[[guide #heading]]` with a space, or title-fallback links).
function M.filter_marksman_diagnostics(buf, diagnostics)
  local out = {}
  for _, d in ipairs(diagnostics or {}) do
    if not drop_marksman_diagnostic(buf, d) then
      table.insert(out, d)
    end
  end
  return out
end

return M
