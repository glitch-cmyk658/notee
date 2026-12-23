local M = {}

M.config = {
  bin = "notee",
  timeout = 30,
  output_height = 12,
  preview_lines = 60,
  keymaps = true,
  echo_hover = true,
  -- Compatibility shim: drop marksman's false "Link to non-existent"
  -- diagnostics for links NoteE resolves. Set false to leave LSP untouched.
  marksman_filter = true,
}

local setup_done = false

local function set_highlights()
  vim.api.nvim_set_hl(0, "NoteeLink", { link = "DiagnosticInfo", default = true })
  vim.api.nvim_set_hl(0, "NoteeLinkBroken", { link = "DiagnosticWarn", default = true })
  vim.api.nvim_set_hl(0, "NoteeOutputOk", { link = "DiagnosticOk", default = true })
  vim.api.nvim_set_hl(0, "NoteeOutputErr", { link = "DiagnosticError", default = true })
end

local function define_commands()
  vim.api.nvim_create_user_command("NoteeRun", function()
    require("notee.run").run_current()
  end, { desc = "NoteE: compile and run current note" })
  vim.api.nvim_create_user_command("NoteeCheck", function()
    require("notee.run").check_current()
  end, { desc = "NoteE: syntax-check current note without running" })
  vim.api.nvim_create_user_command("NoteeClear", function()
    require("notee.run").clear()
  end, { desc = "NoteE: clear output panel and quickfix" })
  vim.api.nvim_create_user_command("NoteeBacklinks", function()
    require("notee.links").toggle_backlinks(vim.api.nvim_get_current_buf())
  end, { desc = "NoteE: toggle backlinks for current note" })
  vim.api.nvim_create_user_command("NoteeLinks", function()
    require("notee.links").open_stats(vim.api.nvim_get_current_buf())
  end, { desc = "NoteE: show vault wikilink statistics" })
  vim.api.nvim_create_user_command("NoteePreview", function()
    require("notee.links").preview_at_cursor(vim.api.nvim_get_current_buf())
  end, { desc = "NoteE: preview link under cursor" })
end

function M.setup(opts)
  if setup_done then
    return
  end
  setup_done = true
  if opts then
    M.config = vim.tbl_deep_extend("force", M.config, opts)
  end
  set_highlights()
  define_commands()
  require("notee.complete").setup()
  vim.g.loaded_notee = 1

  local group = vim.api.nvim_create_augroup("Notee", { clear = true })
  vim.api.nvim_create_autocmd({ "FileType", "BufEnter" }, {
    group = group,
    pattern = { "markdown", "markdown.mdx", "*.md", "*.markdown" },
    callback = function(args)
      M.attach(args.buf)
    end,
  })
  vim.api.nvim_create_autocmd({ "BufWritePost", "BufFilePost", "BufDelete" }, {
    group = group,
    pattern = { "*.md", "*.markdown" },
    callback = function(args)
      local ok, links = pcall(require, "notee.links")
      if not ok then
        return
      end
      links.invalidate()
      vim.schedule(function()
        for _, buf in ipairs(vim.api.nvim_list_bufs()) do
          if
            vim.api.nvim_buf_is_valid(buf)
            and vim.api.nvim_buf_is_loaded(buf)
            and vim.b[buf].notee_attached
          then
            links.refresh(buf)
          end
        end
        if vim.api.nvim_buf_is_valid(args.buf) and vim.b[args.buf].notee_attached then
          links.update_hover(args.buf)
        end
      end)
    end,
  })
  vim.api.nvim_create_autocmd("InsertLeave", {
    group = group,
    callback = function(args)
      local buf = args.buf
      if vim.b[buf].notee_attached then
        local links = require("notee.links")
        links.refresh(buf)
        links.update_hover(buf)
      end
    end,
  })
  vim.api.nvim_create_autocmd("CursorMoved", {
    group = group,
    callback = function(args)
      local buf = args.buf
      if vim.b[buf].notee_attached then
        require("notee.links").update_hover(buf)
      end
    end,
  })
  vim.api.nvim_create_autocmd("BufEnter", {
    group = group,
    callback = function(args)
      if vim.b[args.buf].notee_attached then
        require("notee.links").update_hover(args.buf)
      end
    end,
  })
  local function install_marksman_filter(client)
    if M.config.marksman_filter == false then
      return
    end
    if not client or client.name ~= "marksman" or client._notee_diag_filter then
      return
    end
    if type(client.handlers) ~= "table" then
      client.handlers = {}
    end
    local handlers = client.handlers
    local original = handlers["textDocument/publishDiagnostics"]
      or vim.lsp.handlers["textDocument/publishDiagnostics"]
    if type(original) ~= "function" then
      return
    end
    client._notee_diag_filter = true
    handlers["textDocument/publishDiagnostics"] = function(err, result, ctx, config)
      if result and result.diagnostics and #result.diagnostics > 0 and result.uri then
        local ok, buf = pcall(function()
          return vim.fn.bufnr(vim.uri_to_fname(result.uri))
        end)
        if ok and buf and buf > 0 and vim.api.nvim_buf_is_loaded(buf) and vim.b[buf].notee_attached then
          -- Fail open: if the upstream diagnostic shape or our filter changes,
          -- never break the LSP handler or drop diagnostics unexpectedly.
          local filter_ok, filtered = pcall(
            require("notee.links").filter_marksman_diagnostics,
            buf,
            result.diagnostics
          )
          if filter_ok and type(filtered) == "table" and #filtered ~= #result.diagnostics then
            result = vim.tbl_extend("force", {}, result, { diagnostics = filtered })
          end
        end
      end
      return original(err, result, ctx, config)
    end
  end

  -- Snacks（LazyVim 的 LSP keymap 实现）在 LspAttach 的 scheduled 回调里
  -- 设置 buffer-local 映射。再套一层 schedule，确保我们的映射排在它之后；
  -- 不再在每次 CursorMoved 时轮询检查。
  vim.api.nvim_create_autocmd({ "LspAttach", "BufEnter" }, {
    group = group,
    callback = function(args)
      if args.event == "LspAttach" and args.data and args.data.client_id then
        install_marksman_filter(vim.lsp.get_client_by_id(args.data.client_id))
      end
      if vim.api.nvim_buf_is_valid(args.buf) and vim.b[args.buf].notee_attached then
        local function reapply()
          if vim.api.nvim_buf_is_valid(args.buf) and vim.b[args.buf].notee_attached then
            M.apply_keymaps(args.buf)
          end
        end
        if args.event == "LspAttach" then
          vim.schedule(function()
            vim.schedule(reapply)
          end)
        else
          vim.schedule(reapply)
        end
      end
    end,
  })
  for _, client in ipairs(vim.lsp.get_clients()) do
    install_marksman_filter(client)
  end

  vim.schedule(function()
    for _, buf in ipairs(vim.api.nvim_list_bufs()) do
      if vim.api.nvim_buf_is_loaded(buf) then
        M.attach(buf)
      end
    end
  end)
