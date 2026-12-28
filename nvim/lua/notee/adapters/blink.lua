-- Optional blink.cmp adapter.
--
-- Every direct blink.cmp API call lives here so the rest of the plugin does
-- not depend on blink's internal method names or call signatures. When
-- blink.cmp is absent (or a method changes across versions), calls degrade to
-- harmless no-ops / `false` and the plugin keeps working with plain Neovim
-- completion.

local M = {}

local function module()
  local ok, blink = pcall(require, "blink.cmp")
  if ok and type(blink) == "table" then
    return blink
  end
  return nil
end

function M.available()
  return module() ~= nil
end

--- Whether the completion menu is open. Accepts both the older `is_visible`
--- and the current `is_menu_visible` names.
function M.visible()
  local blink = module()
  if not blink then
    return false
  end
  for _, name in ipairs({ "is_menu_visible", "is_visible" }) do
    local fn = blink[name]
    if type(fn) == "function" then
      local ok, visible = pcall(fn)
      if ok then
        return visible == true
      end
    end
  end
  return false
end

--- Open the menu. `providers` optionally restricts sources (e.g. `{ "notee" }`);
--- if the installed blink does not accept that option, retry without it.
function M.show(providers)
  local blink = module()
  if not blink or type(blink.show) ~= "function" then
    return false
  end
  local ok = false
  if providers then
    ok = pcall(blink.show, { providers = providers })
  end
  if not ok then
    ok = pcall(blink.show)
  end
  return ok
end

function M.hide()
  local blink = module()
  if not blink or type(blink.hide) ~= "function" then
    return false
  end
  local ok, result = pcall(blink.hide)
  return ok and result ~= false
end

local function call(name)
  local blink = module()
  if not blink or type(blink[name]) ~= "function" then
    return false
  end
  local ok, result = pcall(blink[name])
  return ok and result ~= nil and result ~= false
end

function M.select_and_accept()
  return call("select_and_accept")
end

function M.select_next()
  return call("select_next")
end

function M.select_prev()
  return call("select_prev")
end

function M.accept()
  return call("accept")
end

function M.selected_item()
  local blink = module()
  if not blink or type(blink.get_selected_item) ~= "function" then
    return nil
  end
  local ok, item = pcall(blink.get_selected_item)
  return ok and item or nil
end

return M
