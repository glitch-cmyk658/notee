local M = {}

local ns = vim.api.nvim_create_namespace("notee_links")
-- Whole-vault link index from `notee links --json`, cached per root.
local cache = {}
-- Per-buffer overlay indexes (contains unsaved editor contents), keyed by path.
local live = {}
local preview = { win = nil, buf = nil }
local backlinks = { win = nil, buf = nil }
local INDEX_TTL_MS = 5000

local function cfg()
  return require("notee").config
end

local function uv()
  return vim.uv or vim.loop
end

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

-- Neovim's vim.json.decode represents JSON null as vim.NIL, which is truthy
-- and not indexable. Optional Rust fields are normalised to plain Lua nil.
local function opt(value)
  if value == vim.NIL then
    return nil
  end
  return value
end

local function normalize(path)
  if not path or path == "" then
    return path
  end
  return vim.fs.normalize(vim.fn.fnamemodify(path, ":p"))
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

-- Central command surface: Rust builds the vault link index (titles,
-- collections, headings, scheme-A resolution, backlinks, stats). Lua only
-- renders it and passes the current buffer as an overlay when needed.
local function run_cli(root, stdin_note, stdin_text)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    return nil, ("找不到可执行文件 `%s`（检查 PATH）"):format(bin)
  end
  local args = { bin, "--root", root, "--json", "links" }
  local opts = { text = true }
  if stdin_note then
    vim.list_extend(args, { "--stdin-note", stdin_note })
    opts.stdin = stdin_text or ""
  end
  local ok, result = pcall(function()
    return vim.system(args, opts):wait()
  end)
  if not ok then
    return nil, "无法启动 notee: " .. tostring(result)
  end
  local decoded_ok, data = pcall(vim.json.decode, result.stdout or "")
  if not decoded_ok or type(data) ~= "table" then
    local detail = (result.stderr and result.stderr ~= "") and result.stderr
      or ("exit " .. tostring(result.code))
    return nil, "links 输出无法解析: " .. detail
  end
  if data.ok ~= true then
    local err = data.error
    if type(err) == "table" then
      err = err.message
    elseif type(err) ~= "string" then
      err = nil
    end
    return nil, err or result.stderr or ("exit " .. tostring(result.code))
  end
  return data
end

local function note_map(index)
  local map = index._notee_by_path
  if not map then
    map = {}
    for _, entry in ipairs(index.notes or {}) do
      map[normalize(entry.path)] = entry
    end
    index._notee_by_path = map
  end
  return map
end

local function find_note(index, path)
  if not index or type(path) ~= "string" or path == "" then
    return nil
  end
  return note_map(index)[normalize(path)]
end

local function get_base_index(root, force)
  local key = normalize(root)
  local now = uv().now()
  local entry = cache[key]
  if not force and entry and now - entry.time < INDEX_TTL_MS then
    return entry.data
  end
  local data, err = run_cli(key)
  if not data then
    if entry then
      return entry.data, err
    end
    return nil, err
  end
  cache[key] = { time = now, data = data }
  return data
end

function M.index_for(root)
  return get_base_index(root)
end

local function cached_live_index(root, buf)
  local path = vim.api.nvim_buf_get_name(buf)
  if path == "" then
    return nil
  end
  local entry = live[normalize(path)]
  if entry and entry.root == normalize(root) then
    return entry.data
  end
  return nil
end

local function get_buffer_index(root, buf, opts)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  local path = vim.api.nvim_buf_get_name(buf)
  if path == "" then
    return nil
  end
  local root_key = normalize(root)
  local key = normalize(path)
  local tick = vim.api.nvim_buf_get_changedtick(buf)
  local entry = live[key]
  if entry and entry.root == root_key then
    if (opts and opts.allow_stale) or entry.tick == tick then
      return entry.data
    end
  end
  if not vim.bo[buf].modified then
    local data, err = get_base_index(root_key)
    if data then
      live[key] = { root = root_key, tick = tick, data = data }
      return data
    end
    return nil, err
  end
  local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  local data, err = run_cli(root_key, path, table.concat(lines, "\n"))
  if not data then
    if entry and entry.root == root_key then
      return entry.data, err
    end
    return nil, err
  end
  live[key] = { root = root_key, tick = tick, data = data }
  return data
end

function M.buffer_index(root, buf)
  return get_buffer_index(root, buf or vim.api.nvim_get_current_buf())
end

