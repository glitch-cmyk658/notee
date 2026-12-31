-- Use the opposite locale so both runs require the CLI settings lookup.
local lang = vim.env.NOTEE_TEST_LANG or "en"
assert(lang == "en" or lang == "zh-CN")
local zh = lang == "zh-CN"
vim.env.XDG_CONFIG_HOME = vim.fn.tempname()
vim.fn.mkdir(vim.env.XDG_CONFIG_HOME .. "/notee", "p")
vim.fn.writefile({ 'language = "' .. lang .. '"' }, vim.env.XDG_CONFIG_HOME .. "/notee/settings.toml")
vim.env.LC_ALL = zh and "C" or "zh_CN.UTF-8"

local language = require("notee.language")
language.setup(vim.env.XDG_CONFIG_HOME .. "/missing-binary")
assert(language.text("zh-CN", "en") ~= lang, "missing CLI should use locale")

return function(chinese, english)
  return zh and chinese or english
end
