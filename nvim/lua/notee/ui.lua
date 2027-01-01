local tr = require("notee.language").text
-- Shared floating-window and navigation helpers for the Notee nvim plugin.
local M = {}

local ns = vim.api.nvim_create_namespace("notee_float")

function M.trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

function M.normalize(path)
  if not path or path == "" then
    return path
  end
  return vim.fs.normalize(vim.fn.fnamemodify(path, ":p"))
end

function M.echo(text, hl)
  vim.api.nvim_echo({ { text, hl or "Comment" } }, true, {})
end

function M.width(text)
  return vim.fn.strdisplaywidth(text or "")
end

-- Truncate to `max` display columns, preserving CJK/emoji widths.
function M.fit(text, max)
  text = tostring(text or "")
  if max == nil then
    return text
  end
  if max <= 0 then
    return ""
  end
  if M.width(text) <= max then
    return text
  end
  local budget = max - M.width("…")
  if budget < 0 then
    return ""
  end
  local lo, hi = 0, vim.fn.strchars(text)
  while lo < hi do
    local mid = math.ceil((lo + hi) / 2)
    if M.width(vim.fn.strcharpart(text, 0, mid)) <= budget then
      lo = mid
    else
      hi = mid - 1
    end
  end
  return vim.fn.strcharpart(text, 0, lo) .. "…"
end

-- Clip a list of `{ text, hl_group }` segments to a display-column budget.
function M.clip_segments(parts, max)
  local out, used = {}, 0
  for _, seg in ipairs(parts) do
    local text, hl = seg[1] or "", seg[2]
    local w = M.width(text)
    if used + w <= max then
      out[#out + 1] = { text, hl }
      used = used + w
    else
      if max > used then
        out[#out + 1] = { M.fit(text, max - used), hl }
      end
      break
    end
  end
  return out
end

function M.float_width(wr, cap)
  local available = math.max(1, vim.o.columns - 4)
  local desired = math.min(available, math.floor(vim.o.columns * (wr or 0.8)), cap or 110)
  return math.max(math.min(20, available), desired)
end

function M.jump_to(path, lnum)
  local target = M.normalize(path)
  vim.cmd("normal! m'")
  if target ~= M.normalize(vim.api.nvim_buf_get_name(0)) then
    vim.cmd("hide edit " .. vim.fn.fnameescape(target))
  end
  vim.api.nvim_win_set_cursor(0, { math.max(1, lnum or 1), 0 })
  pcall(vim.cmd, "normal! zz")
end

function M.close_float(state)
  local win, buf = state.win, state.buf
  state.win, state.buf = nil, nil
  if win and vim.api.nvim_win_is_valid(win) then
    pcall(vim.api.nvim_win_close, win, true)
  end
  if buf and vim.api.nvim_buf_is_valid(buf) then
    pcall(vim.api.nvim_buf_delete, buf, { force = true })
  end
end

-- A line is either a plain string or a list of `{ text, hl_group }` segments.
local function write_lines(buf, lines)
  local texts = {}
  for i, line in ipairs(lines) do
    if type(line) == "string" then
      texts[i] = line
    else
      local parts = {}
      for _, seg in ipairs(line) do
        parts[#parts + 1] = seg[1] or ""
      end
      texts[i] = table.concat(parts)
    end
  end
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, texts)
  for i, line in ipairs(lines) do
    if type(line) == "table" then
      local col = 0
      for _, seg in ipairs(line) do
        local text, hl = seg[1] or "", seg[2]
        local len = #text
        if hl and len > 0 then
          pcall(vim.api.nvim_buf_set_extmark, buf, ns, i - 1, col, {
            end_row = i - 1,
            end_col = col + len,
            hl_group = hl,
            priority = 100,
          })
        end
        col = col + len
      end
    end
  end
end

function M.open_float(title, lines, filetype, wr, hr, cap)
  local buf = vim.api.nvim_create_buf(false, true)
  vim.bo[buf].buftype, vim.bo[buf].bufhidden, vim.bo[buf].swapfile = "nofile", "wipe", false
  write_lines(buf, lines)
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = filetype or ""
  local width = M.float_width(wr, cap)
  local available_h = math.max(1, vim.o.lines - 4)
  local desired_h = math.max(1, math.min(available_h, math.floor(vim.o.lines * (hr or 0.6))))
  local height = math.max(1, math.min(math.max(1, #lines), desired_h))
  local outer_width, outer_height = width + 2, height + 2
  local win = vim.api.nvim_open_win(buf, true, {
    relative = "editor",
    width = width,
    height = height,
    row = math.max(0, math.floor((vim.o.lines - outer_height) / 2)),
    col = math.max(0, math.floor((vim.o.columns - outer_width) / 2)),
    border = "rounded",
    title = M.fit(title or "", width),
    title_pos = "center",
    style = "minimal",
  })
  vim.wo[win].wrap, vim.wo[win].number, vim.wo[win].signcolumn = false, false, "no"
  vim.wo[win].relativenumber = false
  -- The theme's CursorLine matches NormalFloat's background, so use Visual
  -- for the selected row to keep the picker cursor visible.
  pcall(function()
    vim.wo[win].winhighlight = "CursorLine:Visual"
  end)
  local s = { win = win, buf = buf }
  for _, lhs in ipairs({ "q", "<Esc>" }) do
    vim.keymap.set("n", lhs, function()
      M.close_float(s)
    end, { buffer = buf, nowait = true, desc = tr("NoteE: 关闭浮窗", "NoteE: Close window") })
  end
  return s
end

return M
