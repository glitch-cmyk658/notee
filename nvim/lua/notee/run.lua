local M = {}

local ns = vim.api.nvim_create_namespace("notee_output")
local output = { buf = nil, win = nil }

local function cfg()
  return require("notee").config
end

local function echo(msg, hl, history)
  vim.api.nvim_echo({ { msg, hl or "Comment" } }, history or false, {})
end

local function error_msg(msg)
  vim.api.nvim_echo({ { msg, "ErrorMsg" } }, true, {})
end

local function error_text(data)
  if type(data) == "table" then
    local err = data.error
    if type(err) == "table" then
      return err.message or tostring(err)
    elseif type(err) == "string" then
      return err
    end
  end
  return nil
end

--- Ask the Rust CLI to parse a note (single source of truth for metadata).
function M.inspect(note_path, root)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    return nil, ("找不到可执行文件 `%s`（检查 PATH）"):format(bin)
  end
  local args = { bin }
  if root and root ~= "" then
    vim.list_extend(args, { "--root", root })
  end
  vim.list_extend(args, { "--json", "inspect", note_path })
  local ok, result = pcall(function()
    return vim.system(args, { text = true }):wait()
  end)
  if not ok then
    return nil, "无法启动 notee: " .. tostring(result)
  end
  local decode_ok, data = pcall(vim.json.decode, result.stdout or "")
  if not decode_ok or type(data) ~= "table" then
    local detail = (result.stderr and result.stderr ~= "") and result.stderr
      or ("exit " .. tostring(result.code))
    return nil, "inspect 输出无法解析: " .. detail
  end
  if data.ok ~= true then
    return nil, error_text(data) or result.stderr or ("exit " .. tostring(result.code))
  end
  return data
end

--- Required `@input` names, parsed by `notee inspect --json`.
function M.required_inputs(note_path, root)
  local data, err = M.inspect(note_path, root)
  if not data then
    return nil, err
  end
  local names, seen = {}, {}
  for _, input in ipairs(data.inputs or {}) do
    if input.required == true and type(input.name) == "string" and not seen[input.name] then
      seen[input.name] = true
      table.insert(names, input.name)
    end
  end
  return names
end

local function ensure_output_buf()
  if output.buf and vim.api.nvim_buf_is_valid(output.buf) then
    return output.buf
  end
  local buf = vim.api.nvim_create_buf(false, true)
  vim.bo[buf].buftype = "nofile"
  vim.bo[buf].bufhidden = "hide"
  vim.bo[buf].swapfile = false
  vim.bo[buf].modifiable = false
  vim.bo[buf].buflisted = false
  vim.bo[buf].filetype = "notee-output"
  vim.keymap.set("n", "q", function()
    M.clear()
  end, { buffer = buf, nowait = true, desc = "NoteE: 关闭输出" })
  vim.keymap.set("n", "<Esc>", function()
    M.clear()
  end, { buffer = buf, nowait = true, desc = "NoteE: 关闭输出" })
  output.buf = buf
  return buf
end

local function show_output(lines, header_hl)
  local outbuf = ensure_output_buf()
  vim.bo[outbuf].modifiable = true
  vim.api.nvim_buf_set_lines(outbuf, 0, -1, false, lines)
  vim.bo[outbuf].modifiable = false
  vim.api.nvim_buf_clear_namespace(outbuf, ns, 0, -1)
  if #lines > 0 and #lines[1] > 0 then
    vim.api.nvim_buf_set_extmark(outbuf, ns, 0, 0, {
      end_row = 0,
      end_col = #lines[1],
      hl_group = header_hl,
      priority = 10,
    })
  end

  local src_win = vim.api.nvim_get_current_win()
  local win = output.win
  if not (win and vim.api.nvim_win_is_valid(win) and vim.api.nvim_win_get_buf(win) == outbuf) then
    local wins = vim.fn.win_findbuf(outbuf)
    if #wins > 0 then
      win = wins[1]
    else
      vim.cmd("botright " .. tostring(cfg().output_height or 12) .. "split")
      win = vim.api.nvim_get_current_win()
      vim.api.nvim_win_set_buf(win, outbuf)
      if vim.api.nvim_win_is_valid(src_win) then
        vim.api.nvim_set_current_win(src_win)
      end
    end
    output.win = win
  end

  vim.wo[win].number = false
  vim.wo[win].relativenumber = false
  vim.wo[win].signcolumn = "no"
  vim.wo[win].foldcolumn = "0"
  vim.wo[win].wrap = true
  vim.wo[win].linebreak = true
  vim.wo[win].spell = false
  vim.wo[win].list = false
  vim.wo[win].cursorline = false
  local max_height = math.max(3, vim.o.lines - 3)
  pcall(
    vim.api.nvim_win_set_height,
    win,
    math.max(3, math.min(cfg().output_height or 12, max_height))
  )
end

local function quickfix_items(note_path, stderr)
  if not stderr or stderr == "" then
    return {}
  end
  local lines = vim.split(stderr, "\n", { plain = true })
  local summary = ""
  for i = #lines, 1, -1 do
    local line = lines[i]:match("^%s*(.-)%s*$")
    if line ~= "" then
      summary = line
      break
    end
  end
  if summary == "" then
    return {}
  end
  local real_note = vim.uv.fs_realpath(note_path) or vim.fs.normalize(note_path)
  local items = {}
  local seen = {}
  for _, line in ipairs(lines) do
    local path, lnum = line:match('File "([^"]+)", line (%d+)')
    if path then
      local real_path = vim.uv.fs_realpath(path) or vim.fs.normalize(path)
      if real_path == real_note and not seen[lnum] then
        seen[lnum] = true
        table.insert(items, {
          filename = note_path,
          lnum = tonumber(lnum),
          col = 1,
          text = summary,
          type = "E",
        })
      end
    end
  end
  if #items == 0 then
    table.insert(items, {
      filename = note_path,
      lnum = 1,
      col = 1,
      text = summary,
      type = "E",
    })
  end
  return items
