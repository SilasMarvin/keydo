-- Dump nvim's built-in default mappings (`:h default-mappings`) as mode<TAB>lhs<TAB>description.
local out = {}
for _, m in ipairs({ 'n', 'x', 's', 'o', 'i', 'c', 't' }) do
  for _, k in ipairs(vim.api.nvim_get_keymap(m)) do
    table.insert(out, m .. '\t' .. k.lhs .. '\t' .. (k.desc or k.rhs or ''))
  end
end
table.sort(out)
io.stdout:write(table.concat(out, '\n') .. '\n')
