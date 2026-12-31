local tr = require("notee.language").text
-- Vault discovery, `notee links --json` cache/overlay and link lookups.
-- Consumed through `notee.links` (public facade).

local M = {}

local normalize = require("notee.ui").normalize

local cache, live = {}, {}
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
    return nil, tr("找不到可执行文件 `%s`（检查 PATH）", "Executable `%s` not found (check PATH)"):format(bin)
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
    return nil, tr("无法启动 notee: ", "Could not start notee: ") .. tostring(result)
  end
  local decoded_ok, data = pcall(vim.json.decode, result.stdout or "")
  if not decoded_ok or type(data) ~= "table" then
    return nil, tr("links 输出无法解析: ", "Could not parse links output: ")
      .. ((result.stderr and result.stderr ~= "") and result.stderr or (tr("退出码 ", "exit ") .. tostring(result.code)))
  end
  if data.ok ~= true then
    local err = type(data.error) == "table" and data.error.message or data.error
    return nil, (type(err) == "string" and err) or result.stderr or (tr("退出码 ", "exit ") .. tostring(result.code))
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

-- Internal helpers shared with notee.links.actions and notee.links.marksman.
M.context_at_cursor = context_at_cursor
M.get_buffer_index = get_buffer_index
M.get_base_index = get_base_index
M.find_note = find_note
M.link_view = link_view
M.resolution_view = resolution_view

return M
