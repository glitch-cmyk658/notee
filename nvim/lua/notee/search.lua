local tr = require("notee.language").text
-- Full-text search inside Neovim: runs `notee search --json` for the current
-- vault, shows matches in a floating list, and fills the quickfix list.
local M = {}

local ui = require("notee.ui")
local echo, trim = ui.echo, ui.trim

local open_float_state = nil

local VALUE_FLAGS = {
  ["--collection"] = true,
  ["--tag"] = true,
  ["--property"] = true,
  ["--limit"] = true,
}

local function cfg()
  return require("notee").config
end

local function error_text(data)
  local err = type(data) == "table" and data.error or nil
  if type(err) == "table" then
    return err.message or tostring(err)
  end
  return type(err) == "string" and err or nil
end


-- Split `:NoteeSearch` arguments into CLI flags and query words. Flags mirror
-- `notee search`; `--` ends flag parsing so a query can start with `-`.
local function parse_args(fargs)
  local flags, words = {}, {}
  local i = 1
  while i <= #fargs do
    local arg = fargs[i]
    if arg == "--" then
      for j = i + 1, #fargs do
        words[#words + 1] = fargs[j]
      end
      break
    elseif arg == "--regex" then
      flags[#flags + 1] = arg
    elseif VALUE_FLAGS[arg] then
      if fargs[i + 1] == nil then
        return nil, tr("选项 %s 缺少值", "Missing value for %s"):format(arg)
      end
      flags[#flags + 1], flags[#flags + 2] = arg, fargs[i + 1]
      i = i + 1
    elseif arg:match("^%-%-[%w%-]+=") then
      flags[#flags + 1] = arg
    elseif arg:sub(1, 1) == "-" then
      return nil, tr("未知选项 `%s`（搜索以 - 开头的词请加 `--`）", "Unknown option `%s` (use `--` before a query starting with -)"):format(arg)
    else
      words[#words + 1] = arg
    end
    i = i + 1
  end
  return { flags = flags, query = trim(table.concat(words, " ")) }
end

local function run_cli(root, args)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    return nil, tr("找不到可执行文件 `%s`（检查 PATH）", "Executable `%s` not found (check PATH)"):format(bin)
  end
  local argv = { bin, "--root", root, "--json", "search" }
  vim.list_extend(argv, args.flags)
  vim.list_extend(argv, { "--", args.query })
  local ok, result = pcall(function()
    return vim.system(argv, { text = true }):wait()
  end)
  if not ok then
    return nil, tr("无法启动 notee: ", "Could not start notee: ") .. tostring(result)
  end
  local decoded_ok, data = pcall(vim.json.decode, result.stdout or "")
  if not decoded_ok or type(data) ~= "table" then
    return nil, tr("search 输出无法解析: ", "Could not parse search output: ")
      .. ((result.stderr and result.stderr ~= "") and result.stderr or (tr("退出码 ", "exit ") .. tostring(result.code)))
  end
  if data.ok ~= true then
    return nil, error_text(data) or result.stderr or (tr("退出码 ", "exit ") .. tostring(result.code))
  end
  data.warnings = type(data.warnings) == "table" and data.warnings or {}
  return data
end

-- Highlight plain query words inside a truncated snippet. Regex queries keep
-- the snippet uncolored (Rust's regex syntax may not match Vim's).
local function snippet_segments(text, query, plain, max_width)
  local shown = ui.fit(text, max_width or 90)
  if #shown == 0 then
    return { { tr("(空行)", "(empty line)"), "NoteeMeta" } }
  end
  if not plain then
    return { { shown } }
  end
  local words = {}
  for word in (query or ""):gmatch("%S+") do
    words[#words + 1] = word:lower()
  end
  if #words == 0 then
    return { { shown } }
  end
  local lower = shown:lower()
  local ranges = {}
  for _, word in ipairs(words) do
    local init = 1
    while true do
      local s, e = lower:find(word, init, true)
      if not s then
        break
      end
      ranges[#ranges + 1] = { s, e + 1 }
      init = e + 1
    end
  end
  if #ranges == 0 then
    return { { shown } }
  end
  table.sort(ranges, function(a, b)
    return a[1] < b[1]
  end)
  local merged = {}
  for _, r in ipairs(ranges) do
    local last = merged[#merged]
    if last and r[1] <= last[2] then
      last[2] = math.max(last[2], r[2])
    else
      merged[#merged + 1] = { r[1], r[2] }
    end
  end
  local parts, pos = {}, 1
  for _, r in ipairs(merged) do
    if r[1] > pos then
      parts[#parts + 1] = { shown:sub(pos, r[1] - 1) }
    end
    parts[#parts + 1] = { shown:sub(r[1], r[2] - 1), "NoteeMatch" }
    pos = r[2]
  end
  if pos <= #shown then
    parts[#parts + 1] = { shown:sub(pos) }
  end
  return parts
end

local function build_rows(data, root, line_width)
  local query = data.query or ""
  local plain = data.regex ~= true
  local rows, lines = {}, {}
  local hits = type(data.results) == "table" and data.results or {}
  for _, hit in ipairs(hits) do
    local path = hit.path
    if type(path) ~= "string" or path == "" then
      path = root .. "/" .. tostring(hit.rel_path or "")
    end
    local rel = type(hit.rel_path) == "string" and hit.rel_path ~= "" and hit.rel_path
      or vim.fn.fnamemodify(path, ":~:.")
    local matches = type(hit.matches) == "table" and hit.matches or {}
    if #matches == 0 then
      rows[#rows + 1] = { path = path, line = 1, text = tr("(匹配标题/文件名)", "(title or filename match)") }
      lines[#lines + 1] = ui.clip_segments({
        { rel, "NoteePath" },
        { tr("  (匹配标题/文件名)", "  (title or filename match)"), "NoteeMeta" },
      }, line_width)
    else
      for _, matched in ipairs(matches) do
        local lnum = tonumber(matched.line) or 1
        local text = trim(tostring(matched.text or ""))
        rows[#rows + 1] = { path = path, line = lnum, text = text }
        local prefix_width = ui.width(rel) + ui.width(":" .. lnum) + 2
        local snippet_width = math.max(8, line_width - prefix_width)
        local parts = {
          { rel, "NoteePath" },
          { ":" .. lnum, "NoteeLine" },
          { "  " },
        }
        vim.list_extend(parts, snippet_segments(text, query, plain, snippet_width))
        lines[#lines + 1] = ui.clip_segments(parts, line_width)
      end
    end
  end
  return rows, lines, #hits
end

local function clip_lines(lines, line_width)
  local out = {}
  for i, line in ipairs(lines) do
    if type(line) == "string" then
      out[i] = ui.fit(line, line_width)
    else
      out[i] = ui.clip_segments(line, line_width)
    end
  end
  return out
end

local function set_quickfix(query, rows)
  local items = {}
  for _, row in ipairs(rows) do
    items[#items + 1] = {
      filename = row.path,
      lnum = row.line,
      col = 1,
      text = row.text,
    }
  end
  vim.fn.setqflist({}, "r", { title = tr("NoteE: 搜索 ", "NoteE: search ") .. query, items = items })
end

function M.search_root(root, args)
  local data, err = run_cli(root, args)
  if not data then
    echo(tr("NoteE: 搜索失败：", "NoteE: Search failed: ") .. (err or tr("未知错误", "unknown error")), "WarningMsg")
    return false
  end
  local float_width = ui.float_width(0.85, 110)
  local rows, lines, notes = build_rows(data, root, float_width)
  local query = data.query or args.query
  set_quickfix(query, rows)

  local body = {}
  if #rows == 0 then
    body[#body + 1] = { { tr("（没有匹配的笔记）", "(no matching notes)"), "NoteeMeta" } }
  else
    vim.list_extend(body, lines)
  end
  local warnings = data.warnings or {}
  if #warnings > 0 then
    body[#body + 1] = ""
    body[#body + 1] = { { tr("警告（%d）", "Warnings (%d)"):format(#warnings), "NoteeHeading" } }
    for _, warning in ipairs(warnings) do
      body[#body + 1] = { { "  " .. ui.fit(warning, math.max(1, float_width - 2)), "NoteeWarning" } }
    end
  end
  body[#body + 1] = ""
  body[#body + 1] = { { tr("j/k 选择 · Enter 跳转 · q 关闭", "j/k select · Enter jump · q close"), "NoteeHint" } }
  body = clip_lines(body, float_width)

  if open_float_state then
    ui.close_float(open_float_state)
    open_float_state = nil
  end
  local short_query = ui.fit(query, math.max(8, float_width - 34))
  local title = #rows == 0
    and tr(" NoteE 搜索 · %s · 没有匹配 ", " NoteE search · %s · no matches "):format(short_query)
    or tr(" NoteE 搜索 · %s · %d 篇 / %d 处 ", " NoteE search · %s · notes %d / matches %d "):format(short_query, notes, #rows)
  local s = ui.open_float(title, body, "notee-search", 0.85, 0.7, 110)
  open_float_state = s
  pcall(function()
    vim.wo[s.win].cursorline = true
    vim.wo[s.win].cursorlineopt = "line"
  end)
  vim.keymap.set("n", "<CR>", function()
    local row = rows[vim.api.nvim_win_get_cursor(0)[1]]
    if row then
      vim.schedule(function()
        ui.close_float(s)
        if open_float_state == s then
          open_float_state = nil
        end
        ui.jump_to(row.path, row.line)
      end)
    end
  end, { buffer = s.buf, nowait = true, desc = tr("NoteE: 跳到搜索结果", "NoteE: Jump to search result") })
  if #rows == 0 then
    echo(tr("NoteE: 没有匹配「%s」", "NoteE: No matches for “%s”"):format(query))
  end
  return true
end

function M.open(buf, fargs)
  buf = buf or vim.api.nvim_get_current_buf()
  local root = vim.b[buf].notee_root
    or require("notee.links").find_vault(vim.api.nvim_buf_get_name(buf))
  if not root then
    echo(tr("NoteE: 当前 buffer 不在 NoteE 笔记库内", "NoteE: Current buffer is outside a NoteE vault"), "WarningMsg")
    return false
  end
  local args, err = parse_args(fargs or {})
  if not args then
    echo("NoteE: " .. err, "WarningMsg")
    return false
  end
  if args.query == "" then
    vim.ui.input({ prompt = tr("NoteE 搜索：", "NoteE search: ") }, function(input)
      local query = trim(input or "")
      if query == "" then
        if input ~= nil then
          echo(tr("NoteE: 搜索词不能为空", "NoteE: Enter a search query"), "WarningMsg")
        end
        return
      end
      args.query = query
      M.search_root(root, args)
    end)
    return true
  end
  return M.search_root(root, args)
end

return M
