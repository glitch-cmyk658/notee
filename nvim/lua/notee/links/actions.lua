local tr = require("notee.language").text
-- Extmark highlighting and user-facing link actions (jump, create,
-- backlinks, stats). Consumed through `notee.links` (public facade).

local ui = require("notee.ui")
local echo, trim, normalize = ui.echo, ui.trim, ui.normalize
local jump_to, close_float, open_float = ui.jump_to, ui.close_float, ui.open_float
local links_index = require("notee.links.index")

local M = {}

local ns = vim.api.nvim_create_namespace("notee_links")
local backlinks = {}

local function uv()
  return vim.uv or vim.loop
end

local function opt(value)
  if value == vim.NIL then
    return nil
  end
  return value
end

function M.refresh(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return
  end
  local index, err = links_index.get_buffer_index(vim.b[buf].notee_root, buf)
  require("notee.links").last_error = index and nil or err
  local entry = index and links_index.find_note(index, vim.api.nvim_buf_get_name(buf))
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
  echo(tr("NoteE: 找不到标题 `#%s`", "NoteE: Heading `#%s` not found"):format(ctx.resolved.heading or ""), "WarningMsg")
end

local function ok_target(ctx, action)
  local link, res = ctx.link, ctx.resolved
  if res.status == "ambiguous" then
    echo(tr("NoteE: `[[%s]]` 匹配到多篇笔记，无法%s", "NoteE: `[[%s]]` matches multiple notes, cannot %s"):format(link.label, action), "WarningMsg")
  elseif res.status ~= "ok" then
    if res.heading_missing and link.target == "" then
      missing_heading(ctx)
    else
      echo(tr("NoteE: `[[%s]]` 目标不存在，按 n 新建", "NoteE: Target `[[%s]]` not found, press n to create it"):format(link.label), "WarningMsg")
    end
  elseif res.heading and not res.heading_line then
    missing_heading(ctx)
  else
    return res.local_path or (res.entry and res.entry.path)
  end
  return nil
end

function M.jump_at_cursor(buf)
  local ctx = links_index.context_at_cursor(buf or vim.api.nvim_get_current_buf())
  if not ctx then
    return false
  end
  local path = ok_target(ctx, tr("跳转", "jump"))
  if path then
    jump_to(path, ctx.resolved.heading and ctx.resolved.heading_line or 1)
  end
  return true
end

function M.link_stats(root, buf)
  local index, err = buf and links_index.get_buffer_index(root, buf) or links_index.get_base_index(root)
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
  return c.name == "" and tr("（未收纳）", "(Inbox)") or c.name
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
  local root = vim.b[buf].notee_root or links_index.find_vault(vim.api.nvim_buf_get_name(buf))
  if not root then
    echo(tr("NoteE: 当前 buffer 不在 NoteE 笔记库内", "NoteE: Current buffer is outside a NoteE vault"), "WarningMsg")
    return false
  end
  local stats, err = M.link_stats(root, buf)
  if not stats then
    echo(tr("NoteE: 读取链接索引失败：", "NoteE: Could not read link index: ") .. (err or tr("未知错误", "unknown error")), "WarningMsg")
    return false
  end
  local bad = function(count)
    return count > 0 and "NoteeErr" or "NoteeNumber"
  end
  local lines = {
    stat_summary({
      { tr("笔记", "Notes"), stats.notes },
      { tr("链接", "Links"), stats.links },
      { tr("已解析", "Resolved"), stats.resolved, "NoteeOk" },
      { tr("坏链", "Broken"), stats.broken, bad(stats.broken) },
      { tr("多义", "Ambiguous"), stats.ambiguous, bad(stats.ambiguous) },
      { tr("缺标题", "Missing headings"), stats.missing_heading, bad(stats.missing_heading) },
      { tr("孤儿", "Orphans"), stats.orphans },
    }),
    "",
    { { tr("按合集", "By collection"), "NoteeHeading" } },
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
      { tr(" 篇   ", " notes   "), "NoteeMeta" },
      { tostring(c.links), "NoteeNumber" },
      { tr(" 链接   ", " links   "), "NoteeMeta" },
      { tr("坏链 ", "broken "), "NoteeMeta" },
      { tostring(c.broken), bad(c.broken) },
      { "   ", "NoteeMeta" },
      { tr("多义 ", "ambiguous "), "NoteeMeta" },
      { tostring(c.ambiguous), bad(c.ambiguous) },
      { "   ", "NoteeMeta" },
      { tr("缺标题 ", "missing headings "), "NoteeMeta" },
      { tostring(c.missing_heading), bad(c.missing_heading) },
    }
  end
  if #stats.collections == 0 then
    lines[#lines + 1] = { { tr("  （空库）", "  (empty vault)"), "NoteeMeta" } }
  end
  lines[#lines + 1] = ""
  lines[#lines + 1] = {
    { tr("坏链", "Broken"), "NoteeHeading" },
    { tr("（Enter 跳到来源行）", " (Enter to jump to source)"), "NoteeHint" },
  }
  local broken_rows = {}
  if #stats.broken_links == 0 then
    lines[#lines + 1] = { { tr("  （没有坏链）", "  (no broken links)"), "NoteeMeta" } }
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
    lines[#lines + 1] = { { tr("解析警告（%d）", "Parse warnings (%d)"):format(#warnings), "NoteeHeading" } }
    for _, warning in ipairs(warnings) do
      lines[#lines + 1] = { { "  " .. warning, "NoteeWarning" } }
    end
  end
  lines[#lines + 1] = ""
  lines[#lines + 1] = { { tr("q / Esc 关闭", "q / Esc close"), "NoteeHint" } }
  close_float(backlinks)
  local s = open_float(
    tr(" NoteE 链接统计 · %s ", " NoteE link statistics · %s "):format(vim.fn.fnamemodify(root, ":~:.")),
    lines, nil, 0.8, 0.75, 110
  )
  pcall(function()
    vim.wo[s.win].wrap = true
    vim.wo[s.win].linebreak = true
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
  end, { buffer = s.buf, nowait = true, desc = tr("NoteE: 跳到坏链来源", "NoteE: Jump to broken link source") })
  return true
end

function M.toggle_backlinks(buf)
  if backlinks.win and vim.api.nvim_win_is_valid(backlinks.win) then
    close_float(backlinks)
    return
  end
  buf = buf or vim.api.nvim_get_current_buf()
  local note_path = vim.api.nvim_buf_get_name(buf)
  local root = vim.b[buf].notee_root or links_index.find_vault(note_path)
  if not root or note_path == "" then
    echo(tr("NoteE: 当前 buffer 不是 NoteE 笔记", "NoteE: Current buffer is not a NoteE note"), "WarningMsg")
    return
  end
  local index, err = links_index.get_buffer_index(root, buf)
  if not index then
    echo(tr("NoteE: 读取链接索引失败：", "NoteE: Could not read link index: ") .. (err or tr("未知错误", "unknown error")), "WarningMsg")
    return
  end
  local entry = links_index.find_note(index, note_path)
  local entries = entry and entry.backlinks or {}
  local float_width = ui.float_width(0.6, 100)
  local lines = {}
  for i, b in ipairs(entries) do
    local source = vim.fn.fnamemodify(b.source, ":~:.")
    local prefix = ("%2d. "):format(i) .. source .. ":" .. b.line .. "  "
    local context = ui.fit(trim(b.text or ""), math.max(8, float_width - ui.width(prefix)))
    local parts = {
      { ("%2d. "):format(i), "NoteeHint" },
      { source, "NoteePath" },
      { ":" .. b.line, "NoteeLine" },
      { "  " },
    }
    vim.list_extend(parts, wikilink_segments(context))
    lines[i] = ui.clip_segments(parts, float_width)
  end
  if #lines == 0 then
    lines = { { { tr("(没有反向链接)", "(no backlinks)"), "NoteeMeta" } } }
  end
  lines[#lines + 1] = ""
  lines[#lines + 2] = { { ui.fit(tr("j/k 选择 · Enter 跳转 · q 关闭", "j/k select · Enter jump · q close"), float_width), "NoteeHint" } }
  close_float(backlinks)
  local title = (entry and entry.title) or vim.fn.fnamemodify(note_path, ":t:r")
  backlinks = open_float(tr(" NoteE 反向链接 · %s · %d ", " NoteE backlinks · %s · %d "):format(title, #entries), lines, "notee-backlinks", 0.6, 0.5, 100)
  pcall(function()
    vim.wo[backlinks.win].cursorline = true
    vim.wo[backlinks.win].cursorlineopt = "line"
  end)
  vim.keymap.set("n", "<C-b>", function()
    close_float(backlinks)
  end, { buffer = backlinks.buf, nowait = true, desc = tr("NoteE: 关闭反向链接", "NoteE: Close backlinks") })
  vim.keymap.set("n", "<CR>", function()
    local row = entries[vim.api.nvim_win_get_cursor(0)[1]]
    if row then
      vim.schedule(function()
        close_float(backlinks)
        jump_to(row.source, row.line)
      end)
    end
  end, { buffer = backlinks.buf, nowait = true, desc = tr("NoteE: 跳到反向链接", "NoteE: Jump to backlink") })
end

function M.create_from_cursor(buf)
  local ctx = links_index.context_at_cursor(buf or vim.api.nvim_get_current_buf())
  if not ctx then
    return false
  end
  local link, res = ctx.link, ctx.resolved
  if res.status == "ok" then
    return false
  end
  if res.status == "ambiguous" then
    echo(tr("NoteE: `[[%s]]` 匹配到多篇笔记，不能新建", "NoteE: `[[%s]]` matches multiple notes, cannot create a note"):format(link.label), "WarningMsg")
    return true
  end
  local target = link.target
  if not target or target == "" then
    echo(tr("NoteE: 本地标题链接无法新建笔记", "NoteE: Cannot create a note from a local heading link"), "WarningMsg")
    return true
  end
  local safe = trim(target:gsub("[/\\]", "-"):gsub("%s+", " "):gsub("^%.+", ""))
  if safe == "" then
    echo(tr("NoteE: 链接目标无效", "NoteE: Invalid link target"), "WarningMsg")
    return true
  end
  local path = normalize(ctx.root .. "/" .. safe .. ".md")
  if uv().fs_lstat(path) then
    echo(tr("NoteE: 文件已存在：%s", "NoteE: File already exists: %s"):format(path), "WarningMsg")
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
  local options = { tr("（不归类，放未收纳）", "(Leave in Inbox)") }
  vim.list_extend(options, collections)
  options[#options + 1] = tr("＋ 新建合集…", "+ New collection…")
  local function finish(collection)
    if collection == nil then
      return
    end
    local property = collection ~= ""
      and ('@property collection="%s"'):format(collection:gsub("\\", "\\\\"):gsub('"', '\\"'))
    local lines = property and { property, "", "# " .. target, "" } or { "# " .. target, "" }
    -- The picker is asynchronous. Claim the filename only when saving.
    local fd, err, code = uv().fs_open(path, "wx", 420)
    if not fd then
      if code == "EEXIST" then
        echo(tr("NoteE: 文件已存在：%s", "NoteE: File already exists: %s"):format(path), "WarningMsg")
      else
        echo(tr("NoteE: 创建笔记失败：", "NoteE: Could not create note: ") .. tostring(err), "ErrorMsg")
      end
      return
    end
    local data = table.concat(lines, "\n") .. "\n"
    local written, write_err = uv().fs_write(fd, data, 0)
    local closed, close_err = uv().fs_close(fd)
    if written ~= #data or not closed then
      echo(tr("NoteE: 写入笔记失败：", "NoteE: Could not write note: ") .. tostring(write_err or close_err or path), "ErrorMsg")
      return
    end
    links_index.invalidate()
    jump_to(path, property and 3 or 1)
    echo(tr("NoteE: 已创建 %s", "NoteE: Created %s"):format(vim.fn.fnamemodify(path, ":~:.")), "Comment")
  end
  vim.ui.select(options, { prompt = tr("为 `[[%s]]` 选择合集：", "Choose a collection for `[[%s]]`: "):format(target) }, function(choice, idx)
    if choice == nil then
      return
    elseif idx == #options then
      vim.ui.input({ prompt = tr("新合集名：", "New collection name: ") }, function(input)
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

return M
