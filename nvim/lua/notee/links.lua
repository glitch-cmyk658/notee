local M = {}

local ui = require("notee.ui")
local echo, trim, normalize = ui.echo, ui.trim, ui.normalize
local jump_to, close_float, open_float = ui.jump_to, ui.close_float, ui.open_float

local ns = vim.api.nvim_create_namespace("notee_links")
local cache, live = {}, {}
local backlinks = {}
local INDEX_TTL_MS = 5000

local function cfg()
  return require("notee").config
end

local function uv()
  return vim.uv or vim.loop
end

local function opt(value)
  if value == vim.NIL then
    return nil
  end
  return value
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
end

local function run_cli(root, stdin_note, stdin_text)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    return nil, ("找不到可执行文件 `%s`（检查 PATH）"):format(bin)
  end
  local args, opts = { bin, "--root", root, "--json", "links" }, { text = true }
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
    return nil, "links 输出无法解析: "
      .. ((result.stderr and result.stderr ~= "") and result.stderr or ("exit " .. tostring(result.code)))
  end
  if data.ok ~= true then
    local err = type(data.error) == "table" and data.error.message or data.error
    return nil, (type(err) == "string" and err) or result.stderr or ("exit " .. tostring(result.code))
  end
  data.warnings = type(data.warnings) == "table" and data.warnings or {}
  return data
end

local function note_map(index)
  if not index._notee_by_path then
    index._notee_by_path = {}
    for _, entry in ipairs(index.notes or {}) do
      index._notee_by_path[normalize(entry.path)] = entry
    end
  end
  return index._notee_by_path
end

local function find_note(index, path)
  if not index or type(path) ~= "string" or path == "" then
    return nil
  end
  return note_map(index)[normalize(path)]
end

local function get_base_index(root, force)
  local key = normalize(root)
  local entry = cache[key]
  if not force and entry and uv().now() - entry.time < INDEX_TTL_MS then
    return entry.data
  end
  local data, err = run_cli(key)
  if not data then
    return entry and entry.data or nil, err
  end
  cache[key] = { time = uv().now(), data = data }
  return data
end

function M.index_for(root)
  return get_base_index(root)
end

local function live_index(root, buf, allow_stale)
  buf = buf or vim.api.nvim_get_current_buf()
  local path = vim.api.nvim_buf_get_name(buf)
  local entry = path ~= "" and live[normalize(path)] or nil
  if entry and entry.root == normalize(root) then
    if allow_stale or entry.tick == vim.api.nvim_buf_get_changedtick(buf) then
      return entry.data
    end
  end
end

function M.cached_buffer_index(root, buf)
  return live_index(root, buf, true) or get_base_index(normalize(root))
end

local function get_buffer_index(root, buf, allow_stale)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) then
    return nil
  end
  local root_key, path = normalize(root), vim.api.nvim_buf_get_name(buf)
  if path == "" then
    return nil
  end
  local key, entry = normalize(path), live[normalize(path)]
  local data = entry and entry.root == root_key and live_index(root_key, buf, allow_stale)
  if data then
    return data
  end
  local err
  if not vim.bo[buf].modified then
    data, err = get_base_index(root_key)
  else
    data, err = run_cli(root_key, path, table.concat(vim.api.nvim_buf_get_lines(buf, 0, -1, false), "\n"))
  end
  if not data then
    return entry and entry.root == root_key and entry.data or nil, err
  end
  live[key] = { root = root_key, tick = vim.api.nvim_buf_get_changedtick(buf), data = data }
  return data
end

function M.invalidate()
  cache, live = {}, {}
end

function M.note_for(index, path)
  return find_note(index, path)
end

