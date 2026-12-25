-- Plays each case's keys in Neovim and writes what every step leaves behind.
-- `nvim -l neovim.lua CASES RESULTS`, both files of JSON; see `ask` for the other arguments.

local cases = vim.json.decode(io.open(arg[1]):read("a"))
vim.o.swapfile = false
vim.o.shiftwidth = 4
vim.o.expandtab = true
vim.o.more = false
vim.o.report = 9999
vim.o.showmode = false
vim.opt.shortmess:append("sS")

local function char_column(line, byte)
  return vim.str_utfindex(line, "utf-32", math.min(byte, #line))
end

-- What `.` repeats when a case has changed nothing yet.
function _G.do_nothing() end
vim.o.operatorfunc = "v:lua.do_nothing"

local results = {}
for index, case in ipairs(cases) do
  vim.cmd("silent enew!")
  local lines = vim.split(case.text, "\n", { plain = true })
  if #lines > 1 then
    table.remove(lines)
  end
  -- Before the text, as it moves the cursor.
  vim.cmd("normal! g@l")
  -- Loading the text is not a change to undo.
  vim.bo.undolevels = -1
  vim.api.nvim_buf_set_lines(0, 0, -1, false, lines)
  vim.bo.undolevels = 1000
  for _, name in ipairs({ "a", "b", "0", "1", "2", "-" }) do
    vim.fn.setreg(name, "")
  end
  vim.fn.setreg('"', "reg")
  vim.fn.setreg("/", "")
  local line = lines[case.line + 1]
  vim.api.nvim_win_set_cursor(0, { case.line + 1, vim.str_byteindex(line, "utf-32", case.column) })

  local steps = {}
  for _, keys in ipairs(case.keys) do
    local typed = vim.api.nvim_replace_termcodes(keys, true, true, true)
    -- A message about a search that fails would hold up the next key for a second.
    vim.g.typed = typed
    vim.cmd("silent! call nvim_feedkeys(g:typed, 'mtx', v:false)")
    local cursor = vim.api.nvim_win_get_cursor(0)
    local text = vim.api.nvim_buf_get_lines(0, 0, -1, false)
    steps[#steps + 1] = {
      text = table.concat(text, "\n"),
      line = cursor[1] - 1,
      column = char_column(text[cursor[1]], cursor[2]),
      register = vim.fn.getreg('"'),
    }
  end
  -- Not a visual or pending state the next case would start in.
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<Esc>", true, false, true), "ntx", false)
  results[index] = steps
end

local out = io.open(arg[2], "w")
out:write(vim.json.encode(results))
out:close()
vim.cmd("qa!")
