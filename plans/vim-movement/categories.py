# Hand-assigned category for every in-scope index row, keyed by (section, keys).
# Motions (`motion`/`nav`/`scroll`) are cross-checked against the nvim probe.
def cat(e):
    s, k, t = e['section'], e['keys'], e['tag']
    d = e['desc'].lower()
    if 'not used' in d or 'reserved for extensions' in d: return 'unused'
    if 'mouse' in k.lower() or 'scrollwheel' in k.lower(): return 'mouse'
    if s == 'objects': return 'textobj'
    if s == 'op-pending': return 'op-force'
    if s == 'ctrl-w': return 'window'
    if s in ('insert-ctrl-x', 'insert-completion'): return 'completion'
    if s == 'insert':
        if k in ('<Left>','<S-Left>','<C-Left>','<Right>','<S-Right>','<C-Right>','<Up>','<S-Up>','<Down>','<S-Down>',
                 '<Home>','<C-Home>','<End>','<C-End>','<PageUp>','<PageDown>','CTRL-G CTRL-J','CTRL-G j','CTRL-G <Down>',
                 'CTRL-G CTRL-K','CTRL-G k','CTRL-G <Up>'): return 'insert-motion'
        if k in ('<Esc>','CTRL-[','CTRL-C','CTRL-\\ CTRL-N','CTRL-\\ CTRL-G','CTRL-O','<Insert>'): return 'mode'
        if k in ('CTRL-N','CTRL-P','CTRL-X {mode}'): return 'completion'
        if k in ('<F1>','<Help>','CTRL-]','CTRL-^','CTRL-_','CTRL-G u','CTRL-G U'): return 'insert-other'
        return 'insert-edit'
    if s == 'normal':
        if k in ('1','2','3','4','5','6','7','8','9'): return 'count'
        if k in ('g{char}','z{char}','[{char}',']{char}','CTRL-W {char}'): return 'prefix'
        if k in ('CTRL-E','CTRL-Y'): return 'scroll'
        if k in ('CTRL-D','CTRL-U','CTRL-F','CTRL-B','<PageDown>','<PageUp>','<S-Down>','<S-Up>','<S-NL>','<S-CR>','<S-+>','<S-->'): return 'scroll'
        if k in ('<Tab>','CTRL-I','CTRL-O'): return 'nav'
        if '1' in e['note']: return 'motion' if k != ':' else 'motion'
        if k in ('!{motion}{filter}','<{motion}','={motion}','>{motion}','["x]c{motion}','["x]d{motion}','["x]y{motion}','~{motion}'): return 'operator'
        if k in ('!!{filter}','<<','==','>>','["x]cc','["x]dd','["x]yy','["x]C','["x]D','["x]Y','["x]S','["x]s','["x]x','["x]X','["x]<Del>','{count}<Del>','J','["x]p','["x]P','r{char}','~','CTRL-A','CTRL-X','&','do','dp'): return 'edit'
        if k in ('a','A','i','I','o','O','R','v','V','CTRL-V','<Insert>','gQ','Q',':','{count}:','q:','q/','q?','CTRL-\\ CTRL-N','CTRL-\\ CTRL-G','CTRL-[ <Esc>'): return 'mode' if k not in ('Q',) else 'macro'
        if k in ('u','U','CTRL-R','.','<Undo>'): return 'undo'
        if k in ('"{register}','m{A-Za-z}','q{0-9a-zA-Z"}','q','@{a-z}','@:','@@'): return 'marks-regs-macros'
        return 'other'
    if s == 'g':
        if '1' in e['note']: return 'motion' if k not in ('g,','g;') else 'nav'
        if k in ('gU{motion}','gu{motion}','g~{motion}','g?','gq{motion}','gw{motion}','g@{motion}'): return 'operator'
        if k in ('g??','g?g?','gJ','["x]gP','["x]gp','gr{char}','g&','g CTRL-A'): return 'edit'
        if k in ('gI','gi','gR','gh','gH','g CTRL-H','gV','gv'): return 'mode'
        if k in ('g+','g-'): return 'undo'
        return 'other'
    if s == 'brackets':
        if '1' in e['note']:
            if k in ('[s',']s'): return 'spell'
            if k in ('[c',']c'): return 'diff'
            if k in ('[z',']z'): return 'fold'
            return 'motion'
        if k in ('[p',']p','[P',']P'): return 'edit'
        return 'other'
    if s == 'z':
        if k in ('zj','zk'): return 'fold'
        if k in ('z<CR>','z{height}<CR>','z+','z-','z.','z^','zb','zt','zz','zh','zl','zH','zL','zs','ze','z<Left>','z<Right>'): return 'scroll'
        if k in ('z=','zg','zG','zw','zW','zug','zuG','zuw','zuW'): return 'spell'
        if k in ('zp','zP','zy'): return 'edit'
        return 'fold'
    if s == 'visual':
        if k in ('o','O','gv','v','V','CTRL-V','CTRL-G','CTRL-H','<BS>','CTRL-O','<Esc>','CTRL-C','CTRL-\\ CTRL-N','CTRL-\\ CTRL-G',':'): return 'visual'
        if k in ('CTRL-]','K'): return 'other'
        return 'visual-edit'
    return 'other'
