import json, re, collections
from categories import cat
from basis import B, OBJ

CORPUS = '../../plugins/keydo_vim_movement/parity/'

N = [e for e in json.load(open('nvim.json')) if e['section'] not in ('ex', 'cmdline', 'terminal')]
V = [e for e in json.load(open('vim.json')) if e['section'] not in ('ex', 'cmdline', 'terminal')]
R = {r['id']: r for r in json.load(open('classified.json'))}
for e in N:
    e['desc'] = e['desc'].replace('|', '\\|')
    if e['keys'] == '"``"': e['keys'] = '``'
    e['cat'] = cat(e)
    if e['section'] == 'visual' and re.fullmatch(r'[ai][\w"\'`(){}\[\]<>]', e['keys']): e['cat'] = 'textobj'
    if e['section'] == 'brackets' and e['cat'] == 'other' and e['keys'] not in ('[f', ']f'): e['cat'] = 'include-search'
    if e['keys'] == 'Q' and e['section'] == 'normal': e['cat'] = 'marks-regs-macros'

def code(k):
    k = k.replace('|', '\\|')
    return f'`` {k} ``' if '`' in k else f'`{k}`'

def probe_for(tag):
    if tag in R: return R[tag]
    if tag == "['": return R.get("[']")
    if tag.startswith('v_') and tag[2:] in R: return R[tag[2:]]
    return None

def pos(p): return f'{p[0]}:{p[1]}'

KIND = {'exclusive': 'excl', 'inclusive': 'incl', 'linewise': 'line', 'op-rejected': '—', 'exclusive (rule 1)': 'excl¹', '-': '?'}

def motion_row(e):
    r = probe_for(e['tag'])
    if r:
        kind = KIND.get(r['kind'], r['kind'])
        jump = {True: 'yes', False: 'no'}.get(r.get('jump'), 'n/a')
        if e['tag'] == ']]': kind = 'excl, op differs'
        if e['tag'] in ('gn', 'gN'): kind = 'selects match'
        if e['tag'] in ('[c', ']c'): kind = jump = '·'; ev = 'needs diff mode'
        moved = 'stays' if r['start'] == r['end'] else pos(r['end'])
        ev = f"{code(r['keys'])} {pos(r['start'])}→{moved}"
    else:
        kind = jump = '·'; ev = 'not probed'
    return f"| [ ] | {code(e['keys'])} | {e['desc']} | {kind} | {jump} | {ev} | {B.get(e['tag'], '')} |"

out = []
w = out.append

GROUPS = [
 ('Left-right', ['h','<Left>','CTRL-H','<BS>','l','<Right>','<Space>','0','<Home>','^','$','<End>','g_','g0','g^','g$','g<End>','g<Home>','gm','gM','bar','f','F','t','T',';',',']),
 ('Up-down', ['k','<Up>','CTRL-P','j','<Down>','CTRL-J','<NL>','CTRL-N','gk','g<Up>','gj','g<Down>','-','+','<CR>','CTRL-M','_','G','<C-End>','gg','<C-Home>','N%','go']),
 ('Word', ['w','<S-Right>','<C-Right>','W','b','<S-Left>','<C-Left>','B','e','E','ge','gE']),
 ('Text-object motions', ['(',')','{','}','[[',']]','[]','][']),
 ('Brackets and program structure', ['%','[(','[{','])',']}','[#',']#','[/','[star',']/',']star','[m',']m']),
 ('Marks', ["'",'`',"g'",'g`',"['","]'",'[`',']`',"''",'``',"'<","'>",'`<','`>',"'[","']",'`[','`]',"'(","')",'`(','`)',"'{","'}",'`{','`}']),
 ('Search', ['/','?','/<CR>','?<CR>','n','N','star','#','gstar','g#','gd','gD','gn','gN']),
 ('Window-relative', ['H','M','L']),
 ('Other', [':','<LeftMouse>']),
 ('Blocked on another subsystem', ['[z',']z','zj','zk','[s',']s','[c',']c']),
]
byTag = {}
for e in N:
    if e['section'] in ('normal','g','brackets','z'): byTag.setdefault(e['tag'], e)
seen = set()
motion_md = []
for title, tags in GROUPS:
    motion_md.append(f'\n### {title}\n')
    motion_md.append('| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |')
    motion_md.append('|---|---|---|---|---|---|---|')
    for t in tags:
        motion_md.append(motion_row(byTag[t])); seen.add(t)