--- Cached index for completion. Uses the last live buffer index without
--- spawning a CLI call on every insert-mode keystroke, falling back to the
--- vault index on disk.
function M.cached_buffer_index(root, buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local data = cached_live_index(root, buf)
  if data then
    return data
  end
  return get_base_index(root)
end

function M.invalidate()
  cache = {}
  live = {}
end

function M.note_for(index, path)
  return find_note(index, path)
end

function M.find_targets(root, target)
  local index, err = get_base_index(root)
  if not index then
    return {}, err
  end
  local lookup = index.lookup or {}
  local key = (target or ""):lower()
  local paths = lookup.stems and lookup.stems[key] or nil
  if not paths or #paths == 0 then
    paths = lookup.titles and lookup.titles[key] or {}
  end
  local out = {}
  for _, path in ipairs(paths) do
    local entry = find_note(index, path)
    if entry then
      table.insert(out, entry)
    end
  end
  return out, index
end

function M.headings_for(root, target, buf)
  local target_text = target or ""
  if target_text == "" then
    local index
    if buf then
      index = M.cached_buffer_index(root, buf)
    else
      index = get_base_index(root)
    end
    if not index then
      return {}
    end
    local path = buf and vim.api.nvim_buf_get_name(buf) or ""
    local entry = find_note(index, path)
    return entry and entry.headings or {}
  end
  local candidates, index = M.find_targets(root, target_text)
  if #candidates ~= 1 then
    return {}
  end
  local chosen = candidates[1]
  if buf then
    local current = vim.api.nvim_buf_get_name(buf)
    if current ~= "" and normalize(current) == normalize(chosen.path) then
      local live_data = cached_live_index(root, buf)
      local live_entry = live_data and find_note(live_data, current) or nil
      if live_entry then
        return live_entry.headings or {}
      end
    end
  end
  return chosen.headings or {}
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

local function link_view(occurrence)
  return {
    raw = occurrence.raw,
    target = occurrence.target,
    anchor = opt(occurrence.anchor),
    display = opt(occurrence.display),
    label = occurrence.label,
    line = occurrence.line,
    start_col = occurrence.start_col,
    end_col = occurrence.end_col,
  }
end

local function resolution_view(index, occurrence)
  local target_path = opt(occurrence.target_path)
  local entry = find_note(index, target_path)
  local matches = {}
  for _, path in ipairs(occurrence.matches or {}) do
    local candidate = find_note(index, path)
    if candidate then
      table.insert(matches, candidate)
    end
  end
  local res = {
    status = occurrence.status or "broken",
    entry = entry,
    heading = opt(occurrence.heading),
    heading_line = opt(occurrence.heading_line),
    heading_missing = occurrence.heading_missing == true,
    matches = matches,
  }
  if target_path and res.status == "ok" then
    res.local_path = target_path
  end
  if res.status == "broken" and res.heading_missing then
    res.reason = "heading"
  end
  return res
end

local function occurrence_at(index, note_path, row0, col0)
  local entry = find_note(index, note_path)
  if not entry then
    return nil
  end
  local target_line = row0 + 1
  for _, occurrence in ipairs(entry.links or {}) do
    if
      occurrence.line == target_line
      and col0 >= occurrence.start_col
      and col0 < occurrence.end_col
    then
      return occurrence
    end
  end
  return nil
end

local function context_at_cursor(buf)
  if not buf or not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  if vim.api.nvim_get_current_buf() ~= buf then
    return nil
  end
  local note_path = vim.api.nvim_buf_get_name(buf)
  if note_path == "" then
    return nil
  end
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  if not root then
    return nil
  end
  local index = get_buffer_index(root, buf)
  if not index then
    return nil
  end
  local cursor = vim.api.nvim_win_get_cursor(0)
  local occurrence = occurrence_at(index, note_path, cursor[1] - 1, cursor[2])
  if not occurrence then
    return nil
  end
  return {
    buf = buf,
    root = root,
    note_path = note_path,
    index = index,
    link = link_view(occurrence),
    resolved = resolution_view(index, occurrence),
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
  buf = buf or vim.api.nvim_get_current_buf()
  if not buf or not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return
  end
  local root = vim.b[buf].notee_root
  local note_path = vim.api.nvim_buf_get_name(buf)
  local index, err = get_buffer_index(root, buf)
  if not index then
    M.last_error = err
    return
  end
  M.last_error = nil
  local entry = find_note(index, note_path)
  if not entry then
    return
  end
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  for _, occurrence in ipairs(entry.links or {}) do
    local hl = (occurrence.status == "ok" and not occurrence.heading_missing) and "NoteeLink"
      or "NoteeLinkBroken"
    pcall(vim.api.nvim_buf_set_extmark, buf, ns, occurrence.line - 1, occurrence.start_col, {
      end_col = occurrence.end_col,
      hl_group = hl,
      priority = 200,
    })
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
      local preview_lines = (res.entry and res.entry.preview) or {}
      local suffix = #preview_lines > 0 and (" · " .. table.concat(preview_lines, " · ")) or ""
      text = ("NoteE [[%s]] → %s%s"):format(link.label, title, suffix)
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
        link.label,
        table.concat(names, ", ")
      )
      hl = "WarningMsg"
    elseif res.heading_missing and link.target == "" and res.heading then
      text = ("NoteE [[%s]] → 找不到标题 `#%s`"):format(link.label, res.heading)
      hl = "WarningMsg"
    else
      text = ("NoteE [[%s]] → 目标不存在，按 n 新建"):format(link.label)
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

local function echo_missing_heading(ctx)
  vim.api.nvim_echo(
    { { ("NoteE: 找不到标题 `#%s`"):format(ctx.resolved.heading or ""), "WarningMsg" } },
    true,
    {}
  )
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
      {
        {
          ("NoteE: `[[%s]]` 匹配到多篇笔记，无法跳转"):format(ctx.link.label),
          "WarningMsg",
        },
      },
      true,
      {}
    )
    return true
  end
  if res.status ~= "ok" then
    if res.heading_missing and ctx.link.target == "" then
      echo_missing_heading(ctx)
    else
      vim.api.nvim_echo(
        { { ("NoteE: `[[%s]]` 目标不存在，按 n 新建"):format(ctx.link.label), "WarningMsg" } },
        true,
        {}
      )
    end
    return true
  end
  local path = res.local_path or (res.entry and res.entry.path)
  if not path then
    return true
  end
  if res.heading then
    local lnum = res.heading_line
    if not lnum then
      echo_missing_heading(ctx)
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
      {
        {
          ("NoteE: `[[%s]]` 匹配到多篇笔记，无法预览"):format(ctx.link.label),
          "WarningMsg",
        },
      },
      true,
      {}
    )
    return true
  end
  if res.status ~= "ok" then
    if res.heading_missing and ctx.link.target == "" then
      echo_missing_heading(ctx)
    else
      vim.api.nvim_echo(
        { { ("NoteE: `[[%s]]` 目标不存在，按 n 新建"):format(ctx.link.label), "WarningMsg" } },
        true,
        {}
      )
    end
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
    local lnum = res.heading_line
    if lnum and lnum <= #display_lines then
      pcall(vim.api.nvim_win_set_cursor, win, { lnum, 0 })
    elseif res.heading_missing then
      echo_missing_heading(ctx)
    end
  end
  return true
