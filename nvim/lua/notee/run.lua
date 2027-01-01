local tr = require("notee.language").text
local M = {}

local ns = vim.api.nvim_create_namespace("notee_output")
local output = {}

local function cfg()
  return require("notee").config
end

local function error_msg(msg)
  vim.api.nvim_echo({ { msg, "ErrorMsg" } }, true, {})
end

local function error_text(data)
  local err = type(data) == "table" and data.error or nil
  if type(err) == "table" then
    return err.message or tostring(err)
  end
  return type(err) == "string" and err or nil
end

local function decode(stdout)
  local ok, data = pcall(vim.json.decode, stdout or "")
  return ok and type(data) == "table" and data or nil
end

--- Ask the Rust CLI to parse a note (single source of truth for metadata).
local function metadata(note_path, root, command, reverse)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    return nil, tr("找不到可执行文件 `%s`（检查 PATH）", "Executable `%s` not found (check PATH)"):format(bin)
  end
  local args = root and root ~= "" and { bin, "--root", root, "--json", command, note_path }
    or { bin, "--json", command, note_path }
  if reverse then
    args[#args + 1] = "--reverse"
  end
  local ok, result = pcall(function()
    return vim.system(args, { text = true }):wait()
  end)
  if not ok then
    return nil, tr("无法启动 notee: ", "Could not start notee: ") .. tostring(result)
  end
  local data = decode(result.stdout)
  if not data then
    return nil, tr("%s 输出无法解析: ", "Could not parse %s output: "):format(command)
      .. ((result.stderr and result.stderr ~= "") and result.stderr or (tr("退出码 ", "exit ") .. tostring(result.code)))
  end
  if data.ok ~= true then
    return nil, error_text(data) or result.stderr or (tr("退出码 ", "exit ") .. tostring(result.code))
  end
  return data
end

function M.inspect(note_path, root)
  return metadata(note_path, root, "inspect")
end

function M.required_inputs(note_path, root)
  local data, err = M.inspect(note_path, root)
  if not data then
    return nil, err
  end
  local names, seen = {}, {}
  for _, input in ipairs(data.inputs or {}) do
    if input.required == true and type(input.name) == "string" and not seen[input.name] then
      seen[input.name] = true
      names[#names + 1] = input.name
    end
  end
  return names
end

local function output_buf()
  if output.buf and vim.api.nvim_buf_is_valid(output.buf) then
    return output.buf
  end
  local buf = vim.api.nvim_create_buf(false, true)
  vim.bo[buf].buftype, vim.bo[buf].bufhidden, vim.bo[buf].swapfile = "nofile", "hide", false
  vim.bo[buf].modifiable, vim.bo[buf].buflisted, vim.bo[buf].filetype = false, false, "notee-output"
  for _, key in ipairs({ "q", "<Esc>" }) do
    vim.keymap.set("n", key, function()
      M.clear()
    end, { buffer = buf, nowait = true, desc = tr("NoteE: 关闭输出", "NoteE: Close output") })
  end
  output.buf = buf
  return buf
end

function M.show_output(lines, header_hl)
  local buf = output_buf()
  vim.bo[buf].modifiable = true
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local function mark(row, hl)
    local line = lines[row + 1]
    if line and #line > 0 then
      vim.api.nvim_buf_set_extmark(buf, ns, row, 0, {
        end_row = row,
        end_col = #line,
        hl_group = hl,
        priority = 10,
      })
    end
  end
  mark(0, header_hl)
  for i = 2, #lines do
    local line = lines[i]
    if line:match("^%-%- ") then
      mark(i - 1, "NoteeHeading")
    elseif line:match("^notee: ") then
      mark(i - 1, "NoteeErr")
    elseif line == tr("（无输出）", "(no output)") then
      mark(i - 1, "NoteeMeta")
    end
  end
  local src_win = vim.api.nvim_get_current_win()
  local win = output.win
  if not (win and vim.api.nvim_win_is_valid(win) and vim.api.nvim_win_get_buf(win) == buf) then
    win = vim.fn.win_findbuf(buf)[1]
    if not win then
      vim.cmd("botright " .. tostring(cfg().output_height or 12) .. "split")
      win = vim.api.nvim_get_current_win()
      vim.api.nvim_win_set_buf(win, buf)
      if vim.api.nvim_win_is_valid(src_win) then
        vim.api.nvim_set_current_win(src_win)
      end
    end
    output.win = win
  end
  for opt, value in pairs({
    number = false,
    relativenumber = false,
    signcolumn = "no",
    foldcolumn = "0",
    wrap = true,
    linebreak = true,
    spell = false,
    list = false,
    cursorline = false,
  }) do
    vim.wo[win][opt] = value
  end
  pcall(
    vim.api.nvim_win_set_height,
    win,
    math.max(3, math.min(cfg().output_height or 12, math.max(3, vim.o.lines - 3)))
  )
end

local function quickfix_items(note_path, stderr)
  if not stderr or stderr == "" then
    return {}
  end
  local lines = vim.split(stderr, "\n", { plain = true })
  local summary = ""
  for i = #lines, 1, -1 do
    summary = lines[i]:match("^%s*(.-)%s*$")
    if summary ~= "" then
      break
    end
  end
  if summary == "" then
    return {}
  end
  local real_note = vim.uv.fs_realpath(note_path) or vim.fs.normalize(note_path)
  local items, seen = {}, {}
  for _, line in ipairs(lines) do
    local path, lnum = line:match('File "([^"]+)", line (%d+)')
    if path and (vim.uv.fs_realpath(path) or vim.fs.normalize(path)) == real_note and not seen[lnum] then
      seen[lnum] = true
      items[#items + 1] = { filename = note_path, lnum = tonumber(lnum), col = 1, text = summary, type = "E" }
    end
  end
  if #items == 0 then
    items[1] = { filename = note_path, lnum = 1, col = 1, text = summary, type = "E" }
  end
  return items
end

local function handle_result(ctx, command, result)
  local data = decode(result.stdout)
  if not data then
    local lines = {
      tr("NoteE %s · 失败 · 退出码 %s · %s", "NoteE %s · FAILED · exit %s · %s"):format(
        command,
        tostring(result.code),
        vim.fn.fnamemodify(ctx.note_path, ":t")
      ),
    }
    for _, text in ipairs({ result.stdout, result.stderr }) do
      if text and text ~= "" then
        vim.list_extend(lines, vim.split(text, "\n", { plain = true }))
      end
    end
    M.show_output(lines, "NoteeOutputErr")
    error_msg(tr("NoteE: %s 失败（退出码 %s）", "NoteE: %s failed (exit %s)"):format(command, tostring(result.code)))
    return
  end

  local ok, err = data.ok == true, error_text(data)
  local parts = { "NoteE " .. command, ok and tr("成功", "ok") or tr("失败", "FAILED") }
  if data.blocks ~= nil then
    local blocks = tonumber(data.blocks) or 0
    parts[#parts + 1] = tostring(data.blocks) .. tr(" 个代码块", blocks == 1 and " block" or " blocks")
  end
  if data.duration_ms ~= nil then
    parts[#parts + 1] = tostring(data.duration_ms) .. " ms"
  end
  if ok and command == "run" and data.output_written and data.output_path then
    parts[#parts + 1] = "→ " .. vim.fn.fnamemodify(data.output_path, ":~:.")
  end
  parts[#parts + 1] = vim.fn.fnamemodify(ctx.note_path, ":t")
  local lines, body_added = { table.concat(parts, " · "), "" }, false
  local function add(label, text)
    if text and text ~= "" then
      if body_added then
        lines[#lines + 1] = ""
      end
      if label then
        lines[#lines + 1] = label
      end
      vim.list_extend(lines, vim.split(text, "\n", { plain = true }))
      body_added = true
    end
  end
  add(nil, data.stdout)
  add(tr("-- 标准错误 --", "-- stderr --"), data.stderr)
  if not ok and err and err ~= "" then
    add(nil, "notee: " .. err)
  end
  if not body_added and ok then
    lines[#lines + 1] = tr("（无输出）", "(no output)")
  end
  if not ok then
    local items = quickfix_items(ctx.note_path, data.stderr)
    if #items > 0 then
      vim.fn.setqflist({}, "r", {
        title = "NoteE: " .. vim.fn.fnamemodify(ctx.note_path, ":~:."),
        items = items,
      })
      lines[#lines + 1] = ""
      local noun = #items == 1 and "error" or "errors"
      lines[#lines + 1] = tr(
        "-- quickfix: %d 个错误 · :copen --",
        "-- quickfix: %d " .. noun .. " · :copen --"
      ):format(#items)
    end
  end
  M.show_output(lines, ok and "NoteeOutputOk" or "NoteeOutputErr")
  if not ok then
    error_msg(tr("NoteE: %s 失败%s", "NoteE: %s failed%s"):format(command, err and err ~= "" and (" · " .. err) or ""))
  end
end

local function prepare(buf)
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    error_msg(tr("NoteE: 当前 buffer 不是 NoteE 笔记（库根需要 .notee 标记）", "NoteE: Current buffer is not a NoteE note (vault root needs a .notee marker)"))
    return nil
  end
  local path = vim.api.nvim_buf_get_name(buf)
  if path == "" then
    error_msg(tr("NoteE: 笔记还没有文件名，先保存", "NoteE: Save this unnamed note first"))
    return nil
  end
  if vim.bo[buf].modified then
    local ok, err = pcall(vim.api.nvim_buf_call, buf, function()
      vim.cmd("silent update")
    end)
    if not ok then
      error_msg(tr("NoteE: 保存失败: ", "NoteE: Save failed: ") .. tostring(err))
      return nil
    end
  end
  return { buf = buf, root = vim.b[buf].notee_root, note_path = path }
end

local function run_command(ctx, command, extra)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    error_msg(tr("NoteE: 找不到可执行文件 `%s`（检查 PATH）", "NoteE: Executable `%s` not found (check PATH)"):format(bin))
    return
  end
  local args = {
    bin,
    "--root",
    ctx.root,
    "--json",
    "--timeout",
    tostring(cfg().timeout or 30),
    command,
    ctx.note_path,
  }
  if extra then
    vim.list_extend(args, extra)
  end
  vim.api.nvim_echo({ { command == "run" and tr("NoteE: 正在运行…", "NoteE: Running…") or tr("NoteE: 正在检查…", "NoteE: Checking…"), "Comment" } }, false, {})
  local ok, err = pcall(vim.system, args, { text = true }, function(result)
    vim.schedule(function()
      handle_result(ctx, command, result)
      if command == "run" and ctx.buf then
        require("notee.preview").refresh(ctx.buf)
      end
    end)
  end)
  if not ok then
    error_msg(tr("NoteE: 无法启动 notee: ", "NoteE: Could not start notee: ") .. tostring(err))
  end
end

local function description(dep)
  local text = ("L%d @depends %s = [[%s]] → %s"):format(dep.line, dep.var, dep.target, vim.fn.strtrans(dep.path))
  if dep.needs_confirmation then
    if type(dep.previous) == "table" then
      text = text .. tr("（原为 [[%s]] → %s）", " (was [[%s]] → %s)"):format(
        vim.fn.strtrans(dep.previous.target), vim.fn.strtrans(dep.previous.path))
    end
    text = text .. tr(" · 待确认", " · confirm binding")
  end
  return text
end

local function show_deps(buf, reverse)
  local root = vim.b[buf].notee_root
  if not root then
    return error_msg(tr("NoteE: 当前缓冲区不是 NoteE 笔记", "NoteE: Current buffer is not a NoteE note"))
  end
  local data, err = metadata(vim.api.nvim_buf_get_name(buf), root, "deps", reverse)
  if not data then
    return error_msg("NoteE: " .. err)
  end
  local lines = { tr("NoteE · 磁盘上的 @depends", "NoteE · @depends on disk") }
  for _, item in ipairs(data.dependencies or {}) do
    lines[#lines + 1] = description(item)
  end
  for _, item in ipairs(data.consumers or {}) do
    lines[#lines + 1] = ("%s:%d · @depends %s = [[%s]]"):format(
      vim.fn.strtrans(item.source), item.line, item.var, item.target)
  end
  if #lines == 1 then
    lines[2] = tr("（无）", "(none)")
  end
  M.show_output(lines, "NoteeMeta")
end

function M.dependencies(buf)
  show_deps(buf, false)
end

function M.dependents(buf)
  show_deps(buf, true)
end

local function changed()
  error_msg(tr("NoteE: 笔记已变化，请重新核对", "NoteE: Note changed. Review it again."))
  return false
end

-- Ignore access time: inspecting a report can itself change it.
local function revision(path)
  local stat = vim.uv.fs_stat(path)
  return stat and { stat.dev, stat.ino, stat.size, stat.mtime, stat.ctime }
end

local function confirm_bindings(ctx, extra)
  -- An unopened report has no buffer. Always check its actual dependencies.
  local lines = ctx.buf and vim.api.nvim_buf_get_lines(ctx.buf, 0, -1, false)
  if not ctx.report and not vim.iter(lines):any(function(line) return line:find("@depends", 1, true) end) then
    return true
  end
  local data, err = metadata(ctx.note_path, ctx.root, "deps")
  if not data then
    error_msg("NoteE: " .. err)
    return false
  end
  if ctx.report then
    -- A picker or input prompt can stay open while files move or links change.
    local direct = vim.iter(data.dependencies):any(function(dep)
      return vim.uv.fs_realpath(ctx.root .. "/" .. dep.path) == ctx.source
    end)
    if not direct then
      return changed()
    end
  elseif #data.dependencies == 0 then
    return true
  end
  local function unchanged()
    if ctx.report and (not ctx.source_unchanged() or not vim.deep_equal(ctx.revision, revision(ctx.note_path))) then
      return changed()
    end
    if ctx.buf then
      local ok, disk = pcall(vim.fn.readfile, ctx.note_path)
      if not ok or not vim.deep_equal(disk, lines) or vim.bo[ctx.buf].modified then
        return changed()
      end
    end
    return true
  end
  if not unchanged() then
    return false
  end
  local prompt = {}
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(buf) and vim.b[buf].notee_root == ctx.root and vim.bo[buf].modified then
      prompt[1] = tr("库中有未保存的笔记。本次只读取磁盘内容。", "Unsaved notes in this vault. This run reads only saved files.")
      break
    end
  end
  for _, dep in ipairs(data.dependencies) do
    if dep.needs_confirmation then
      prompt[#prompt + 1] = description(dep)
    end
    -- Assert even unchanged paths, since files can move while prompting.
    vim.list_extend(extra, { "--bind", dep.var .. "=" .. dep.path })
  end
  vim.list_extend(extra, { "--review-id", data.review_id })
  if #prompt > 0 then
    prompt[#prompt + 1] = ctx.report
      and tr("按以上绑定运行报告 %s？", "Run report %s with these bindings?"):format(vim.fn.strtrans(ctx.report))
      or tr("按以上绑定运行当前笔记？", "Run the current note with these bindings?")
    if vim.fn.confirm(table.concat(prompt, "\n"), tr("取消(&C)\n运行(&R)", "&Cancel\n&Run"), 1) ~= 2 then
      return false
    end
  end
  return unchanged()
end

local function run_note(ctx)
  local names, err = M.required_inputs(ctx.note_path, ctx.root)
  if not names then
    error_msg(tr("NoteE: 读取 @input 声明失败: ", "NoteE: Could not read @input declarations: ") .. tostring(err))
    return
  end
  local extra = {}
  for _, name in ipairs(names) do
    vim.list_extend(extra, { "--input", name .. "=" .. vim.fn.input(name .. ": ") })
  end
  if confirm_bindings(ctx, extra) then
    run_command(ctx, "run", extra)
  end
end

function M.run_current()
  local ctx = prepare(vim.api.nvim_get_current_buf())
  if ctx then
    run_note(ctx)
  end
end

function M.refresh(buf)
  local ctx = prepare(buf)
  if not ctx then
    return
  end
  local source = vim.uv.fs_realpath(ctx.note_path)
  local saved = revision(ctx.note_path)
  local data, err = metadata(ctx.note_path, ctx.root, "deps", true)
  if not data then
    return error_msg("NoteE: " .. err)
  end
  local reports, seen = {}, {}
  for _, item in ipairs(data.consumers) do
    if seen[item.source] == nil then
      reports[#reports + 1] = item.source
      seen[item.source] = revision(ctx.root .. "/" .. item.source) or false
    end
  end
  if #reports == 0 then
    return vim.api.nvim_echo({ { tr("NoteE: 没有直接依赖此笔记的报告", "NoteE: No reports depend directly on this note") } },
      true, {})
  end
  local function source_unchanged()
    return source and saved and vim.deep_equal(saved, revision(source))
      and vim.api.nvim_buf_is_loaded(buf) and not vim.bo[buf].modified
      and vim.uv.fs_realpath(vim.api.nvim_buf_get_name(buf)) == source
  end
  vim.ui.select(reports, {
    prompt = tr("选择要运行的报告（将执行 Python）", "Choose a report to run (executes Python)"),
    format_item = vim.fn.strtrans,
  }, function(report)
    if not report then
      return
    end
    if not source_unchanged() then
      return changed()
    end
    local path = ctx.root .. "/" .. report
    local target = vim.uv.fs_realpath(path)
    if not target or target == source or not vim.deep_equal(seen[report], revision(path)) then
      return changed()
    end
    local report_buf
    for _, b in ipairs(vim.api.nvim_list_bufs()) do
      if vim.api.nvim_buf_is_loaded(b) and vim.uv.fs_realpath(vim.api.nvim_buf_get_name(b)) == target then
        if vim.bo[b].modified then
          return error_msg(tr("NoteE: 请先保存报告 %s", "NoteE: Save report %s first"):format(vim.fn.strtrans(report)))
        end
        report_buf = b
      end
    end
    run_note({
      buf = report_buf,
      root = ctx.root,
      note_path = path,
      report = report,
      source = source,
      revision = seen[report],
      source_unchanged = source_unchanged,
    })
  end)
end

function M.check_current()
  local ctx = prepare(vim.api.nvim_get_current_buf())
  if ctx then
    run_command(ctx, "check", nil)
  end
end

function M.clear()
  if output.win and vim.api.nvim_win_is_valid(output.win) then
    pcall(vim.api.nvim_win_close, output.win, true)
  end
  if output.buf and vim.api.nvim_buf_is_valid(output.buf) then
    pcall(vim.api.nvim_buf_delete, output.buf, { force = true })
  end
  output.win, output.buf = nil, nil
  local qf = vim.fn.getqflist({ title = 1 })
  if qf and qf.title and qf.title:find("NoteE", 1, true) then
    vim.fn.setqflist({}, "r", { title = "", items = {} })
  end
end

return M