# Every index row flagged as a motion ("1") must be in the table above.
missing = [e['tag'] for e in N if e['section'] in ('normal','g','brackets','z') and '1' in e['note'] and e['tag'] not in seen]
missing = [t for t in missing if byTag[t]['cat'] not in ('scroll', 'nav')]
assert not missing, missing

# Scroll/page commands.
scroll_md = ['| | Keys | Vim action | Operator target? | nvim probe | keydo building block |', '|---|---|---|---|---|---|']
for e in N:
    if e['cat'] in ('scroll', 'nav') and e['section'] in ('normal', 'g', 'z'):
        r = probe_for(e['tag'])
        opr = R.get('op-' + e['tag'], r)
        op = ('no' if opr and opr['kind'] == 'op-rejected' else 'not probed' if opr and opr['kind'] == '-' else '?') if opr else '·'
        if e['tag'] == 'g,': op = 'inconclusive'
        lc = r.get('leftcol') if r else None
        lcs = ', leftcol %d→%d' % tuple(lc) if lc and lc[0] != lc[1] else ''
        ev = (f"{code(r['keys'])} {pos(r['start'])}→{'stays' if r['start']==r['end'] else pos(r['end'])}" + (', scrolls' if r.get('scrolled') else '') + lcs) if r else 'not probed'
        scroll_md.append(f"| [ ] | {code(e['keys'])} | {e['desc']} | {op} | {ev} | {B.get(e['tag'], '')} |")

# Text objects.
obj_md = ['| | Keys | Selects | nvim probe (`v{obj}` selection) | Register type after `d{obj}` | keydo building block |', '|---|---|---|---|---|---|']
for e in N:
    if e['section'] != 'objects': continue
    r = R.get(e['keys'])
    if r and r.get('visual'):
        a, b = r['visual'], r['end']
        sel = f"{code(r['keys'])} from {pos(r['start'])}: {pos(a)}–{pos(b)} = {code(r.get('deleted','').replace(chr(10),'⏎'))}"
    else: sel = 'not probed'
    reg = r.get('regtype', '—') if r else '·'
    k = e['keys']
    basis = OBJ.get(k, 'new-core: quotes' if k[1] in '"\'`' else 'new-core: bracket pairs')
    obj_md.append(f"| [ ] | {code(k)} | {e['desc']} | {sel} | {reg} | {basis} |")

