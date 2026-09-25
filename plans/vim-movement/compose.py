import json
f = json.load(open('fragments.json'))
opts = [l.split('=',1) for l in open('vim_opts.txt').read().split('\n') if l]
nopts = dict(l.split('=',1) for l in open('nvim_opts.txt').read().split('\n') if l)
opt_rows = '\n'.join(f"| `{k}` | `{v}` | `{nopts[k]}` |" for k, v in opts if v != nopts[k] or k in ('whichwrap','selection','iskeyword','matchpairs'))

doc = """# Vim movement checklist — `keydo_vim_movement`

Goal: a vim-faithful movement plugin, built like `keydo_helix_movement` (thin actions and keymap over
pure fns in `keydo_core::movement`). This file lists every key vim ships with, the exact behaviour of
every motion as recorded from a real editor, and what keydo already has for each one.

Reference: Neovim 0.12.1, `nvim --clean`. Vim 9.1 differences are listed at the end. Choosing the
reference is still an open decision (see below).

Legend:
- `[ ]` / `[x]`: not implemented / implemented in the plugin.
- Type: how an operator treats the motion. `excl` exclusive, `incl` inclusive, `line` linewise,
  `excl¹` exclusive and the probe also triggered `:h exclusive-linewise` rule 1, `—` rejected as an
  operator target.
- Jump: whether the motion sets the previous-context mark, which is what adds a jumplist entry.
  `n/a` for `''` and ``` `` ```, which swap with that mark.
- `excl, op differs` (`]]`): after an operator the motion stops earlier; see `d]]-linewise-rule`.
- Probe: the keys fed to nvim and the cursor before → after, as `line:col` (1-based line, 0-based
  column) in `plugins/keydo_vim_movement/parity/fixture.txt`. The window is 80×22 and the options
  are nvim's `--clean` defaults: `nostartofline`, `scrolloff=0`.
- keydo building block: `core:` names an existing `Editor` method / `keydo_core::movement` fn. Reuse
  is **unverified** until the conformance suite below passes against it. `new-core` means a new pure
  fn in `keydo_core::movement`. `infra:` means missing machinery.

## How this list was built

Nothing here is written from memory.

1. Inventory: `vim-movement/parse_index.py` parses nvim's `runtime/doc/index.txt` (`:h index`).
   Every row of the insert, normal, text-object, `CTRL-W`, `[`/`]`, `g`, `z`, operator-pending and
   visual tables is included: @@total@@ rows, which is 658 `|tag|` rows, 8 `*tag*` scroll-wheel rows and
   26 untagged rows ("not used", reserved, completion keys). Each count matches a raw line count of
   the file. Command-line editing, terminal mode and Ex
   commands are out of scope for a movement plugin and are not listed.
2. Categories are hand-assigned (`categories.py`). `index.txt` flags motions with note `1`. The
   generator asserts that every row flagged `1` appears in a motion or scroll table below.
3. Behaviour: `keydo_vim_movement/parity/probe.lua` runs @@specs@@ specs (`specs.json`) in headless
   nvim. For each spec it loads the fixture fresh, runs the keys, and records the cursor, the mode,
   the visual range, whether the previous-context mark moved, and the scroll position. Then it
   reloads the fixture, runs `d{keys}`, and records the register text and type. `classify.py`
   derives exclusive/inclusive/linewise by comparing the deleted text with the start→end span.
4. Probe integrity: every spec was re-run in its own nvim process and matched the batch run, so no
   state leaks between specs. Two batch runs are byte-identical. That check caught two harness bugs
   while this file was being written: an option set by one spec carried into later ones, and
   `winrestview` without `curswant` lost the column.

What the probe corrected in the docs:
- `index.txt` flags `CTRL-F`, `CTRL-B`, `<S-Down>`, `<S-Up>`, `<Tab>`, `CTRL-O` and `g;` as motions.
  Each is rejected after an operator (probes `op-*`). `g,` is flagged too; its operator probe was
  inconclusive because the setup left `g,` with nowhere to go.
- `<C-End>` is documented as "same as `G`". It goes to the last *character* and is inclusive; `G` is
  linewise.
- `]]` stops at a different place after an operator than when used alone.
- In nvim, `%` is mapped to matchit by default. The builtin `%` probed here is reached with
  `normal!`/`noremap`.

Regenerate with `plans/vim-movement/regenerate.sh`. It needs `nvim` and `vim` on `PATH` and
rewrites this file. Tables are generated; prose lives in `compose.py`. Checkbox state has to be
carried over by hand until the enforcement test (below) exists.

## Open decisions

1. Reference editor: Neovim 0.12 or Vim 9.1. Core motion semantics are identical. They differ in
   option defaults that change motion results (`startofline`: nvim keeps the column on `G`, `gg`,
   `H`, `M`, `L` (probed) and the paging commands (per `:h 'startofline'`), while Vim goes to the
   first non-blank; `scrolloff`, 5 in Vim and 0 in nvim, clamps `H`/`L` (probed)), in a
   few keys (`Y`, `Q`, `&`, `g<End>`), and in nvim's default mappings (LSP `gr*`, `[d`, `]d`, `gc`
   commenting, unimpaired `[q`/`]b`/…). Recommendation: Neovim semantics with nvim option defaults,
   with the default-mapping layer triaged separately. That is what most vim users run today, and it
   is what the probe records.
2. Scope. The rows fall into these categories:

@@cats@@

   Proposed in scope: motion, navigation, scroll/page, text object, operator (+ force), edit,
   visual control/edit, mode change, count, undo/redo/repeat, marks/registers/macros, insert-mode
   motion/edit. Proposed out (other plugins or subsystems keydo lacks): window, fold, spell, diff,
   completion, include-file search, files/tags/buffers/misc, mouse, not used. Operators are the
   important call: vim motions are mostly used as operator targets (`dw`, `c}`, `y%`), so a motion
   plugin without operator-pending mode covers half of each motion's contract.
3. `gd`/`gD` are builtin text heuristics in vim, and `keydo_helix_movement` binds `gd` to LSP
   goto-definition. Same for nvim's `grr`/`gra`/`grn`/`gri`/`grt`/`gO` defaults.

## Where vim diverges from keydo's helix-shaped core

The ask is to keep logic in `keydo_core::movement` and reuse it. That works for some motions and
fails for others. These divergences are confirmed from the probe (vim side) and from keydo's
source (keydo side):

- Cursor model. The vim normal-mode cursor sits on a character and never on the EOL cell (`l`
  stops at the last char, but `dl` still deletes it). The helix plugin widens a bare cursor to a
  1-wide selection (`normalize_selection` → `min_width_1`). The vim plugin needs its own
  normalization that clamps off EOL outside insert mode and op-pending.
- Motion results are positions plus a type (exclusive/inclusive/linewise) plus a jump flag. The core
  fns return helix `Range`s (anchor + head), so the vim target has to be derived per motion. For
  `w`, helix selects `value ` and the cursor rests on the trailing space (col 13). Vim lands on
  `=` (col 14), which is the range head.
- Word motions: vim treats an empty line as a word, so `w` and `b` stop on it and `e` does not.
  Word chars differ too. Below 256, vim uses `iskeyword` (`@,48-57,_,192-255`, which makes `×` and
  `÷` word chars). Above 256 it uses Unicode classes (`:h iskeyword`), under which CJK and emoji form
  separate word classes. keydo's `char_is_word` is `is_alphanumeric() || '_'`. This is from the docs
  and not probed yet; it needs unicode fixtures.
- `h`/`l`/`<Left>`/`<Right>` do not cross lines. `<BS>`/`CTRL-H`/`<Space>` do (`whichwrap=b,s`).
  keydo's `move_char_left/right` cross lines.
- Sticky column: after `$`, `j`/`k` stick to end of line (`curswant` = MAXCOL). keydo has a sticky
  column (`old_visual_position`) but no end-of-line sentinel.
- `j`/`k` are textual lines and `gj`/`gk` are screen lines. That is the reverse of the helix
  plugin, where `j`/`k` are visual. The core has both (`move_line_*`, `move_visual_line_*`).
- `G`/`gg`: vim keeps the column (`nostartofline`) or goes to the first non-blank (`startofline`).
  keydo's `goto_line` always lands on column 0 and clamps to `last_nonblank_line`.
- Paragraphs: vim `}` lands on the blank line after the paragraph. keydo's `move_next_paragraph`
  (helix port) skips the blank lines and lands on the next paragraph's first line.
- `t`/`T`: `tx` repeated does not advance in vim. keydo's `find_till_char` advances on repeat (its
  own test is named `find_till_char_stops_before_and_advances_on_repeat`). `;` after `t` does skip
  the adjacent match.
- `%` also scans forward on the line to the first bracket, and matches `/* */` and
  `#if`/`#else`/`#endif`. keydo's `goto_matching_bracket` only matches brackets under the cursor.
- `|` and `gm` use screen columns (a tab is `tabstop` wide), and `go` uses bytes. keydo positions
  are char indices.
- Operator-context rules that no single motion fn can express: `cw` acts like `ce`, `dw` on a line's
  last word stops at EOL, exclusive→inclusive (rule 1), exclusive→linewise (rule 2), `d-special`,
  `]]` stopping below `}` after an operator, and forcing with `o_v`/`o_V`/`o_CTRL-V`. These belong
  in an operator-pending layer (core, not plugin), since every future modal plugin would need it.
- Missing infrastructure: operator-pending mode, jumplist, vim marks (`keydo_core::mark` provides
  edit-tracking positions to build them on), changelist, last-find memory for `;`/`,`, and
  dot-repeat. Search exists in `keydo_buffer_search` but not as a motion with offsets.

Implication: most vim motions need either a vim-specific pure fn in `keydo_core::movement` or a
parameterized version of the helix one (e.g. a word-motion config for empty-line-as-word and
`iskeyword`). The logic can still live in core with plugin actions staying thin. It cannot be
assumed to be the same code, which is why the conformance suite comes before reuse decisions.

## Testing strategy

Vim's contract is its behaviour, and the docs are wrong in places (see above). So the test oracle is
nvim itself, recorded ahead of time so CI never needs nvim installed.

1. Unit tests on pure fns in `keydo_core::movement`, as today. Every new vim-specific fn gets the
   same treatment.
2. Conformance corpus in `plugins/keydo_vim_movement/parity/`: `specs.json` (start, keys, options)
   → `results.json` (cursor, mode, visual start, topline/leftcol, jump, and after the operator the
   changed lines and cursor), recorded from nvim by `record.sh` and checked in with the plugin it
   holds to account. `keydo::testing` (feature `testing`) replays it:
   - `Headless` builds a real `Keydo` (plugins, actions, keymaps) and runs it on the same
     `ServerRunner` a client uses, minus the socket. Keys go through the runner's terminal-input
     path, every message they queue is processed, and the window is rendered after each batch, so
     view-relative motions see a real viewport. Renders go to an in-memory client that discards them.
   - `keys::parse_vim_keys` turns vim key notation into key events. `<S-+>`/`<S-->` are rejected:
     keydo folds Shift into the character, so no chord can bind them.
   - `keydo::testing::parity` is the part every movement plugin's parity test shares, whatever
     editor recorded its corpus: each field gets its own verdict (match, mismatch, or unobservable,
     e.g. jump until keydo has a jumplist); a spec is pass, partial (no mismatch but some
     unobservable), fail, or unsupported; `check_view` stops a run whose editor does not get the
     recorded text area and scrolloff; `Report::check_ratchet` fails when a spec listed as matching
     stops matching, and `KEYDO_PARITY_BLESS=1` rewrites the list.
   - `keydo_vim_movement/tests/nvim/` is the nvim-specific part: the corpus format and `run`, which
     replays each spec from a fresh editor twice (as typed, and after `d` or the spec's operator
     plus `<Esc>`). Specs whose setup is Ex commands or vim options are unsupported.
     `tests/parity.rs` wires it up with an adapter mapping the plugin's modes to vim's.
   `results.json` records the nvim release, the text area (80×22) and the scrolloff it ran with,
   so a re-recording under different conditions shows up in its diff and fails the run.
   Columns are char indices on both sides (the probe records `getcursorcharpos`).
3. Generated coverage: the hand-written specs pin down known rules. A generator should also record
   every motion × every start position × a set of edge fixtures (empty buffer, one line, blank-line
   runs, tabs, trailing whitespace, unicode, last line without newline), plus `d`/`c`/`y` × motion and
   counts. Thousands of cases cost nothing to record and catch the edges nobody thinks to write.
4. Tracking enforcement: a test asserts that the plugin's bound key sequences equal the `[x]` rows
   in this file and that every `[x]` row has at least one conformance case. The checklist then
   cannot drift from the code.

Known limits: a full run builds up to two editors per spec and takes about 25s in a debug
build. 51 of the 276 specs are unsupported until their Ex-command setup (marks, jumps, folds,
options) is translated into keys or staged state.

## Motions

@@motion@@

## Scroll, page, jumplist, changelist

`Operator target?` is whether nvim accepted the key after `d` (`not probed` for view commands).

@@scroll@@

## Text objects

Each object was probed as `v{obj}` (the selection) and `d{obj}` (the register type).

@@obj@@

## Operators

@@ops@@

## Edge cases the probe pins down

@@edge@@

## Full inventory

Every in-scope row of `:h index` (nvim 0.12.1), in index order. The category drives triage; the
motion, scroll and object rows above carry the detail.
@@inv@@

## nvim default mappings (`:h default-mappings`)

These are not in `index.txt`. Dumped from `nvim --clean` with `nvim_get_keymap`, excluding `<Plug>`
targets.

@@defaults@@

## Vim 9.1 vs Neovim 0.12.1

Index differences (from parsing both `index.txt` files):

@@diff@@

Option defaults that differ, or that motion semantics depend on (`vim --clean` vs `nvim --clean`):

| Option | Vim 9.1 | nvim 0.12.1 |
|---|---|---|
@@opt_rows@@

The `cpoptions` difference does not change behaviour: Vim's `z` and nvim's `_` both enable the `cw`
special case, and nvim applies `d-special` unconditionally.
"""
f['opt_rows'] = opt_rows
for k, v in f.items(): doc = doc.replace('@@%s@@' % k, str(v))
import re; assert not re.search(r'@@[a-z_]+@@', doc)
open('../vim-movement-checklist.md', 'w').write(doc)
print(len(doc.splitlines()), 'lines')