end

local function collect_backlinks(index, note_path)
  local entry = find_note(index, note_path)
  if not entry then
    return {}
  end
  return entry.backlinks or {}
end

-- Vault-wide wikilink statistics, grouped by collection (computed by Rust).
function M.link_stats(root, buf)
  local index, err
  if buf then
    index, err = get_buffer_index(root, buf)
  else
    index, err = get_base_index(root)
  end
  if not index then
    return nil, err
  end
  return index.stats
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
  local stats, err = M.link_stats(root, buf)
  if not stats then
    vim.api.nvim_echo(
      { { ("NoteE: 读取链接索引失败：%s"):format(err or "unknown error"), "WarningMsg" } },
      true,
      {}
    )
    return false
  end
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
        ("  %s:%d  [[%s]]"):format(relative_to_root(root, entry.source), entry.line, entry.label)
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
      jump_to(entry.source, entry.line)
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
  local index, err = get_buffer_index(root, buf)
  if not index then
    vim.api.nvim_echo(
      { { ("NoteE: 读取链接索引失败：%s"):format(err or "unknown error"), "WarningMsg" } },
      true,
      {}
    )
    return
  end
  local entries = collect_backlinks(index, note_path)
  local lines = {}
  for idx, entry in ipairs(entries) do
    local rel = vim.fn.fnamemodify(entry.source, ":~:.")
    local context = trim(entry.text or "")
    if #context > 90 then
      context = context:sub(1, 89) .. "…"
    end
    table.insert(lines, ("%2d. %s:%d  %s"):format(idx, rel, entry.line, context))
  end
  if #lines == 0 then
    lines = { "(没有反向链接)" }
  end
  table.insert(lines, "")
  table.insert(lines, "j/k 选择 · Enter 跳转 · q 关闭")
  local entry = find_note(index, note_path)
  local note_title = (entry and entry.title) or vim.fn.fnamemodify(note_path, ":t:r")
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
    local row = entries[lnum]
    if not row then
      return
    end
    vim.schedule(function()
      close_backlinks()
      jump_to(row.source, row.line)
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
      {
        {
          ("NoteE: `[[%s]]` 匹配到多篇笔记，不能新建"):format(ctx.link.label),
          "WarningMsg",
        },
      },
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
  local collections, seen_collections = {}, {}
  for _, entry in ipairs(ctx.index.notes or {}) do
    local collection = opt(entry.collection)
    if type(collection) == "string" and collection ~= "" and not seen_collections[collection] then
      seen_collections[collection] = true
      table.insert(collections, collection)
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
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  if not root then
    return {}
  end
  local index = get_buffer_index(root, buf)
  if not index then
    return {}
  end
  local entry = find_note(index, note_path)
  if not entry then
    return {}
  end
  local target_line = row0 + 1
  local out = {}
  for _, occurrence in ipairs(entry.links or {}) do
    if occurrence.line == target_line then
      table.insert(out, {
        start_col = occurrence.start_col,
        end_col = occurrence.end_col,
        link = link_view(occurrence),
        resolved = resolution_view(index, occurrence),
      })
    end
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