# Edge-case evidence (probes that pin down a rule rather than a key).
EDGE = [
 ('h-at-col0', '`h` does not cross lines (`whichwrap=b,s`); as an operator target it fails.'),
 ('<BS>-at-col0', '`<BS>` crosses to the previous line; `d<BS>` deletes the line break.'),
 ('CTRL-H-at-col0', '`CTRL-H` wraps like `<BS>`.'),
 ('<Left>-at-col0', '`<Left>` does not wrap (`whichwrap` lacks `<`).'),
 ('<Right>-at-eol', '`<Right>` stops at the last char like `l`.'),
 ('l-at-eol', '`l` cannot move onto the EOL cell, but `dl` still deletes the last char.'),
 ('<Space>-at-eol', '`<Space>` crosses to the next line.'),
 ('$-then-j', 'After `$`, vertical motions stick to end of line (`curswant` = MAXCOL).'),
 ('$-then-jj', 'Sticky EOL survives a shorter/longer line in between.'),
 ('j-over-short', 'Sticky column is restored after passing shorter lines.'),
 ('w-over-blank', '`w` stops on an empty line (an empty line is a word); `dw` from `}` deletes only `}`.'),
 ('b-over-blank', '`b` stops on an empty line (`db` here is linewise by rule 2).'),
 ('e-over-blank', '`e` does **not** stop on empty lines.'),
 ('w-at-eof', '`w` on the last word of the buffer goes to its last char; `dw` deletes through it.'),
 ('e-on-last-char', '`e` on the last char of the buffer fails, `de` still deletes that char.'),
 ('j-last-line', '`j` on the last line fails; as an operator target it aborts the operator.'),
 ('k-first-line', '`k` on the first line fails.'),
 ('3w-over-lines', 'Count repeats the motion.'),
 ('t-twice', '`tx` repeated does not advance (keydo `find_till_char` does).'),
 ('t-then-;', '`;` after `t` jumps past the adjacent match (`cpoptions` lacks `;`).'),
 ('T-then-,', '`,` reverses the last find.'),
 ('%-scan', '`%` off a bracket scans forward on the line for one.'),
 ('%-on-comment', '`%` on `/*` jumps to the end of the comment.'),
 ('%-on-#if', '`%` on `#if` jumps to the matching `#else`/`#endif`.'),
 ('G-then-sol', 'With `startofline` (Vim default) `G` lands on the first non-blank; nvim keeps the column.'),
 ('gg-then-sol', 'Same for `gg`.'),
 ('3H', '`H` with a count: Nth line from the top.'),
 ('3L', '`L` with a count: Nth line from the bottom.'),
 ('H-scrolloff', '`H` is clamped by `scrolloff` (Vim default 5, nvim default 0).'),
 ('L-scrolloff', '`L` is clamped by `scrolloff`.'),
 ('CTRL-D-count', '`5 CTRL-D` scrolls 5 lines…'),
 ('CTRL-D-then', '…and sets `scroll`, so the next bare `CTRL-D` also scrolls 5.'),
 ('bar-tab', 'On `<Tab>x = 1`, `9|` lands on `x` (char 1): `|` counts screen columns and the tab is 8 wide.'),
 ('w-from-(', '`w` from punctuation: punctuation runs are words.'),
 ('W-from-(', '`W` treats everything non-blank as one WORD.'),
 ('e-from-(', '`e` from `(`.'),
 ('E-from-(', '`E` from `(`.'),
 ('iw-on-space', '`iw` on whitespace selects the whitespace run.'),
 ('aw-on-space', '`aw` on whitespace selects the whitespace plus the next word.'),
 ('aw-last-word', '`aw` with no trailing space takes the *leading* space.'),
 ('ip-on-blank', '`ip` on a blank line selects the blank-line run.'),
 ('ap-on-blank', '`ap` on a blank line selects the blanks plus the following paragraph.'),
 ('i{-multiline', '`i{` spanning lines selects whole inner lines; `d` makes it linewise.'),
 ('a"-before-quote', '`a"` before the first quote on the line searches forward for the pair.'),
 ('at-outer', '`at` picks the innermost tag containing the cursor.'),
 ('it-outer', '`it` likewise.'),
 ('2aw', 'Counted text object.'),
 ('2i(', '`2i(` with only one enclosing pair fails.'),
 ('dj-linewise', '`dj` is linewise.'),
 ('dvj-charwise', '`dvj`: `v` forces charwise (`o_v`).'),
 ('dVw-linewise', '`dVw`: `V` forces linewise (`o_V`).'),
 ('dve-exclusive', '`dve`: `v` on an inclusive motion makes it exclusive.'),
 ('d}-inclusive-rule', '`d}`: exclusive motion ending in column 0 → end moves to end of previous line, inclusive (`:h exclusive-linewise` rule 1).'),
 ('d]]-linewise-rule', '`d]]` from before the first non-blank: exclusive → linewise (rule 2).'),
 ('d-special', '`d/^    }/e` from the first non-blank to the last char of a later line: charwise becomes linewise (`:h d-special`).'),
 ('d-special-forced-charwise', '`dv/…/e`: `v` forces charwise and also flips the inclusive `/e` to exclusive (`o_v`), so the `}` survives.'),
 ('cw-is-ce', '`cw` inside a word acts like `ce` (`:h cw`, nvim `cpo-_`).'),
 ('cw-on-space', '`cw` on a blank changes just the blank run.'),
 ('dw-at-line-end', '`dw` on the last word of a line stops at end of line (does not join).'),
 ('yw-at-line-end', '`yw` likewise.'),
 ('dw-last-word-count', '`d2w` whose last word ends a line also stops at end of line.'),
]
SPECS = {x['id']: x for x in json.load(open(CORPUS + 'specs.json'))}
edge_md = ['| Probe | Keys | Start → end | Result | Rule |', '|---|---|---|---|---|']
for id_, rule in EDGE:
    r = R[id_]; sp = SPECS[id_]
    op_keys = (sp.get('op') or 'd') + (sp.get('op_keys') or sp['keys'])
    res = []
    if r.get('visual') and 'op_keys' in sp: res.append(f"selects {pos(r['visual'])}–{pos(r['end'])}")
    if 'regtype' in r:
        res.append(f"{code(op_keys)} takes {code(r['deleted'].replace(chr(10),'⏎')[:40])} ({r['regtype']})")
    elif r.get('op') == 'rejected': res.append(f"{code(op_keys)} aborts")
    moved = 'stays' if r['start'] == r['end'] else pos(r['end'])
    edge_md.append(f"| `{id_}` | {code(r['keys'])} | {pos(r['start'])}→{moved} | {'; '.join(res) or '—'} | {rule.replace('|', chr(92) + '|')} |")