local function find_targets(root, target)
  local index, err = get_base_index(root)
  if not index then
    return {}, err
  end
  local lookup, key = index.lookup or {}, (target or ""):lower()
  local paths = (lookup.stems and lookup.stems[key]) or (lookup.titles and lookup.titles[key]) or {}
  local out = {}
  for _, path in ipairs(paths) do
    local entry = find_note(index, path)
    if entry then
      out[#out + 1] = entry
    end
  end
  return out, index
end

function M.headings_for(root, target, buf)
  target = target or ""
  if target == "" then
    local index = buf and M.cached_buffer_index(root, buf) or get_base_index(root)
    local entry = index and buf and find_note(index, vim.api.nvim_buf_get_name(buf)) or nil
    return entry and entry.headings or {}
  end
  local candidates = find_targets(root, target)
  if #candidates ~= 1 then
    return {}
  end
  if buf then
    local current = vim.api.nvim_buf_get_name(buf)
    if current ~= "" and normalize(current) == normalize(candidates[1].path) then
      local entry = live_index(root, buf, true) and find_note(live_index(root, buf, true), current)
      if entry then
        return entry.headings or {}
      end
    end
  end
  return candidates[1].headings or {}
end

local function link_view(o)
  local l = { anchor = opt(o.anchor), display = opt(o.display) }
  for _, k in ipairs({ "raw", "target", "label", "line", "start_col", "end_col" }) do
    l[k] = o[k]
  end
  return l
end

local function resolution_view(index, o)
  local target_path = opt(o.target_path)
  local matches = {}
  for _, path in ipairs(o.matches or {}) do
    local entry = find_note(index, path)
    if entry then
      matches[#matches + 1] = entry
    end
  end
  local res = {
    status = o.status or "broken",
    entry = find_note(index, target_path),
    heading = opt(o.heading),
    heading_line = opt(o.heading_line),
    heading_missing = o.heading_missing == true,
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

local function context_at_cursor(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not buf or not vim.api.nvim_buf_is_valid(buf) or vim.api.nvim_get_current_buf() ~= buf then
    return nil
  end
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = note_path ~= "" and (vim.b[buf].notee_root or M.find_vault(note_path)) or nil
  local index = root and get_buffer_index(root, buf)
  local entry = index and find_note(index, note_path)
  if not entry then
    return nil
  end
  local cursor = vim.api.nvim_win_get_cursor(0)
  for _, o in ipairs(entry.links or {}) do
    if o.line == cursor[1] and cursor[2] >= o.start_col and cursor[2] < o.end_col then
      return {
        buf = buf,
        root = root,
        note_path = note_path,
        index = index,
        link = link_view(o),
        resolved = resolution_view(index, o),
      }
    end
  end
  return nil
end

function M.link_at_cursor(buf)
  local ctx = context_at_cursor(buf or vim.api.nvim_get_current_buf())
  return ctx and { link = ctx.link, resolved = ctx.resolved } or nil
end

function M.attach(_buf) end

function M.refresh(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return
  end
  local index, err = get_buffer_index(vim.b[buf].notee_root, buf)
  M.last_error = index and nil or err
  local entry = index and find_note(index, vim.api.nvim_buf_get_name(buf))
  -- Clear first: if this note failed to parse and left the index, stale marks
  -- from the previous successful refresh must not survive.
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  if not entry then
    return
  end
  for _, o in ipairs(entry.links or {}) do
    local hl = (o.status == "ok" and not o.heading_missing) and "NoteeLink" or "NoteeLinkBroken"
    pcall(vim.api.nvim_buf_set_extmark, buf, ns, o.line - 1, o.start_col, {
      end_col = o.end_col,
      hl_group = hl,
      priority = 200,
    })
  end
end

local function missing_heading(ctx)
  echo(("NoteE: 找不到标题 `#%s`"):format(ctx.resolved.heading or ""), "WarningMsg")
end

local function ok_target(ctx, action)
  local link, res = ctx.link, ctx.resolved
  if res.status == "ambiguous" then
    echo(("NoteE: `[[%s]]` 匹配到多篇笔记，无法%s"):format(link.label, action), "WarningMsg")
  elseif res.status ~= "ok" then
    if res.heading_missing and link.target == "" then
      missing_heading(ctx)
    else
      echo(("NoteE: `[[%s]]` 目标不存在，按 n 新建"):format(link.label), "WarningMsg")
    end
  elseif res.heading and not res.heading_line then
    missing_heading(ctx)
  else
    return res.local_path or (res.entry and res.entry.path)
  end
  return nil
end

function M.jump_at_cursor(buf)
  local ctx = context_at_cursor(buf or vim.api.nvim_get_current_buf())
  if not ctx then
    return false
  end
  local path = ok_target(ctx, "跳转")
  if path then
    jump_to(path, ctx.resolved.heading and ctx.resolved.heading_line or 1)
  end
  return true
end

function M.link_stats(root, buf)
  local index, err = buf and get_buffer_index(root, buf) or get_base_index(root)
  if not index then
    return nil, err
  end
  local stats = index.stats
  if stats then
    stats.warnings = index.warnings or {}
  end
  return stats, err
end

local function pad(s, width)
  local w = vim.fn.strdisplaywidth(s)
  return w >= width and s or (s .. string.rep(" ", width - w))
end

local function rel_to_root(root, path)
  local nr = normalize(root):gsub("/$", "")
  local np = normalize(path)
  return np:sub(1, #nr + 1) == nr .. "/" and np:sub(#nr + 2) or np
end

local function cname(c)
  return c.name == "" and "（未收纳）" or c.name
end

local function stat_summary(items)
  local parts = {}
  for i, item in ipairs(items) do
    if i > 1 then
      parts[#parts + 1] = { " · ", "NoteeHint" }
    end
    parts[#parts + 1] = { item[1] .. " ", "NoteeMeta" }
    parts[#parts + 1] = { tostring(item[2]), item[3] or "NoteeNumber" }
  end
  return parts
end

-- Split a snippet into segments, highlighting `[[wikilinks]]` inside it.
local function wikilink_segments(text)
  local parts, pos = {}, 1
  while true do
    local s, e = text:find("%[%[.-%]%]", pos)
    if not s then
      break
    end
    if s > pos then
      parts[#parts + 1] = { text:sub(pos, s - 1) }
    end
    parts[#parts + 1] = { text:sub(s, e), "NoteeLink" }
    pos = e + 1
  end
  if pos <= #text then
    parts[#parts + 1] = { text:sub(pos) }
  end
  return #parts > 0 and parts or { text }
end

function M.open_stats(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local root = vim.b[buf].notee_root or M.find_vault(vim.api.nvim_buf_get_name(buf))
  if not root then
    echo("NoteE: 当前 buffer 不在 NoteE 笔记库内", "WarningMsg")
    return false
  end
  local stats, err = M.link_stats(root, buf)
  if not stats then
    echo("NoteE: 读取链接索引失败：" .. (err or "unknown error"), "WarningMsg")
    return false
  end
  local bad = function(count)
    return count > 0 and "NoteeErr" or "NoteeNumber"
  end
  local lines = {
    stat_summary({
      { "笔记", stats.notes },
      { "链接", stats.links },
      { "已解析", stats.resolved, "NoteeOk" },
      { "坏链", stats.broken, bad(stats.broken) },
      { "多义", stats.ambiguous, bad(stats.ambiguous) },
      { "缺标题", stats.missing_heading, bad(stats.missing_heading) },
      { "孤儿", stats.orphans },
    }),
    "",
    { { "按合集", "NoteeHeading" } },
  }
  local name_width = 8
  for _, c in ipairs(stats.collections) do
    name_width = math.max(name_width, vim.fn.strdisplaywidth(cname(c)) + 2)
  end
  for _, c in ipairs(stats.collections) do
    lines[#lines + 1] = {
      { "  " },
      {
        cname(c) .. string.rep(" ", math.max(0, name_width - vim.fn.strdisplaywidth(cname(c)))),
        "NoteeCollection",
      },
      { tostring(c.notes), "NoteeNumber" },
      { " 篇   ", "NoteeMeta" },
      { tostring(c.links), "NoteeNumber" },
      { " 链接   ", "NoteeMeta" },
      { "坏链 ", "NoteeMeta" },
      { tostring(c.broken), bad(c.broken) },
      { "   ", "NoteeMeta" },
      { "多义 ", "NoteeMeta" },
      { tostring(c.ambiguous), bad(c.ambiguous) },
      { "   ", "NoteeMeta" },
      { "缺标题 ", "NoteeMeta" },
      { tostring(c.missing_heading), bad(c.missing_heading) },
    }
  end
  if #stats.collections == 0 then
    lines[#lines + 1] = { { "  （空库）", "NoteeMeta" } }
  end
  lines[#lines + 1] = ""
  lines[#lines + 1] = {
    { "坏链", "NoteeHeading" },
    { "（Enter 跳到来源行）", "NoteeHint" },
  }
  local broken_rows = {}
  if #stats.broken_links == 0 then
    lines[#lines + 1] = { { "  （没有坏链）", "NoteeMeta" } }
  end
  for _, entry in ipairs(stats.broken_links) do
    lines[#lines + 1] = {
      { "  " },
      { vim.fn.fnamemodify(entry.source, ":~:."), "NoteePath" },
      { ":" .. entry.line, "NoteeLine" },
      { "  " },
      { "[[" .. entry.label .. "]]", "NoteeLinkBroken" },
    }
    broken_rows[#lines] = entry
  end
  local warnings = stats.warnings or {}
  if #warnings > 0 then
    lines[#lines + 1] = ""
    lines[#lines + 1] = { { ("解析警告（%d）"):format(#warnings), "NoteeHeading" } }
    for _, warning in ipairs(warnings) do
      lines[#lines + 1] = { { "  " .. warning, "NoteeWarning" } }
    end
  end
  lines[#lines + 1] = ""
  lines[#lines + 1] = { { "q / Esc 关闭", "NoteeHint" } }
  close_float(backlinks)
  local s = open_float(
    (" NoteE 链接统计 · %s "):format(vim.fn.fnamemodify(root, ":~:.")),
    lines, nil, 0.8, 0.75, 110
  )
  pcall(function()
    vim.wo[s.win].cursorline = true
    vim.wo[s.win].cursorlineopt = "line"
  end)
  vim.keymap.set("n", "<CR>", function()
    local entry = broken_rows[vim.api.nvim_win_get_cursor(0)[1]]
    if entry then
      vim.schedule(function()
        close_float(s)
        jump_to(entry.source, entry.line)
      end)
    end
  end, { buffer = s.buf, nowait = true, desc = "NoteE: 跳到坏链来源" })
  return true
end

function M.toggle_backlinks(buf)
  if backlinks.win and vim.api.nvim_win_is_valid(backlinks.win) then
    close_float(backlinks)
    return
  end
  buf = buf or vim.api.nvim_get_current_buf()
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or M.find_vault(note_path)
  if not root or note_path == "" then
    echo("NoteE: 当前 buffer 不是 NoteE 笔记", "WarningMsg")
    return
  end
  local index, err = get_buffer_index(root, buf)
  if not index then
    echo("NoteE: 读取链接索引失败：" .. (err or "unknown error"), "WarningMsg")
    return
  end
  local entry = find_note(index, note_path)
  local entries = entry and entry.backlinks or {}
  local lines = {}
  for i, b in ipairs(entries) do
    local context = trim(b.text or "")
    context = #context > 90 and (context:sub(1, 89) .. "…") or context
    local parts = {
      { ("%2d. "):format(i), "NoteeHint" },
      { vim.fn.fnamemodify(b.source, ":~:."), "NoteePath" },
      { ":" .. b.line, "NoteeLine" },
      { "  " },
    }
    vim.list_extend(parts, wikilink_segments(context))
    lines[i] = parts
  end
  if #lines == 0 then
    lines = { { { "(没有反向链接)", "NoteeMeta" } } }
  end
  lines[#lines + 1] = ""
  lines[#lines + 2] = { { "j/k 选择 · Enter 跳转 · q 关闭", "NoteeHint" } }
  close_float(backlinks)
  local title = (entry and entry.title) or vim.fn.fnamemodify(note_path, ":t:r")
  backlinks = open_float((" NoteE 反向链接 · %s · %d "):format(title, #entries), lines, "notee-backlinks", 0.6, 0.5, 100)
  pcall(function()
    vim.wo[backlinks.win].cursorline = true
    vim.wo[backlinks.win].cursorlineopt = "line"
  end)
  vim.keymap.set("n", "<C-b>", function()
    close_float(backlinks)
  end, { buffer = backlinks.buf, nowait = true, desc = "NoteE: 关闭反向链接" })
  vim.keymap.set("n", "<CR>", function()
    local row = entries[vim.api.nvim_win_get_cursor(0)[1]]
    if row then
      vim.schedule(function()
        close_float(backlinks)
        jump_to(row.source, row.line)
      end)
    end
  end, { buffer = backlinks.buf, nowait = true, desc = "NoteE: 跳到反向链接" })
end

function M.create_from_cursor(buf)
  local ctx = context_at_cursor(buf or vim.api.nvim_get_current_buf())
  if not ctx then
    return false
  end
  local link, res = ctx.link, ctx.resolved
  if res.status == "ok" then
    return false
  end
  if res.status == "ambiguous" then
    echo(("NoteE: `[[%s]]` 匹配到多篇笔记，不能新建"):format(link.label), "WarningMsg")
    return true
  end
  local target = link.target
  if not target or target == "" then
    echo("NoteE: 本地标题链接无法新建笔记", "WarningMsg")
    return true
  end
  local safe = trim(target:gsub("[/\\]", "-"):gsub("%s+", " "):gsub("^%.+", ""))
  if safe == "" then
    echo("NoteE: 链接目标无效", "WarningMsg")
    return true
  end
  local path = normalize(ctx.root .. "/" .. safe .. ".md")
  if uv().fs_stat(path) then
    echo(("NoteE: 文件已存在：%s"):format(path), "WarningMsg")
    return true
  end
  local collections, seen = {}, {}
  for _, entry in ipairs(ctx.index.notes or {}) do
    local c = opt(entry.collection)
    if type(c) == "string" and c ~= "" and not seen[c] then
      seen[c] = true
      collections[#collections + 1] = c
    end
  end
  table.sort(collections)
  local options = { "（不归类，放未收纳）" }
  vim.list_extend(options, collections)
  options[#options + 1] = "＋ 新建合集…"
  local function finish(collection)
    if collection == nil then
      return
    end
    local property = collection ~= ""
      and ('@property collection="%s"'):format(collection:gsub("\\", "\\\\"):gsub('"', '\\"'))
    local lines = property and { property, "", "# " .. target, "" } or { "# " .. target, "" }
    local ok, err = pcall(vim.fn.writefile, lines, path)
    if not ok then
      echo("NoteE: 创建笔记失败：" .. tostring(err), "ErrorMsg")
      return
    end
    M.invalidate()
    jump_to(path, property and 3 or 1)
    echo(("NoteE: 已创建 %s"):format(vim.fn.fnamemodify(path, ":~:.")), "Comment")
  end
  vim.ui.select(options, { prompt = ("为 `[[%s]]` 选择合集："):format(target) }, function(choice, idx)
    if choice == nil then
      return
    elseif idx == #options then
      vim.ui.input({ prompt = "新合集名：" }, function(input)
        local name = trim(input or "")
        if name ~= "" then
          finish(name)
        end
      end)
    else
      finish(idx == 1 and "" or choice)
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
  local index = root and get_buffer_index(root, buf)
  local entry = index and find_note(index, note_path)
  if not entry then
    return {}
  end
  local out = {}
  for _, o in ipairs(entry.links or {}) do
    if o.line == row0 + 1 then
      out[#out + 1] = { start_col = o.start_col, end_col = o.end_col, link = link_view(o), resolved = resolution_view(index, o) }
    end
  end
  return out
end

function M.filter_marksman_diagnostics(buf, diagnostics)
  local out = {}
  for _, d in ipairs(diagnostics or {}) do
    local drop = false
    local msg = d.message or ""
    local row = d.range and d.range.start and d.range.start.line
    if row and msg:match("^Link to non%-existent") then
      local quoted = {}
      for q in msg:gmatch("'([^']*)'") do
        q = trim(q):lower()
        if q ~= "" then
          quoted[#quoted + 1] = q
        end
      end
      for _, item in ipairs(M.line_links(buf, row)) do
        local res = item.resolved
        if res.status == "ok" and not res.heading_missing then
          local target, anchor = trim(item.link.target or ""):lower(), (item.link.anchor or ""):lower()
          for _, q in ipairs(quoted) do
            if (target ~= "" and target == q) or (anchor ~= "" and anchor == q) then
              drop = true
              break
            end
          end
        end
        if drop then
          break
        end
      end
    end
    if not drop then
      out[#out + 1] = d
    end
  end
  return out
end

return M
