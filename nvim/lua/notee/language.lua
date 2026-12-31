local M = {}
local chinese = false

local function locale_is_chinese()
  for _, key in ipairs({ "LC_ALL", "LC_MESSAGES", "LANG" }) do
    local value = vim.env[key]
    if value and value ~= "" then
      return value:lower():match("^[^_%.@%-]*") == "zh"
    end
  end
  return false
end

-- Resolve once at setup. Older/missing binaries still allow local editing.
function M.setup(bin)
  chinese = locale_is_chinese()
  if vim.fn.executable(bin) ~= 1 then
    return
  end
  local ok, result = pcall(function()
    return vim.system({ bin, "print-language" }, { text = true }):wait(500)
  end)
  if ok and result.code == 0 then
    local code = vim.trim(result.stdout or "")
    if code == "zh-CN" or code == "en" then
      chinese = code == "zh-CN"
    end
  end
end

function M.text(zh, en)
  return chinese and zh or en
end

return M
