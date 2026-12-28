local M = {}

M.config = {
  bin = "notee",
  timeout = 30,
  output_height = 12,
  keymaps = true,
  marksman_filter = true,
  lsp = true,
}

local setup_done = false

local function start_lsp(buf, root)
  if M.config.lsp == false then
    return
  end
  local bin = M.config.bin or "notee"
  if vim.fn.executable(bin) ~= 1 then
    return
  end
  local ok, err = pcall(function()
    vim.api.nvim_buf_call(buf, function()
      vim.lsp.start({
        name = "notee",
        cmd = { bin, "--root", root, "lsp" },
        root_dir = root,
      })
    end)
  end)
  if not ok then
    M.lsp_error = tostring(err)
  end
end

M.start_lsp = start_lsp

local function set_highlights()
  for _, pair in ipairs({
    "NoteeLink:DiagnosticInfo",
    "NoteeLinkBroken:DiagnosticWarn",
    "NoteeOutputOk:DiagnosticOk",
    "NoteeOutputErr:DiagnosticError",
    "NoteePath:Directory",
    "NoteeLine:Number",
    "NoteeMatch:Search",
    "NoteeMeta:Comment",
    "NoteeHint:Comment",
    "NoteeHeading:Title",
    "NoteeCollection:Function",
    "NoteeWarning:DiagnosticWarn",
    "NoteeNumber:Number",
    "NoteeDirective:Keyword",
    "NoteeString:String",
    "NoteeOk:DiagnosticOk",
    "NoteeErr:DiagnosticError",
  }) do
    local group, link = pair:match("^(.-):(.*)$")
    vim.api.nvim_set_hl(0, group, { link = link, default = true })
  end
end

local function define_commands()
  local cmds = {
    NoteeRun = { "run", "run_current", "NoteE: compile and run current note" },
    NoteeCheck = { "run", "check_current", "NoteE: syntax-check current note without running" },
    NoteeClear = { "run", "clear", "NoteE: clear output panel and quickfix" },
    NoteeBacklinks = { "links", "toggle_backlinks", "NoteE: toggle backlinks for current note" },
    NoteeLinks = { "links", "open_stats", "NoteE: show vault wikilink statistics" },
    NoteeSearch = { "search", "open", "NoteE: full-text search current vault", nargs = "*" },
  }
  for name, spec in pairs(cmds) do
    vim.api.nvim_create_user_command(name, function(opts)
      require("notee." .. spec[1])[spec[2]](
        vim.api.nvim_get_current_buf(),
        spec.nargs and opts.fargs or nil
      )
    end, { desc = spec[3], nargs = spec.nargs or 0 })
  end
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
          if vim.api.nvim_buf_is_valid(buf) and vim.api.nvim_buf_is_loaded(buf) and vim.b[buf].notee_attached then
            links.refresh(buf)
          end
        end
      end)
    end,
  })
  vim.api.nvim_create_autocmd("InsertLeave", {
    group = group,
    callback = function(args)
      if vim.b[args.buf].notee_attached then
        require("notee.links").refresh(args.buf)
      end
    end,
  })

  local function install_marksman_filter(client)
    if M.config.marksman_filter == false or not client or client.name ~= "marksman" or client._notee_diag_filter then
      return
    end
    local handlers = type(client.handlers) == "table" and client.handlers or {}
    client.handlers = handlers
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
  local links = require("notee.links")
  local root = name ~= "" and links.find_vault(name) or nil
  if not root then
    return
  end
  vim.b[buf].notee_attached, vim.b[buf].notee_root = true, root
  if M.config.keymaps then
    vim.api.nvim_buf_call(buf, function()
      for lhs, rhs in pairs({
        ce = "NoteeRun",
        ck = "NoteeCheck",
        co = "NoteeClear",
        links = "NoteeLinks",
        ns = "NoteeSearch",
      }) do
        vim.cmd(("cnoreabbrev <buffer> <expr> %s (getcmdtype() == ':' && getcmdline() =~# '^%s\\%%([[:space:]].*\\)\\?$') ? '%s' : '%s'"):format(lhs, lhs, rhs, lhs))
      end
    end)
    M.apply_keymaps(buf)
  end
  links.attach(buf)
  links.refresh(buf)
  require("notee.syntax").attach(buf)
  if M.config.keymaps then
    require("notee.complete").apply_keymaps(buf)
  end
  start_lsp(buf, root)
end

function M.apply_keymaps(buf)
  if not M.config.keymaps or not vim.api.nvim_buf_is_valid(buf) or not vim.b[buf].notee_attached then
    return
  end
  local links = require("notee.links")
  local has_lsp = #vim.lsp.get_clients({ bufnr = buf }) > 0
  local function feed(keys)
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes(keys, true, false, true), "n", false)
  end
  local function fallback(keys, lsp_fn)
    return function()
      if has_lsp and lsp_fn then
        lsp_fn()
      else
        feed(keys)
      end
    end
  end
  vim.keymap.set("n", "<CR>", function()
    if not links.jump_at_cursor(buf) then
      feed("<CR>")
    end
  end, { buffer = buf, desc = "NoteE: 打开链接" })
  vim.keymap.set("n", "gd", function()
    if not links.jump_at_cursor(buf) then
      fallback("gd", function()
        pcall(vim.lsp.buf.definition)
      end)()
    end
  end, { buffer = buf, desc = "NoteE: 跳转链接" })
  vim.keymap.set("n", "n", function()
    if not links.create_from_cursor(buf) then
      feed("n")
    end
  end, { buffer = buf, desc = "NoteE: 未解析链接新建笔记" })
  vim.keymap.set("n", "<C-b>", function()
    links.toggle_backlinks(buf)
  end, { buffer = buf, desc = "NoteE: 反向链接" })
end

return M
