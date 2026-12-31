-- Show a small read-only result below the first line. Verification runs in a
-- second CLI process so even a large query never delays the cached output.
local tr = require("notee.language").text
local M = {}
local ns = vim.api.nvim_create_namespace("notee_preview")
local views = {}

local function active(buf)
  return vim.api.nvim_buf_is_loaded(buf) and vim.b[buf].notee_attached
    and vim.fn.bufwinid(buf) ~= -1
end

local function dirty(buf, view)
  if vim.bo[buf].modified then
    return true
  end
  if view.data and view.data.has_queries then
    -- A new or previously unmatched note can join a query after saving.
    for _, other in ipairs(vim.api.nvim_list_bufs()) do
      if vim.api.nvim_buf_is_loaded(other) and vim.bo[other].modified
        and vim.b[other].notee_root == view.root then
        return true
      end
    end
  end
  return false
end

local function clean(line)
  return line:gsub("%c", " "):gsub("\194[\128-\159]", " ")
end

local function timestamp(entry)
  return os.date("%Y-%m-%d %H:%M:%S", math.floor(entry.started_at_ms / 1000))
end

local function show(buf, view, full)
  local data = view.data
  local success = type(data.last_success) == "table" and data.last_success
  local attempt = type(data.last_attempt) == "table" and data.last_attempt
  local failed = attempt and attempt.status ~= "ok"
  local modified = success and dirty(buf, view)
  view.modified = modified
  local message = modified and tr("尚未核对 · 有未保存的笔记", "Not verified · Unsaved notes") or data.message
  local hl = failed and "NoteeOutputErr" or ((modified or data.status ~= "matched") and "NoteeWarning" or "NoteeOutputOk")
  local lines = { "NoteE · " .. clean(message) }
  if failed then
    local labels = {
      started = tr("最近一次运行未确认完成", "Last run not confirmed complete"),
      timeout = tr("最近一次运行超时", "Last run timed out"),
      error = tr("最近一次运行失败", "Last run failed"),
    }
    lines[#lines + 1] = labels[attempt.status] .. " · " .. timestamp(attempt)
  end
  local function append(text, truncated)
    for _, line in ipairs(vim.split(text:gsub("\n$", ""), "\n", { plain = true })) do
      lines[#lines + 1] = clean(line)
    end
    if truncated then
      lines[#lines + 1] = tr("…（预览已截断）", "… (preview truncated)")
    end
  end
  if success then
    lines[#lines + 1] = tr("上次成功 · ", "Last success · ") .. timestamp(success)
    append(success.stdout ~= "" and success.stdout or tr("（无输出）", "(no output)"), success.truncated)
  end
  if failed and attempt.error ~= "" then
    lines[#lines + 1] = tr("-- 最近一次错误 --", "-- Last error --")
    append(attempt.error, attempt.truncated)
  end
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  if require("notee").config.preview ~= false and (data.status ~= "missing" or attempt) then
    local virtual = {}
    for i = 1, math.min(4, #lines) do
      virtual[i] = { { "  │ " .. lines[i], i == 1 and hl or "NoteeMeta" } }
    end
    if #lines > 4 then
      virtual[#virtual + 1] = { { "  │ … :NoteePreview", "NoteeHint" } }
    end
    vim.api.nvim_buf_set_extmark(buf, ns, 0, 0, { virt_lines = virtual })
  end
  if full and vim.api.nvim_get_current_buf() == buf then
    require("notee.run").show_output(lines, hl)
  end
end

local function forget(buf)
  local view = views[buf]
  views[buf] = nil
  if view and view.job then
    pcall(view.job.kill, view.job, 15)
  end
  if vim.api.nvim_buf_is_loaded(buf) then
    vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  end
end

function M.refresh(buf, full)
  local cfg = require("notee").config
  if not active(buf) or (cfg.preview == false and not full) then
    return
  end
  forget(buf)
  local path = vim.api.nvim_buf_get_name(buf)
  local root = require("notee.links").find_vault(path)
  if not root or (not full and not vim.uv.fs_stat(root .. "/.state/rendered/v1")) then
    return
  end
  local view = { root = root, tick = vim.api.nvim_buf_get_changedtick(buf) }
  views[buf] = view

  local function request(cached)
    local args = { cfg.bin, "--root", root, "--json", "preview", path }
    if cached then
      args[#args + 1] = "--cached"
    end
    local ok, job = pcall(vim.system, args, { text = true }, vim.schedule_wrap(function(result)
      if views[buf] ~= view or not active(buf) or vim.api.nvim_buf_get_name(buf) ~= path
        or (vim.api.nvim_buf_get_changedtick(buf) ~= view.tick and not vim.bo[buf].modified) then
        return
      end
      view.job = nil
      local decoded, response = pcall(vim.json.decode, result.stdout or "")
      if not decoded or type(response) ~= "table" or type(response.preview) ~= "table" then
        if full then
          vim.notify(tr("NoteE: 无法读取预览", "NoteE: Could not read preview"), vim.log.levels.WARN)
        end
        return
      end
      view.data = response.preview
      local verify = cached and view.data.status == "unverified" and not dirty(buf, view)
      show(buf, view, full and not verify)
      if verify then
        request(false)
      end
    end))
    if ok then
      view.job = job
    elseif full then
      vim.notify(tostring(job), vim.log.levels.WARN)
    end
  end
  -- FileType, BufEnter and BufWinEnter can all fire for the same open.
  vim.schedule(function()
    if views[buf] == view and active(buf) then
      request(true)
    end
  end)
end

function M.open(buf)
  if not active(buf) then
    vim.notify(tr("NoteE: 当前缓冲区不是 NoteE 笔记", "NoteE: Current buffer is not a NoteE note"), vim.log.levels.WARN)
    return
  end
  M.refresh(buf, true)
end

function M.setup(group)
  vim.api.nvim_create_autocmd({ "BufWinLeave", "BufUnload" }, {
    group = group,
    callback = function(event)
      if views[event.buf] then
        forget(event.buf)
      end
    end,
  })
  vim.api.nvim_create_autocmd({ "BufEnter", "BufFilePost", "BufWinEnter" }, {
    group = group,
    callback = function(event)
      if vim.b[event.buf].notee_attached then
        M.refresh(event.buf)
      end
    end,
  })
  vim.api.nvim_create_autocmd({ "TextChanged", "TextChangedI", "TextChangedP", "BufWritePost" }, {
    group = group,
    callback = function(event)
      local root = vim.b[event.buf].notee_root
      if not root then
        return
      end
      for buf, view in pairs(views) do
        if view.root == root and active(buf) and (buf == event.buf or (view.data and view.data.has_queries)) then
          if view.data and dirty(buf, view) then
            if not view.modified and type(view.data.last_success) == "table" then
              show(buf, view, false)
            end
          elseif event.event == "BufWritePost" or view.modified then
            M.refresh(buf)
          end
        end
      end
    end,
  })
end

return M