end

function M.attach(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) or vim.b[buf].notee_attached then
    return
  end
  local ft = vim.bo[buf].filetype
  if ft ~= "markdown" and ft ~= "markdown.mdx" then
    return
  end
  local name = vim.api.nvim_buf_get_name(buf)
  if name == "" then
    return
  end
  local links = require("notee.links")
  local root = links.find_vault(name)
  if not root then
    return
  end

  vim.b[buf].notee_attached = true
  vim.b[buf].notee_root = root

  if M.config.keymaps then
    local abbrevs = {
      ce = "NoteeRun",
      ck = "NoteeCheck",
      co = "NoteeClear",
      links = "NoteeLinks",
    }
    vim.api.nvim_buf_call(buf, function()
      for lhs, rhs in pairs(abbrevs) do
        vim.cmd(
          string.format(
            "cnoreabbrev <buffer> <expr> %s (getcmdtype() == ':' && getcmdline() ==# '%s') ? '%s' : '%s'",
            lhs,
            lhs,
            rhs,
            lhs
          )
        )
      end
    end)

    M.apply_keymaps(buf)
  end

  links.attach(buf)
  links.refresh(buf)
  if M.config.keymaps then
    require("notee.complete").apply_keymaps(buf)
  end
end

function M.apply_keymaps(buf)
  if
    not M.config.keymaps
    or not vim.api.nvim_buf_is_valid(buf)
    or not vim.b[buf].notee_attached
  then
    return
  end
  local links = require("notee.links")
  local function feed(keys)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes(keys, true, false, true), "n", false)
  end

  vim.keymap.set("n", "<CR>", function()
    if links.jump_at_cursor(buf) then
      return
    end
    feed("<CR>")
  end, { buffer = buf, desc = "NoteE: 打开链接" })

  vim.keymap.set("n", "gd", function()
    if links.jump_at_cursor(buf) then
      return
    end
    if #vim.lsp.get_clients({ bufnr = buf }) > 0 then
      pcall(vim.lsp.buf.definition)
    else
      feed("gd")
    end
  end, { buffer = buf, desc = "NoteE: 跳转链接" })

  vim.keymap.set("n", "K", function()
    if links.preview_at_cursor(buf) then
      return
    end
    if #vim.lsp.get_clients({ bufnr = buf }) > 0 then
      vim.lsp.buf.hover()
    else
      feed("K")
    end
  end, { buffer = buf, desc = "NoteE: 预览链接" })

  vim.keymap.set("n", "n", function()
    if links.create_from_cursor(buf) then
      return
    end
    feed("n")
  end, { buffer = buf, desc = "NoteE: 未解析链接新建笔记" })

  vim.keymap.set("n", "<C-b>", function()
    links.toggle_backlinks(buf)
  end, { buffer = buf, desc = "NoteE: 反向链接" })
end

function M.status()
  local buf = vim.api.nvim_get_current_buf()
  if not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return ""
  end
  local hover = vim.b[buf].notee_hover or ""
  if hover == "" then
    return ""
  end
  local max_width = 80
  if vim.fn.strdisplaywidth(hover) > max_width then
    local lo, hi = 0, vim.fn.strchars(hover)
    while lo < hi do
      local mid = math.floor((lo + hi + 1) / 2)
      if vim.fn.strdisplaywidth(vim.fn.strcharpart(hover, 0, mid)) <= max_width - 1 then
        lo = mid
      else
        hi = mid - 1
      end
    end
    hover = vim.fn.strcharpart(hover, 0, lo) .. "…"
  end
  return hover
end

return M