# Full inventory by section, with category.
CATNAME = collections.OrderedDict([
 ('motion','motion'),('nav','navigation (not an operator target)'),('scroll','scroll / page'),('textobj','text object'),
 ('operator','operator'),('op-force','operator force'),('edit','edit'),('visual','visual-mode control'),('visual-edit','visual-mode edit'),
 ('mode','mode change'),('undo','undo / redo / repeat'),('marks-regs-macros','marks / registers / macros'),('count','count'),
 ('prefix','prefix'),('insert-motion','insert-mode motion'),('insert-edit','insert-mode edit'),('insert-other','insert-mode other'),
 ('completion','completion'),('window','window (CTRL-W)'),('fold','fold'),('spell','spell'),('diff','diff'),
 ('include-search','include-file search'),('other','files / tags / buffers / misc'),('mouse','mouse'),('unused','not used / reserved'),
])
SECT = [('normal','Normal mode (`normal-index`)'),('g','`g` prefix'),('z','`z` prefix'),('brackets','`[` / `]` prefix'),
        ('objects','Text objects (`objects`)'),('op-pending','Operator-pending (`operator-pending-index`)'),('visual','Visual mode (`visual-index`)'),
        ('insert','Insert mode (`insert-index`)'),('insert-ctrl-x','Insert CTRL-X submode'),('insert-completion','Insert completion popup'),
        ('ctrl-w','Window commands (`CTRL-W`)')]
inv_md = []
counts = collections.Counter()
for s, title in SECT:
    rows = [e for e in N if e['section'] == s]
    inv_md.append(f'\n### {title} — {len(rows)} rows\n')
    inv_md.append('| Tag | Keys | Note | Category | Action |')
    inv_md.append('|---|---|---|---|---|')
    for e in rows:
        counts[e['cat']] += 1
        inv_md.append(f"| {code(e['tag']) if e['tag'] else '—'} | {code(e['keys'])} | {e['note']} | {CATNAME[e['cat']]} | {e['desc']} |")
cat_md = ['| Category | Rows |', '|---|---|'] + [f'| {CATNAME[c]} | {counts[c]} |' for c in CATNAME if counts[c]]

# nvim default mappings.
dm = ['| Mode | Keys | Mapping |', '|---|---|---|']
for line in open('nvim_defaults.tsv'):
    m, lhs, rhs = line.rstrip('\n').split('\t', 2)
    if lhs.startswith('<Plug>'): continue
    dm.append(f'| {m} | {code(lhs.replace(" ", "<Space>"))} | {rhs.replace("|", chr(92)+"|")} |')

# vim 9.1 vs nvim 0.12 index differences.
a = {(e['section'], e['tag']): e for e in V if e['tag']}
b = {(e['section'], e['tag']): e for e in N if e['tag']}
diff_md = []
for k in sorted(a.keys() - b.keys()):
    if 'Scroll' in k[1]: continue
    diff_md.append(f"- Vim only: {code(a[k]['keys'])} ({k[0]}) — {a[k]['desc']}")
for k in sorted(b.keys() - a.keys()):
    diff_md.append(f"- nvim only: {code(b[k]['keys'])} ({k[0]}) — {b[k]['desc']}")
diff_md.append('- `Q`: Vim enters Ex mode; nvim replays the last recorded register.')
diff_md.append('- `Y`: both index it as `yy`; nvim maps it to `y$` by default.')
diff_md.append('- `g<End>`: nvim goes to the rightmost *non-blank*; Vim\'s index says "same as `g$`".')
diff_md.append('- `CTRL-W CTRL-C`: Vim closes the window; nvim makes it a no-op.')

op_md = ['| | Keys | Mode | Action |', '|---|---|---|---|']
for e in N:
    if e['cat'] in ('operator', 'op-force') or (e['section'] == 'z' and e['keys'] == 'zf{motion}'):
        op_md.append(f"| [ ] | {code(e['keys'])} | {e['section']} | {e['desc']} |")
json.dump(dict(ops='\n'.join(op_md), motion='\n'.join(motion_md), scroll='\n'.join(scroll_md), obj='\n'.join(obj_md), edge='\n'.join(edge_md),
               inv='\n'.join(inv_md), cats='\n'.join(cat_md), defaults='\n'.join(dm), diff='\n'.join(diff_md),
               total=len(N), specs=len(R)), open('fragments.json', 'w'))
print(len(N), len(R), dict(counts))
