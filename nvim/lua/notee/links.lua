-- Public NoteE wikilink API. Implementations live in `notee.links.*`:
--   index    — vault discovery, `notee links --json` index cache/overlay, lookups
--   actions  — extmark highlighting and jump/create/backlinks/stats actions
--   marksman — marksman LSP false-positive filter

local links_index = require("notee.links.index")
local actions = require("notee.links.actions")
local marksman = require("notee.links.marksman")

local M = {}

M.find_vault = links_index.find_vault
M.index_for = links_index.index_for
M.cached_buffer_index = links_index.cached_buffer_index
M.invalidate = links_index.invalidate
M.note_for = links_index.note_for
M.headings_for = links_index.headings_for
M.link_at_cursor = links_index.link_at_cursor
M.line_links = links_index.line_links

function M.attach(_buf) end

M.refresh = actions.refresh
M.jump_at_cursor = actions.jump_at_cursor
M.link_stats = actions.link_stats
M.open_stats = actions.open_stats
M.toggle_backlinks = actions.toggle_backlinks
M.create_from_cursor = actions.create_from_cursor
M.filter_marksman_diagnostics = marksman.filter_marksman_diagnostics

return M