end

local function handle_result(ctx, command, result)
  local ok_json, data = pcall(vim.json.decode, result.stdout or "")
  if not ok_json or type(data) ~= "table" then
    local lines = {
      ("NoteE %s · FAILED · exit %s · %s"):format(
        command,
        tostring(result.code),
        vim.fn.fnamemodify(ctx.note_path, ":t")
      ),
    }
    if result.stdout and result.stdout ~= "" then
      vim.list_extend(lines, vim.split(result.stdout, "\n", { plain = true }))
    end
    if result.stderr and result.stderr ~= "" then
      vim.list_extend(lines, vim.split(result.stderr, "\n", { plain = true }))
    end
    show_output(lines, "NoteeOutputErr")
    error_msg(("NoteE: %s failed (exit %s)"):format(command, tostring(result.code)))
    return
  end

  local ok = data.ok == true
  local err = data.error
  if type(err) == "table" then
    err = err.message
  end
  local name = vim.fn.fnamemodify(ctx.note_path, ":t")
  local parts = { "NoteE " .. command }
  if ok then
    table.insert(parts, "ok")
  else
    table.insert(parts, "FAILED")
  end
  if data.blocks ~= nil then
    table.insert(parts, tostring(data.blocks) .. " block(s)")
  end
  if data.duration_ms ~= nil then
    table.insert(parts, tostring(data.duration_ms) .. " ms")
  end
  if ok and command == "run" and data.output_written and data.output_path then
    table.insert(parts, "→ " .. vim.fn.fnamemodify(data.output_path, ":~:."))
  end
  table.insert(parts, name)
  local header = table.concat(parts, " · ")

  local lines = { header, "" }
  local body_added = false
  local function add_section(label, text)
    if text and text ~= "" then
      if body_added then
        table.insert(lines, "")
      end
      if label then
        table.insert(lines, label)
      end
      vim.list_extend(lines, vim.split(text, "\n", { plain = true }))
      body_added = true
    end
  end

  add_section(nil, data.stdout)
  add_section("-- stderr --", data.stderr)
  if not ok and err and err ~= "" then
    add_section(nil, "notee: " .. err)
  end
  if not body_added and ok then
    body_added = true
    table.insert(lines, "(no output)")
  end

  if not ok then
    local items = quickfix_items(ctx.note_path, data.stderr)
    if #items > 0 then
      vim.fn.setqflist({}, "r", {
        title = "NoteE: " .. vim.fn.fnamemodify(ctx.note_path, ":~:."),
        items = items,
      })
      table.insert(lines, "")
      table.insert(lines, ("-- quickfix: %d error(s) · :copen --"):format(#items))
    end
  end

  show_output(lines, ok and "NoteeOutputOk" or "NoteeOutputErr")
  if not ok then
    error_msg(
      ("NoteE: %s failed%s"):format(command, err and err ~= "" and (" · " .. err) or "")
    )
  end
end

local function prepare(buf)
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    error_msg("NoteE: 当前 buffer 不是 NoteE 笔记（库根需要 .notee 标记）")
    return nil
  end
  local path = vim.api.nvim_buf_get_name(buf)
  if path == "" then
    error_msg("NoteE: 笔记还没有文件名，先保存")
    return nil
  end
  if vim.bo[buf].modified then
    local ok, err = pcall(vim.api.nvim_buf_call, buf, function()
      vim.cmd("silent update")
    end)
    if not ok then
      error_msg("NoteE: 保存失败: " .. tostring(err))
      return nil
    end
  end
  return {
    buf = buf,
    root = vim.b[buf].notee_root,
    note_path = path,
  }
end

local function run_command(ctx, command, extra_args)
  local bin = cfg().bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    error_msg(("NoteE: 找不到可执行文件 `%s`（检查 PATH）"):format(bin))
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
  if extra_args then
    vim.list_extend(args, extra_args)
  end
  echo(("NoteE: %s…"):format(command), "Comment", false)
  local ok, err = pcall(vim.system, args, { text = true }, function(result)
    vim.schedule(function()
      handle_result(ctx, command, result)
    end)
  end)
  if not ok then
    error_msg("NoteE: 无法启动 notee: " .. tostring(err))
  end
end

function M.run_current()
  local buf = vim.api.nvim_get_current_buf()
  local ctx = prepare(buf)
  if not ctx then
    return
  end
  local names, err = M.required_inputs(ctx.note_path, ctx.root)
  if not names then
    error_msg("NoteE: 读取 @input 声明失败: " .. tostring(err))
    return
  end
  local extra = {}
  for _, name in ipairs(names) do
    local value = vim.fn.input(name .. ": ")
    table.insert(extra, "--input")
    table.insert(extra, name .. "=" .. value)
  end
  run_command(ctx, "run", extra)
end

function M.check_current()
  local ctx = prepare(vim.api.nvim_get_current_buf())
  if not ctx then
    return
  end
  run_command(ctx, "check", nil)
end

function M.clear()
  local win = output.win
  local buf = output.buf
  if win and vim.api.nvim_win_is_valid(win) then
    pcall(vim.api.nvim_win_close, win, true)
  end
  if buf and vim.api.nvim_buf_is_valid(buf) then
    pcall(vim.api.nvim_buf_delete, buf, { force = true })
  end
  output.win, output.buf = nil, nil
  local qf = vim.fn.getqflist({ title = 1 })
  if qf and qf.title and qf.title:find("NoteE", 1, true) then
    vim.fn.setqflist({}, "r", { title = "", items = {} })
  end
end

return M
