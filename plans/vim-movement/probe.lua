-- Differential probe: run each spec's keys in a fresh buffer and record what nvim does.
local specs = vim.json.decode(table.concat(vim.fn.readfile(_G.arg[1]), '\n'))
local out = {}
local SENTINEL = { 1, 0 }
-- Options a spec may change; restored before every spec so none leaks into the next.
local BASELINE = {}
for _, o in ipairs({ 'startofline', 'scrolloff', 'sidescroll', 'wrap', 'spell', 'foldmethod', 'whichwrap', 'cpoptions', 'selection', 'virtualedit' }) do
  BASELINE[o] = vim.o[o]
end
-- Positions are 1-based line, 0-based *character* column (not byte), to compare with keydo's char
-- indices on any text.
local function pos() local p = vim.fn.getcursorcharpos(); return { p[2], p[3] - 1 } end
local function mark(m) local p = vim.fn.getcharpos(m); return { p[2], p[3] - 1 } end
-- The smallest line range that differs between two buffers: 1-based first line, lines removed,
-- lines added.
local function line_diff(a, b)
  local first = 1
  while first <= #a and first <= #b and a[first] == b[first] do first = first + 1 end
  local ea, eb = #a, #b
  while ea >= first and eb >= first and a[ea] == b[eb] do ea, eb = ea - 1, eb - 1 end
  return { first = first, removed = vim.list_slice(a, first, ea), added = vim.list_slice(b, first, eb) }
end
local function feed(keys)
  local k = vim.api.nvim_replace_termcodes(keys, true, false, true)
  pcall(vim.api.nvim_feedkeys, k, 'nx', false)
  -- Abandon anything left pending (an operator without a motion, a half-typed prefix).
  pcall(vim.api.nvim_feedkeys, vim.api.nvim_replace_termcodes('<Esc>', true, false, true), 'nx', false)
end
local function fresh(spec)
  vim.cmd('silent! %bwipeout!')
  vim.cmd('edit! fixture.txt')
  for o, v in pairs(BASELINE) do vim.o[o] = v end
  for _, c in ipairs(spec.opts or {}) do vim.cmd(c) end
  vim.fn.setreg('/', '')
  vim.cmd('clearjumps')
  vim.fn.cursor(spec.start[1], spec.start[2] + 1)
  for _, c in ipairs(spec.setup or {}) do
    local ok, e = pcall(vim.cmd, c)
    if not ok then io.stderr:write(spec.id .. ': ' .. e .. '\n') end
  end
  if not spec.keep_jumps then
    -- Park the previous-context mark on a sentinel so a jump is visible even within one line.
    vim.fn.cursor(SENTINEL[1], SENTINEL[2] + 1)
    vim.cmd("normal! m'")
  end
  vim.fn.cursor(spec.start[1], spec.start[2] + 1)
  if spec.topline then
    vim.fn.winrestview({ topline = spec.topline, lnum = spec.start[1], col = spec.start[2], curswant = spec.start[2] })
  end
end
for _, spec in ipairs(specs) do
  local r = { id = spec.id, keys = spec.keys }
  fresh(spec)
  local top0 = vim.fn.line('w0')
  local left0 = vim.fn.winsaveview().leftcol
  local k = vim.api.nvim_replace_termcodes(spec.keys, true, false, true)
  pcall(vim.api.nvim_feedkeys, k, 'nx', false)
  r.mode_after = vim.fn.mode(1)
  local m = r.mode_after:sub(1, 1)
  if m == 'v' or m == 'V' or m == '\22' then
    r.visual = mark('v')
    r.visual_mode = m == '\22' and 'blockwise' or (m == 'V' and 'linewise' or 'charwise')
  end
  r['end'] = pos()
  feed('')
  if not spec.keep_jumps then
    local pc = mark("''")
    r.jump = not (pc[1] == SENTINEL[1] and pc[2] == SENTINEL[2])
  end
  r.scrolled = vim.fn.line('w0') ~= top0
  r.topline = vim.fn.line('w0')
  r.leftcol = { left0, vim.fn.winsaveview().leftcol }
  if not spec.no_op then
    fresh(spec)
    vim.fn.setreg('"', 'SENTINEL', 'v')
    local tick = vim.b.changedtick
    local before = vim.api.nvim_buf_get_lines(0, 0, -1, false)
    feed((spec.op or 'd') .. (spec.op_keys or spec.keys))
    r.op_cursor = pos()
    r.op_change = line_diff(before, vim.api.nvim_buf_get_lines(0, 0, -1, false))
    if vim.b.changedtick == tick and vim.fn.getreg('"') == 'SENTINEL' then
      r.op = 'rejected'
    else
      local t = vim.fn.getregtype('"')
      r.regtype = (t == 'v' and 'charwise') or (t == 'V' and 'linewise') or 'blockwise'
      r.deleted = vim.fn.getreg('"')
    end
  end
  table.insert(out, r)
end
-- What the harness must reproduce before any spec can be compared: the release, the text area
-- (the window, less the status line), and the scrolloff every spec ran with.
io.stdout:write(vim.json.encode({
  nvim = tostring(vim.version()),
  text_area = { vim.api.nvim_win_get_width(0), vim.api.nvim_win_get_height(0) },
  scrolloff = BASELINE.scrolloff,
  results = out,
}))
