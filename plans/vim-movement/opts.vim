let s:o = ['startofline','scrolloff','sidescroll','whichwrap','selection','virtualedit','iskeyword','matchpairs','cpoptions','nrformats','wrap','tildeop','joinspaces','jumpoptions']
let s:out = []
for o in s:o
  if exists('+' . o) | call add(s:out, o . '=' . string(eval('&' . o))) | else | call add(s:out, o . '=<absent>') | endif
endfor
call writefile(s:out, $OUT)
qa!
