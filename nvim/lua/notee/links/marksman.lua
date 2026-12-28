-- marksman false-positive filtering (see `notee.adapters.marksman`).

local trim = require("notee.ui").trim
local links_index = require("notee.links.index")

local M = {}

function M.filter_marksman_diagnostics(buf, diagnostics)
  local out = {}
  for _, d in ipairs(diagnostics or {}) do
    local drop = false
    local msg = d.message or ""
    local row = d.range and d.range.start and d.range.start.line
    if row and msg:match("^Link to non%-existent") then
      local quoted = {}
      for q in msg:gmatch("'([^']*)'") do
        q = trim(q):lower()
        if q ~= "" then
          quoted[#quoted + 1] = q
        end
      end
      for _, item in ipairs(links_index.line_links(buf, row)) do
        local res = item.resolved
        if res.status == "ok" and not res.heading_missing then
          local target, anchor = trim(item.link.target or ""):lower(), (item.link.anchor or ""):lower()
          for _, q in ipairs(quoted) do
            if (target ~= "" and target == q) or (anchor ~= "" and anchor == q) then
              drop = true
              break
            end
          end
        end
        if drop then
          break
        end
      end
    end
    if not drop then
      out[#out + 1] = d
    end
  end
  return out
end

return M
