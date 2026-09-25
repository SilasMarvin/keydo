# Vim movement checklist — `keydo_vim_movement`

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
   visual tables is included: 692 rows, which is 658 `|tag|` rows, 8 `*tag*` scroll-wheel rows and
   26 untagged rows ("not used", reserved, completion keys). Each count matches a raw line count of
   the file. Command-line editing, terminal mode and Ex
   commands are out of scope for a movement plugin and are not listed.
2. Categories are hand-assigned (`categories.py`). `index.txt` flags motions with note `1`. The
   generator asserts that every row flagged `1` appears in a motion or scroll table below.
3. Behaviour: `keydo_vim_movement/parity/probe.lua` runs 276 specs (`specs.json`) in headless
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

| Category | Rows |
|---|---|
| motion | 127 |
| navigation (not an operator target) | 5 |
| scroll / page | 31 |
| text object | 72 |
| operator | 15 |
| operator force | 3 |
| edit | 40 |
| visual-mode control | 15 |
| visual-mode edit | 30 |
| mode change | 32 |
| undo / redo / repeat | 7 |
| marks / registers / macros | 8 |
| count | 9 |
| prefix | 5 |
| insert-mode motion | 22 |
| insert-mode edit | 30 |
| insert-mode other | 7 |
| completion | 32 |
| window (CTRL-W) | 76 |
| fold | 25 |
| spell | 11 |
| diff | 2 |
| include-file search | 12 |
| files / tags / buffers / misc | 32 |
| mouse | 29 |
| not used / reserved | 15 |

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


### Left-right

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `h` | cursor N chars to the left | excl | no | `h` 15:8→15:7 | core:`move_char_left` — must clamp to the line (helix crosses lines) |
| [ ] | `<Left>` | same as "h" | excl | no | `<Left>` 15:8→15:7 | same as `h` |
| [ ] | `CTRL-H` | same as "h" | excl | no | `<C-H>` 15:8→15:7 | same as `<BS>` |
| [ ] | `<BS>` | same as "h" | excl | no | `<BS>` 15:8→15:7 | core:`move_char_left` — crosses lines (`whichwrap` has `b`) but must skip the EOL cell |
| [ ] | `l` | cursor N chars to the right | excl | no | `l` 15:8→15:9 | core:`move_char_right` — must clamp to the last char (normal mode never rests on EOL) |
| [ ] | `<Right>` | same as "l" | excl | no | `<Right>` 15:8→15:9 | same as `l` |
| [ ] | `<Space>` | same as "l" | excl | no | `<Space>` 15:8→15:9 | core:`move_char_right` — crosses lines (`whichwrap` has `s`) |
| [ ] | `0` | cursor to the first char of the line | excl | no | `0` 15:8→15:0 | core:`goto_line_start` |
| [ ] | `<Home>` | same as "0" | excl | no | `<Home>` 15:8→15:0 | same as `0` |
| [ ] | `^` | cursor to the first CHAR of the line | excl | no | `^` 15:8→15:4 | core:`goto_first_nonwhitespace` |
| [ ] | `$` | cursor to the end of Nth next line | incl | no | `$` 15:8→15:39 | core:`goto_line_end` + count (N-1 lines down) + sticky-EOL `curswant` |
| [ ] | `<End>` | same as "$" | incl | no | `<End>` 15:8→15:39 | same as `$` |
| [ ] | `g_` | cursor to the last CHAR N - 1 lines lower | incl | no | `g_` 15:8→15:39 | new-core: last non-blank, count N-1 lines down |
| [ ] | `g0` | when 'wrap' off go to leftmost character of the current line that is on the screen; when 'wrap' on go to the leftmost character of the current screen line | excl | no | `g0` 15:8→15:0 | new-core: screen-line start (layout) |
| [ ] | `g^` | when 'wrap' off go to leftmost non-white character of the current line that is on the screen; when 'wrap' on go to the leftmost non-white character of the current screen line | excl | no | `g^` 15:8→15:4 | new-core: screen-line first non-blank (layout) |
| [ ] | `g$` | when 'wrap' off go to rightmost character of the current line that is on the screen; when 'wrap' on go to the rightmost character of the current screen line | incl | no | `g$` 15:8→15:39 | new-core: screen-line end (layout) |
| [ ] | `g<End>` | same as "g$" but go to the rightmost non-blank character instead | incl | no | `g<End>` 15:8→15:39 | new-core: screen-line last non-blank (layout) |
| [ ] | `g<Home>` | same as "g0" | excl | no | `g<Home>` 15:8→15:0 | same as `g0` |
| [ ] | `gm` | go to character at middle of the screenline | excl | no | `gm` 15:8→15:39 | new-core: half the window width into the screen line |
| [ ] | `gM` | go to character at middle of the text line | excl | no | `gM` 15:8→15:20 | new-core: middle of the text line / count% |
| [ ] | `\|` | cursor to column N | excl | no | `5\|` 15:8→15:4 | core:`goto_column` — vim counts *screen* columns (a tab is `tabstop` wide) |
| [ ] | `f{char}` | cursor to Nth occurrence of {char} to the right | incl | no | `fh` 15:8→15:16 | core:`find_next_char` |
| [ ] | `F{char}` | cursor to the Nth occurrence of {char} to the left | excl | no | `Fi` 15:8→15:4 | core:`find_prev_char` |
| [ ] | `t{char}` | cursor till before Nth occurrence of {char} to the right | incl | no | `th` 15:8→15:15 | core:`find_till_char` — ⚠ keydo advances on repeat; vim `tx` repeated stays put |
| [ ] | `T{char}` | cursor till after Nth occurrence of {char} to the left | excl | no | `Ti` 15:8→15:5 | core:`till_prev_char` — same repeat caveat as `t` |
| [ ] | `;` | repeat latest f, t, F or T N times | incl | no | `;` 15:8→15:12 | infra: last-find memory |
| [ ] | `,` | repeat latest f, t, F or T in opposite direction N times | incl | no | `,` 15:20→15:32 | infra: last-find memory |

### Up-down

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `k` | cursor N lines upward | line | no | `k` 15:8→14:0 | core:`move_line_up` (textual) |
| [ ] | `<Up>` | same as "k" | line | no | `<Up>` 15:8→14:0 | same as `k` |
| [ ] | `CTRL-P` | same as "k" | line | no | `<C-P>` 15:8→14:0 | same as `k` |
| [ ] | `j` | cursor N lines downward | line | no | `j` 15:8→16:8 | core:`move_line_down` (textual) |
| [ ] | `<Down>` | same as "j" | line | no | `<Down>` 15:8→16:8 | same as `j` |
| [ ] | `CTRL-J` | same as "j" | line | no | `<C-J>` 15:8→16:8 | same as `j` |
| [ ] | `<NL>` | same as "j" | line | no | `<NL>` 15:8→16:8 | same as `j` |
| [ ] | `CTRL-N` | same as "j" | line | no | `<C-N>` 15:8→16:8 | same as `j` |
| [ ] | `gk` | like "k", but when 'wrap' on go N screen lines up | excl | no | `gk` 15:8→14:0 | core:`move_visual_line_up` |
| [ ] | `g<Up>` | same as "gk" | excl | no | `g<Up>` 15:8→14:0 | same as `gk` |
| [ ] | `gj` | like "j", but when 'wrap' on go N screen lines down | excl | no | `gj` 15:8→16:8 | core:`move_visual_line_down` |
| [ ] | `g<Down>` | same as "gj" | excl | no | `g<Down>` 15:8→16:8 | same as `gj` |
| [ ] | `-` | cursor to the first CHAR N lines higher | line | no | `-` 15:8→14:0 | new-core: N lines up, first non-blank |
| [ ] | `+` | same as <CR> | line | no | `+` 15:8→16:4 | new-core: N lines down, first non-blank |
| [ ] | `<CR>` | cursor to the first CHAR N lines lower | line | no | `<CR>` 15:8→16:4 | same as `+` |
| [ ] | `CTRL-M` | same as <CR> | line | no | `<C-M>` 15:8→16:4 | same as `+` |
| [ ] | `_` | cursor to the first CHAR N - 1 lines lower | line | no | `_` 15:8→15:4 | new-core: N-1 lines down, first non-blank |
| [ ] | `G` | cursor to line N, default last line | line | yes | `G` 15:8→50:8 | core:`goto_line`/`goto_last_line` — column follows `startofline` |
| [ ] | `<C-End>` | same as "G" | incl | yes | `<C-End>` 15:8→50:24 | new-core: last line, **last char**, inclusive (not the same as `G`) |
| [ ] | `gg` | cursor to line N, default first line | line | yes | `gg` 15:8→1:8 | core:`goto_line`/`goto_file_start` — column follows `startofline` |
| [ ] | `<C-Home>` | same as "gg" | line | yes | `<C-Home>` 15:8→1:8 | same as `gg` |
| [ ] | `{count}%` | go to N percentage in the file | line | yes | `50%` 15:8→25:8 | new-core: line at N% of the buffer |
| [ ] | `go` | cursor to byte N in the buffer | excl | yes | `40go` 15:8→4:0 | new-core: byte offset N — keydo positions are chars; decide |

### Word

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `w` | cursor N words forward | excl | no | `w` 15:8→15:14 | core:`move_next_word_start` — ⚠ target is the helix range head, empty line counts as a word |
| [ ] | `<S-Right>` | same as "w" | excl | no | `<S-Right>` 15:8→15:14 | same as `w` |
| [ ] | `<C-Right>` | same as "w" | excl | no | `<C-Right>` 15:8→15:14 | same as `w` |
| [ ] | `W` | cursor N WORDS forward | excl | no | `W` 15:8→15:14 | core:`move_next_long_word_start` — same caveats as `w` |
| [ ] | `b` | cursor N words backward | excl | no | `b` 15:8→15:4 | core:`move_prev_word_start` — empty line counts as a word |
| [ ] | `<S-Left>` | same as "b" | excl | no | `<S-Left>` 15:8→15:4 | same as `b` |
| [ ] | `<C-Left>` | same as "b" | excl | no | `<C-Left>` 15:8→15:4 | same as `b` |
| [ ] | `B` | cursor N WORDS backward | excl | no | `B` 15:8→15:4 | core:`move_prev_long_word_start` |
| [ ] | `e` | cursor forward to the end of word N | incl | no | `e` 15:8→15:12 | core:`move_next_word_end` — `e` skips empty lines |
| [ ] | `E` | cursor forward to the end of WORD N | incl | no | `E` 15:8→15:12 | core:`move_next_long_word_end` |
| [ ] | `ge` | go backwards to the end of the previous word | incl | no | `ge` 15:8→15:6 | core:`move_prev_word_end` |
| [ ] | `gE` | go backwards to the end of the previous WORD | incl | no | `gE` 15:8→15:6 | core:`move_prev_long_word_end` |

### Text-object motions

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `(` | cursor N sentences backward | excl | yes | `(` 23:20→23:15 | new-core: sentence motions |
| [ ] | `)` | cursor N sentences forward | excl | yes | `)` 23:20→23:33 | new-core: sentence motions |
| [ ] | `{` | cursor N paragraphs backward | excl | yes | `{` 23:20→22:0 | core:`move_prev_paragraph` — ⚠ vim lands *on* the blank line; helix semantics differ |
| [ ] | `}` | cursor N paragraphs forward | excl¹ | yes | `}` 23:20→26:0 | core:`move_next_paragraph` — same caveat as `{` |
| [ ] | `[[` | cursor N sections backward | excl | yes | `[[` 8:4→6:0 | new-core: sections (`{` in column 0, `sections` nroff macros) |
| [ ] | `]]` | cursor N sections forward | excl, op differs | yes | `]]` 8:10→14:0 | new-core: sections; after an operator also stops below `}` in column 0 |
| [ ] | `[]` | cursor N SECTIONS backward | excl | yes | `[]` 8:4→1:0 | new-core: sections (`}` in column 0) |
| [ ] | `][` | cursor N SECTIONS forward | excl¹ | yes | `][` 8:10→11:0 | new-core: sections (`}` in column 0) |

### Brackets and program structure

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `%` | find the next (curly/square) bracket on this line and go to its match, or go to matching comment bracket, or go to matching preprocessor directive. | incl | yes | `%` 15:22→15:24 | core:`goto_matching_bracket` — vim also scans forward on the line, and matches `/* */` and `#if`/`#else`/`#endif` |
| [ ] | `[(` | cursor N times back to unmatched '(' | excl | yes | `[(` 15:23→15:22 | new-core: unmatched bracket search |
| [ ] | `[{` | cursor N times back to unmatched '{' | excl | yes | `[{` 8:8→7:15 | new-core: unmatched bracket search |
| [ ] | `])` | cursor N times forward to unmatched ')' | excl | yes | `])` 15:23→15:24 | new-core: unmatched bracket search |
| [ ] | `]}` | cursor N times forward to unmatched '}' | excl | yes | `]}` 8:8→9:4 | new-core: unmatched bracket search |
| [ ] | `[#` | cursor to N previous unmatched #if, #else or #ifdef | line | yes | `[#` 18:6→17:0 | new-core: preprocessor conditional |
| [ ] | `]#` | cursor to N next unmatched #endif or #else | line | yes | `]#` 18:6→19:0 | new-core: preprocessor conditional |
| [ ] | `[/` | cursor to N previous start of a C comment | excl | yes | `[/` 4:4→3:0 | new-core: C comment bounds |
| [ ] | `[*` | same as "[/" | excl | yes | `[*` 4:4→3:0 | same as `[/` |
| [ ] | `]/` | cursor to N next end of a C comment | excl | yes | `]/` 3:6→4:20 | new-core: C comment bounds |
| [ ] | `]*` | same as "]/" | excl | yes | `]*` 3:6→4:20 | same as `]/` |
| [ ] | `[m` | cursor N times back to start of member function | excl | yes | `[m` 8:8→7:15 | new-core: Java-style method start/end |
| [ ] | `]m` | cursor N times forward to end of member function | excl¹ | yes | `]m` 8:10→11:0 | new-core: Java-style method start/end |

### Marks

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `'{a-zA-Z0-9}` | cursor to the first CHAR on the line with mark {a-zA-Z0-9} | line | yes | `'a` 15:8→20:4 | infra: marks |
| [ ] | `` `{a-zA-Z0-9} `` | cursor to the mark {a-zA-Z0-9} | excl | yes | `` `a `` 15:8→20:10 | infra: marks |
| [ ] | `g'{mark}` | like \|'\| but without changing the jumplist | line | no | `g'a` 15:8→20:4 | infra: marks |
| [ ] | `` g`{mark} `` | like \|`\| but without changing the jumplist | excl | no | `` g`a `` 15:8→20:10 | infra: marks |
| [ ] | `['` | cursor to previous lowercase mark, on first non-blank | line | yes | `['` 15:8→8:8 | infra: marks |
| [ ] | `]'` | cursor to next lowercase mark, on first non-blank | line | yes | `]'` 15:8→20:4 | infra: marks |
| [ ] | `` [` `` | cursor to previous lowercase mark | excl | yes | `` [` `` 15:8→8:8 | infra: marks |
| [ ] | `` ]` `` | cursor to next lowercase mark | excl | yes | `` ]` `` 15:8→20:10 | infra: marks |
| [ ] | `''` | cursor to the first CHAR of the line where the cursor was before the latest jump. | line | n/a | `''` 15:8→3:0 | infra: jumplist / previous-context mark |
| [ ] | `` `` `` | cursor to the position before latest jump | excl | n/a | `` `` `` 15:8→3:0 | infra: jumplist / previous-context mark |
| [ ] | `'<` | cursor to the first CHAR of the line where highlighted area starts/started in the current buffer. | line | yes | `'<` 15:8→5:0 | infra: marks (last visual) |
| [ ] | `'>` | cursor to the first CHAR of the line where highlighted area ends/ended in the current buffer. | line | yes | `'>` 15:8→7:4 | infra: marks (last visual) |
| [ ] | `` `< `` | cursor to the start of the highlighted area | excl | yes | `` `< `` 15:8→5:4 | infra: marks (last visual) |
| [ ] | `` `> `` | cursor to the end of the highlighted area | excl | yes | `` `> `` 15:8→7:4 | infra: marks (last visual) |
| [ ] | `'[` | cursor to the first CHAR on the line of the start of last operated text or start of put text | line | yes | `'[` 15:8→5:0 | infra: marks (last change/yank) |
| [ ] | `']` | cursor to the first CHAR on the line of the end of last operated text or end of put text | line | yes | `']` 15:8→6:0 | infra: marks (last change/yank) |
| [ ] | `` `[ `` | cursor to the start of last operated text or start of putted text | excl | yes | `` `[ `` 15:8→5:0 | infra: marks (last change/yank) |
| [ ] | `` `] `` | cursor to the end of last operated text or end of putted text | excl | yes | `` `] `` 15:8→6:0 | infra: marks (last change/yank) |
| [ ] | `'(` | cursor to the first CHAR on the line of the start of the current sentence | line | yes | `'(` 23:20→23:0 | new-core: derived from sentence fns |
| [ ] | `')` | cursor to the first CHAR on the line of the end of the current sentence | line | yes | `')` 23:20→23:0 | new-core: derived from sentence fns |
| [ ] | `` `( `` | cursor to the start of the current sentence | excl | yes | `` `( `` 23:20→23:15 | new-core: derived from sentence fns |
| [ ] | `` `) `` | cursor to the end of the current sentence | excl | yes | `` `) `` 23:20→23:33 | new-core: derived from sentence fns |
| [ ] | `'{` | cursor to the first CHAR on the line of the start of the current paragraph | line | yes | `'{` 23:20→22:0 | derived from `{`/`}` |
| [ ] | `'}` | cursor to the first CHAR on the line of the end of the current paragraph | line | yes | `'}` 23:20→26:0 | derived from `{`/`}` |
| [ ] | `` `{ `` | cursor to the start of the current paragraph | excl | yes | `` `{ `` 23:20→22:0 | derived from `{`/`}` |
| [ ] | `` `} `` | cursor to the end of the current paragraph | excl¹ | yes | `` `} `` 23:20→26:0 | derived from `{`/`}` |

### Search

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `/{pattern}<CR>` | search forward for the Nth occurrence of {pattern} | excl | yes | `/helper<CR>` 15:8→15:16 | keydo_buffer_search + search-as-motion + offsets (`/e`, `/s+1`, `;`) |
| [ ] | `?{pattern}<CR>` | search backward for the Nth previous occurrence of {pattern} | excl | yes | `?helper<CR>` 15:8→5:4 | as `/` |
| [ ] | `/<CR>` | search forward for {pattern} of last search | excl | yes | `/<CR>` 15:8→16:4 | as `/` |
| [ ] | `?<CR>` | search backward for {pattern} of last search | excl | yes | `?<CR>` 15:8→5:4 | as `/` |
| [ ] | `n` | repeat the latest '/' or '?' N times | excl | yes | `n` 15:8→15:16 | keydo_buffer_search |
| [ ] | `N` | repeat the latest '/' or '?' N times in opposite direction | excl | yes | `N` 15:8→5:4 | keydo_buffer_search |
| [ ] | `*` | search forward for the Nth occurrence of the ident under the cursor | excl | yes | `*` 15:8→16:12 | new-core: word under cursor → `\<word\>` search |
| [ ] | `#` | search backward for the Nth occurrence of the ident under the cursor | excl | yes | `#` 15:8→20:26 | as `*` |
| [ ] | `g*` | like "*", but without using "\<" and "\>" | excl | yes | `g*` 15:8→16:12 | as `*`, no word boundaries |
| [ ] | `g#` | like "#", but without using "\<" and "\>" | excl | yes | `g#` 15:8→20:26 | as `g*` |
| [ ] | `gd` | go to definition of word under the cursor in current function | excl | yes | `gd` 20:11→15:8 | new-core: local-declaration heuristic (⚠ helix plugin binds `gd` to LSP) |
| [ ] | `gD` | go to definition of word under the cursor in current file | excl | yes | `gD` 20:11→15:8 | new-core: global-declaration heuristic |
| [ ] | `gn` | find the next match with the last used search pattern and Visually select it | selects match | no | `gn` 15:8→15:21 | search + visual |
| [ ] | `gN` | find the previous match with the last used search pattern and Visually select it | selects match | no | `gN` 15:8→5:4 | search + visual |

### Window-relative

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `H` | cursor to line N from top of screen | line | yes | `H` 30:4→20:4 | core:`goto_window(Top)` + count + `scrolloff` clamp |
| [ ] | `M` | cursor to middle line of screen | line | yes | `M` 25:4→30:4 | core:`goto_window(Center)` |
| [ ] | `L` | cursor to line N from bottom of screen | line | yes | `L` 25:4→41:4 | core:`goto_window(Bottom)` + count + `scrolloff` clamp |

### Other

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `:` | start entering an Ex command | excl | no | `:call cursor(20,5)<CR>` 15:8→20:4 | cmdline as a motion (`d:call …<CR>`) |
| [ ] | `<LeftMouse>` | move cursor to the mouse click position | · | · | not probed | mouse |

### Blocked on another subsystem

| | Keys | Vim action (`:h index`) | Type | Jump | nvim probe (`line:col`, 0-based col) | keydo building block |
|---|---|---|---|---|---|---|
| [ ] | `[z` | move to start of open fold | excl | yes | `[z` 15:8→13:0 | blocked: folds |
| [ ] | `]z` | move to end of open fold | excl¹ | yes | `]z` 15:8→21:0 | blocked: folds |
| [ ] | `zj` | move to the start of the next fold | excl¹ | yes | `zj` 3:2→5:0 | blocked: folds |
| [ ] | `zk` | move to the end of the previous fold | excl | yes | `zk` 30:3→21:0 | blocked: folds |
| [ ] | `[s` | move to the previous misspelled word | · | · | not probed | blocked: spell |
| [ ] | `]s` | move to next misspelled word | · | · | not probed | blocked: spell |
| [ ] | `[c` | cursor N times backwards to start of change | · | · | `[c` 15:8→stays | blocked: diff mode |
| [ ] | `]c` | cursor N times forward to start of change | · | · | `]c` 15:8→stays | blocked: diff mode |

## Scroll, page, jumplist, changelist

`Operator target?` is whether nvim accepted the key after `d` (`not probed` for view commands).

| | Keys | Vim action | Operator target? | nvim probe | keydo building block |
|---|---|---|---|---|---|
| [ ] | `CTRL-B` | scroll N screens Backwards | no | `<C-B>` 40:4→30:4, scrolls | core:`move_page_up` |
| [ ] | `CTRL-D` | scroll Down N lines (default: half a screen) | no | `<C-D>` 5:4→16:4, scrolls | core:`move_half_page_down` + sticky count (`scroll`) |
| [ ] | `CTRL-E` | scroll N lines upwards (N lines Extra) | no | `<C-E>` 5:4→stays, scrolls | core:`scroll_view` |
| [ ] | `CTRL-F` | scroll N screens Forward | no | `<C-F>` 5:4→21:0, scrolls | core:`move_page_down` |
| [ ] | `<Tab>` | go to N newer entry in jump list | no | `3G40G<C-O><C-O><Tab>` 15:8→3:8 | infra: jumplist |
| [ ] | `CTRL-I` | same as <Tab> | not probed | `3G40G<C-O><C-O><C-I>` 15:8→3:8 | infra: jumplist |
| [ ] | `<S-NL>` | same as CTRL-F | no | `<S-NL>` 5:4→21:0, scrolls | same as CTRL-F |
| [ ] | `<S-CR>` | same as CTRL-F | no | `<S-CR>` 5:4→21:0, scrolls | same as CTRL-F |
| [ ] | `CTRL-O` | go to N older entry in jump list | no | `3G40G<C-O>` 15:8→3:8 | infra: jumplist |
| [ ] | `CTRL-U` | scroll N lines Upwards (default: half a screen) | no | `<C-U>` 40:4→29:4, scrolls | core:`move_half_page_up` + sticky count (`scroll`) |
| [ ] | `CTRL-Y` | scroll N lines downwards | no | `<C-Y>` 40:4→stays, scrolls | core:`scroll_view` |
| [ ] | `<S-+>` | same as CTRL-F | no | `<S-+>` 5:4→21:0, scrolls | same as CTRL-F |
| [ ] | `<S-->` | same as CTRL-B | no | `<S-->` 40:4→30:4, scrolls | same as CTRL-B |
| [ ] | `<PageDown>` | same as CTRL-F | no | `<PageDown>` 5:4→21:0, scrolls | same as CTRL-F |
| [ ] | `<PageUp>` | same as CTRL-B | no | `<PageUp>` 40:4→30:4, scrolls | same as CTRL-B |
| [ ] | `<S-Down>` | same as CTRL-F | no | `<S-Down>` 5:4→21:0, scrolls | same as CTRL-F |
| [ ] | `<S-Up>` | same as CTRL-B | no | `<S-Up>` 40:4→30:4, scrolls | same as CTRL-B |
| [ ] | `g,` | go to N newer position in change list | inconclusive | `g;g;g,` 15:8→30:1, scrolls | infra: changelist |
| [ ] | `g;` | go to N older position in change list | no | `g;` 15:8→30:1, scrolls | infra: changelist |
| [ ] | `z<CR>` | redraw, cursor line to top of window, cursor on first non-blank | not probed | `z<CR>` 30:6→30:0, scrolls | align top + first non-blank |
| [ ] | `z{height}<CR>` | redraw, make window {height} lines high | · | not probed |  |
| [ ] | `z+` | cursor on line N (default line below window), otherwise like "z<CR>" | not probed | `z+` 30:6→42:0, scrolls | new: line below window to top |
| [ ] | `z-` | redraw, cursor line at bottom of window, cursor on first non-blank | not probed | `z-` 30:6→30:0, scrolls | align bottom + first non-blank |
| [ ] | `z.` | redraw, cursor line to center of window, cursor on first non-blank | not probed | `z.` 30:6→30:0 | align center + first non-blank |
| [ ] | `zH` | when 'wrap' off scroll half a screenwidth to the right | not probed | `zH` 15:20→stays | horizontal scroll (nowrap) |
| [ ] | `zL` | when 'wrap' off scroll half a screenwidth to the left | not probed | `zL` 15:20→15:39, leftcol 0→39 | horizontal scroll (nowrap) |
| [ ] | `z^` | cursor on line N (default line above window), otherwise like "z-" | not probed | `z^` 30:6→19:0, scrolls | new: line above window to bottom |
| [ ] | `zb` | redraw, cursor line at bottom of window | not probed | `zb` 30:6→stays, scrolls | align bottom (exists) |
| [ ] | `ze` | when 'wrap' off scroll horizontally to position the cursor at the end (right side) of the screen | not probed | `ze` 15:20→stays | horizontal scroll (nowrap) |
| [ ] | `zh` | when 'wrap' off scroll screen N characters to the right | not probed | `zh` 15:20→stays | horizontal scroll (nowrap) |
| [ ] | `zl` | when 'wrap' off scroll screen N characters to the left | not probed | `zl` 15:20→stays, leftcol 0→1 | horizontal scroll (nowrap) |
| [ ] | `zs` | when 'wrap' off scroll horizontally to position the cursor at the start (left side) of the screen | not probed | `zs` 15:20→stays, leftcol 0→20 | horizontal scroll (nowrap) |
| [ ] | `zt` | redraw, cursor line at top of window | not probed | `zt` 30:6→stays, scrolls | align top (exists in helix plugin) |
| [ ] | `zz` | redraw, cursor line at center of window | not probed | `zz` 30:6→stays | align center (exists) |
| [ ] | `z<Left>` | same as "zh" | not probed | `z<Left>` 15:20→stays | same as `zh` |
| [ ] | `z<Right>` | same as "zl" | not probed | `z<Right>` 15:20→stays, leftcol 0→1 | same as `zl` |

## Text objects

Each object was probed as `v{obj}` (the selection) and `d{obj}` (the register type).

| | Keys | Selects | nvim probe (`v{obj}` selection) | Register type after `d{obj}` | keydo building block |
|---|---|---|---|---|---|
| [ ] | `a"` | double quoted string | `va"` from 16:15: 16:11–16:22 = `"value=%d\n"` | charwise | new-core: quotes |
| [ ] | `a'` | single quoted string | `va'` from 24:48: 24:45–24:53 = `'single' ` | charwise | new-core: quotes |
| [ ] | `a(` | same as ab | `va(` from 15:23: 15:22–15:24 = `(3)` | charwise | new-core: bracket pairs |
| [ ] | `a)` | same as ab | `va)` from 15:23: 15:22–15:24 = `(3)` | charwise | new-core: bracket pairs |
| [ ] | `a<` | "a <>" from '<' to the matching '>' | `va<` from 1:12: 1:9–1:17 = `<stdio.h>` | charwise | new-core: bracket pairs |
| [ ] | `a>` | same as a< | `va>` from 1:12: 1:9–1:17 = `<stdio.h>` | charwise | new-core: bracket pairs |
| [ ] | `aB` | "a Block" from `[{` to `]}` (with brackets) | `vaB` from 8:10: 7:15–9:4 = `{⏎        return x * 2;⏎    }` | charwise | new-core: bracket pairs |
| [ ] | `aW` | "a WORD" (with white space) | `vaW` from 15:9: 15:8–15:13 = `value ` | charwise | new-core |
| [ ] | `a[` | "a []" from '[' to the matching ']' | `va[` from 24:37: 24:35–24:39 = `[idx]` | charwise | new-core: bracket pairs |
| [ ] | `a]` | same as a[ | `va]` from 24:37: 24:35–24:39 = `[idx]` | charwise | new-core: bracket pairs |
| [ ] | `` a` `` | string in backticks | `` va` `` from 24:61: 24:57–24:63 = ``  `tick` `` | charwise | new-core: quotes |
| [ ] | `ab` | "a block" from "[(" to "])" (with braces) | `vab` from 15:23: 15:22–15:24 = `(3)` | charwise | new-core: bracket pairs |
| [ ] | `ap` | "a paragraph" (with white space) | `vap` from 23:20: 23:20–26:0 = `` This is prose. It has sentences! Does it work? Yes it does.⏎Another line, foo.bar(baz) with arr[idx] and 'single' and `tick`.⏎<p>Some <b>bold</b> text.</p>⏎⏎ `` | linewise | new-core: paragraphs |
| [ ] | `as` | "a sentence" (with white space) | `vas` from 23:20: 23:15–23:32 = `It has sentences! ` | charwise | new-core: sentences |
| [ ] | `at` | "a tag block" (with white space) | `vat` from 25:10: 25:8–25:18 = `<b>bold</b>` | charwise | new-core: tag blocks |
| [ ] | `aw` | "a word" (with white space) | `vaw` from 15:9: 15:8–15:13 = `value ` | charwise | new-core |
| [ ] | `a{` | same as aB | `va{` from 8:10: 7:15–9:4 = `{⏎        return x * 2;⏎    }` | charwise | new-core: bracket pairs |
| [ ] | `a}` | same as aB | `va}` from 8:10: 7:15–9:4 = `{⏎        return x * 2;⏎    }` | charwise | new-core: bracket pairs |
| [ ] | `i"` | double quoted string without the quotes | `vi"` from 16:15: 16:12–16:21 = `value=%d\n` | charwise | new-core: quotes |
| [ ] | `i'` | single quoted string without the quotes | `vi'` from 24:48: 24:46–24:51 = `single` | charwise | new-core: quotes |
| [ ] | `i(` | same as ib | `vi(` from 15:23: 15:23–15:23 = `3` | charwise | new-core: bracket pairs |
| [ ] | `i)` | same as ib | `vi)` from 15:23: 15:23–15:23 = `3` | charwise | new-core: bracket pairs |
| [ ] | `i<` | "inner <>" from '<' to the matching '>' | `vi<` from 1:12: 1:10–1:16 = `stdio.h` | charwise | new-core: bracket pairs |
| [ ] | `i>` | same as i< | `vi>` from 1:12: 1:10–1:16 = `stdio.h` | charwise | new-core: bracket pairs |
| [ ] | `iB` | "inner Block" from `[{` and `]}` | `viB` from 8:10: 8:0–8:21 = `        return x * 2;⏎` | linewise | new-core: bracket pairs |
| [ ] | `iW` | "inner WORD" | `viW` from 15:9: 15:8–15:12 = `value` | charwise | new-core |
| [ ] | `i[` | "inner []" from '[' to the matching ']' | `vi[` from 24:37: 24:36–24:38 = `idx` | charwise | new-core: bracket pairs |
| [ ] | `i]` | same as i[ | `vi]` from 24:37: 24:36–24:38 = `idx` | charwise | new-core: bracket pairs |
| [ ] | `` i` `` | string in backticks without the backticks | `` vi` `` from 24:61: 24:59–24:62 = `tick` | charwise | new-core: quotes |
| [ ] | `ib` | "inner block" from "[(" to "])" | `vib` from 15:23: 15:23–15:23 = `3` | charwise | new-core: bracket pairs |
| [ ] | `ip` | "inner paragraph" | `vip` from 23:20: 23:20–25:0 = `` This is prose. It has sentences! Does it work? Yes it does.⏎Another line, foo.bar(baz) with arr[idx] and 'single' and `tick`.⏎<p>Some <b>bold</b> text.</p>⏎ `` | linewise | new-core: paragraphs |
| [ ] | `is` | "inner sentence" | `vis` from 23:20: 23:15–23:31 = `It has sentences!` | charwise | new-core: sentences |
| [ ] | `it` | "inner tag block" | `vit` from 25:10: 25:11–25:14 = `bold` | charwise | new-core: tag blocks |
| [ ] | `iw` | "inner word" | `viw` from 15:9: 15:8–15:12 = `value` | charwise | new-core |
| [ ] | `i{` | same as iB | `vi{` from 8:10: 8:0–8:21 = `        return x * 2;⏎` | linewise | new-core: bracket pairs |
| [ ] | `i}` | same as iB | `vi}` from 8:10: 8:0–8:21 = `        return x * 2;⏎` | linewise | new-core: bracket pairs |

## Operators

| | Keys | Mode | Action |
|---|---|---|---|
| [ ] | `!{motion}{filter}` | normal | filter Nmove text through the {filter} command |
| [ ] | `<{motion}` | normal | shift Nmove lines one 'shiftwidth' leftwards |
| [ ] | `={motion}` | normal | filter Nmove lines through "indent" |
| [ ] | `>{motion}` | normal | shift Nmove lines one 'shiftwidth' rightwards |
| [ ] | `["x]c{motion}` | normal | delete Nmove text [into register x] and start insert |
| [ ] | `["x]d{motion}` | normal | delete Nmove text [into register x] |
| [ ] | `["x]y{motion}` | normal | yank Nmove text [into register x] |
| [ ] | `~{motion}` | normal | 'tildeop' on: switch case of Nmove text |
| [ ] | `g?` | g | Rot13 encoding operator |
| [ ] | `gU{motion}` | g | make Nmove text uppercase |
| [ ] | `gq{motion}` | g | format Nmove text |
| [ ] | `gu{motion}` | g | make Nmove text lowercase |
| [ ] | `gw{motion}` | g | format Nmove text and keep cursor |
| [ ] | `g@{motion}` | g | call 'operatorfunc' |
| [ ] | `g~{motion}` | g | swap case for Nmove text |
| [ ] | `zf{motion}` | z | create a fold for Nmove text |
| [ ] | `v` | op-pending | force operator to work charwise |
| [ ] | `V` | op-pending | force operator to work linewise |
| [ ] | `CTRL-V` | op-pending | force operator to work blockwise |

## Edge cases the probe pins down

| Probe | Keys | Start → end | Result | Rule |
|---|---|---|---|---|
| `h-at-col0` | `h` | 15:0→stays | `dh` aborts | `h` does not cross lines (`whichwrap=b,s`); as an operator target it fails. |
| `<BS>-at-col0` | `<BS>` | 15:0→14:0 | `d<BS>` takes `⏎` (charwise) | `<BS>` crosses to the previous line; `d<BS>` deletes the line break. |
| `CTRL-H-at-col0` | `<C-H>` | 15:0→14:0 | `d<C-H>` takes `⏎` (charwise) | `CTRL-H` wraps like `<BS>`. |
| `<Left>-at-col0` | `<Left>` | 15:0→stays | `d<Left>` aborts | `<Left>` does not wrap (`whichwrap` lacks `<`). |
| `<Right>-at-eol` | `<Right>` | 15:39→stays | `d<Right>` takes `/` (charwise) | `<Right>` stops at the last char like `l`. |
| `l-at-eol` | `l` | 15:39→stays | `dl` takes `/` (charwise) | `l` cannot move onto the EOL cell, but `dl` still deletes the last char. |
| `<Space>-at-eol` | `<Space>` | 15:39→16:0 | `d<Space>` takes `/` (charwise) | `<Space>` crosses to the next line. |
| `$-then-j` | `$j` | 15:8→16:31 | — | After `$`, vertical motions stick to end of line (`curswant` = MAXCOL). |
| `$-then-jj` | `$jj` | 14:0→16:31 | — | Sticky EOL survives a shorter/longer line in between. |
| `j-over-short` | `jjj` | 15:30→18:30 | — | Sticky column is restored after passing shorter lines. |
| `w-over-blank` | `w` | 21:0→22:0 | `dw` takes `}` (charwise) | `w` stops on an empty line (an empty line is a word); `dw` from `}` deletes only `}`. |
| `b-over-blank` | `b` | 23:0→22:0 | `db` takes `⏎` (linewise) | `b` stops on an empty line (`db` here is linewise by rule 2). |
| `e-over-blank` | `e` | 21:0→23:3 | `de` takes `}⏎⏎This` (charwise) | `e` does **not** stop on empty lines. |
| `w-at-eof` | `w` | 50:22→50:24 | `dw` takes `eta` (charwise) | `w` on the last word of the buffer goes to its last char; `dw` deletes through it. |
| `e-on-last-char` | `e` | 50:24→stays | `de` takes `a` (charwise) | `e` on the last char of the buffer fails, `de` still deletes that char. |
| `j-last-line` | `j` | 50:3→stays | `dj` aborts | `j` on the last line fails; as an operator target it aborts the operator. |
| `k-first-line` | `k` | 1:3→stays | `dk` aborts | `k` on the first line fails. |
| `3w-over-lines` | `3w` | 20:20→20:31 | — | Count repeats the motion. |
| `t-twice` | `tete` | 15:8→15:11 | — | `tx` repeated does not advance (keydo `find_till_char` does). |
| `t-then-;` | `te;` | 15:8→15:16 | — | `;` after `t` jumps past the adjacent match (`cpoptions` lacks `;`). |
| `T-then-,` | `te,` | 15:19→15:18 | — | `,` reverses the last find. |
| `%-scan` | `%` | 15:8→15:24 | `d%` takes `value = helper(3)` (charwise) | `%` off a bracket scans forward on the line for one. |
| `%-on-comment` | `%` | 15:27→15:39 | — | `%` on `/*` jumps to the end of the comment. |
| `%-on-#if` | `%` | 17:0→19:0 | — | `%` on `#if` jumps to the matching `#else`/`#endif`. |
| `G-then-sol` | `G` | 15:8→50:0 | `dG` takes `    int value = helper(3); /* call it */` (linewise) | With `startofline` (Vim default) `G` lands on the first non-blank; nvim keeps the column. |
| `gg-then-sol` | `gg` | 15:8→1:0 | `dgg` takes `#include <stdio.h>⏎⏎/* A block comment⏎ ` (linewise) | Same for `gg`. |
| `3H` | `3H` | 30:4→22:0 | — | `H` with a count: Nth line from the top. |
| `3L` | `3L` | 25:4→39:4 | — | `L` with a count: Nth line from the bottom. |
| `H-scrolloff` | `H` | 30:4→25:4 | — | `H` is clamped by `scrolloff` (Vim default 5, nvim default 0). |
| `L-scrolloff` | `L` | 25:4→36:4 | — | `L` is clamped by `scrolloff`. |
| `CTRL-D-count` | `5<C-D>` | 5:4→10:4 | — | `5 CTRL-D` scrolls 5 lines… |
| `CTRL-D-then` | `5<C-D><C-D>` | 5:4→15:4 | — | …and sets `scroll`, so the next bare `CTRL-D` also scrolls 5. |
| `bar-tab` | `9\|` | 1:0→1:1 | — | On `<Tab>x = 1`, `9\|` lands on `x` (char 1): `\|` counts screen columns and the tab is 8 wide. |
| `w-from-(` | `w` | 15:22→15:23 | `dw` takes `(` (charwise) | `w` from punctuation: punctuation runs are words. |
| `W-from-(` | `W` | 15:22→15:27 | `dW` takes `(3); ` (charwise) | `W` treats everything non-blank as one WORD. |
| `e-from-(` | `e` | 15:22→15:23 | `de` takes `(3` (charwise) | `e` from `(`. |
| `E-from-(` | `E` | 15:22→15:25 | `dE` takes `(3);` (charwise) | `E` from `(`. |
| `iw-on-space` | `viw` | 15:13→stays | selects 15:13–15:13; `diw` takes ` ` (charwise) | `iw` on whitespace selects the whitespace run. |
| `aw-on-space` | `vaw` | 15:13→15:14 | selects 15:13–15:14; `daw` takes ` =` (charwise) | `aw` on whitespace selects the whitespace plus the next word. |
| `aw-last-word` | `vaw` | 16:28→16:29 | selects 16:24–16:29; `daw` takes ` value` (charwise) | `aw` with no trailing space takes the *leading* space. |
| `ip-on-blank` | `vip` | 22:0→stays | selects 22:0–22:0; `dip` takes `⏎` (linewise) | `ip` on a blank line selects the blank-line run. |
| `ap-on-blank` | `vap` | 22:0→25:0 | selects 22:0–25:0; `dap` takes `⏎This is prose. It has sentences! Does i` (linewise) | `ap` on a blank line selects the blanks plus the following paragraph. |
| `i{-multiline` | `vi{` | 10:6→10:14 | selects 7:0–10:14; `di{` takes `    if (x > 0) {⏎        return x * 2;⏎ ` (linewise) | `i{` spanning lines selects whole inner lines; `d` makes it linewise. |
| `a"-before-quote` | `va"` | 16:6→16:22 | selects 16:11–16:22; `da"` takes `"value=%d\n"` (charwise) | `a"` before the first quote on the line searches forward for the pair. |
| `at-outer` | `vat` | 25:4→25:28 | selects 25:0–25:28; `dat` takes `<p>Some <b>bold</b> text.</p>` (charwise) | `at` picks the innermost tag containing the cursor. |
| `it-outer` | `vit` | 25:4→25:24 | selects 25:3–25:24; `dit` takes `Some <b>bold</b> text.` (charwise) | `it` likewise. |
| `2aw` | `v2aw` | 15:9→15:15 | selects 15:8–15:15; `d2aw` takes `value = ` (charwise) | Counted text object. |
| `2i(` | `v2i(` | 15:23→stays | selects 15:23–15:23; `d2i(` aborts | `2i(` with only one enclosing pair fails. |
| `dj-linewise` | `j` | 15:8→16:8 | `dj` takes `    int value = helper(3); /* call it */` (linewise) | `dj` is linewise. |
| `dvj-charwise` | `vj` | 15:8→16:8 | `dvj` takes `value = helper(3); /* call it */⏎    pri` (charwise) | `dvj`: `v` forces charwise (`o_v`). |
| `dVw-linewise` | `Vw` | 15:8→15:14 | `dVw` takes `    int value = helper(3); /* call it */` (linewise) | `dVw`: `V` forces linewise (`o_V`). |
| `dve-exclusive` | `ve` | 15:8→15:12 | `dve` takes `valu` (charwise) | `dve`: `v` on an inclusive motion makes it exclusive. |
| `d}-inclusive-rule` | `}` | 23:20→26:0 | `d}` takes `s sentences! Does it work? Yes it does.⏎` (charwise) | `d}`: exclusive motion ending in column 0 → end moves to end of previous line, inclusive (`:h exclusive-linewise` rule 1). |
| `d]]-linewise-rule` | `]]` | 8:4→14:0 | `d]]` takes `        return x * 2;⏎    }⏎    return -` (linewise) | `d]]` from before the first non-blank: exclusive → linewise (rule 2). |
| `d-special` | `/^    }/e<CR>` | 8:8→9:4 | `d/^    }/e<CR>` takes `        return x * 2;⏎    }⏎` (linewise) | `d/^    }/e` from the first non-blank to the last char of a later line: charwise becomes linewise (`:h d-special`). |
| `d-special-forced-charwise` | `v/^    }/e<CR>` | 8:8→9:4 | `dv/^    }/e<CR>` takes `return x * 2;⏎    ` (charwise) | `dv/…/e`: `v` forces charwise and also flips the inclusive `/e` to exclusive (`o_v`), so the `}` survives. |
| `cw-is-ce` | `w` | 15:9→15:14 | `cw` takes `alue` (charwise) | `cw` inside a word acts like `ce` (`:h cw`, nvim `cpo-_`). |
| `cw-on-space` | `w` | 15:13→15:14 | `cw` takes ` ` (charwise) | `cw` on a blank changes just the blank run. |
| `dw-at-line-end` | `w` | 15:38→16:4 | `dw` takes `*/` (charwise) | `dw` on the last word of a line stops at end of line (does not join). |
| `yw-at-line-end` | `w` | 15:38→16:4 | `yw` takes `*/` (charwise) | `yw` likewise. |
| `dw-last-word-count` | `2w` | 15:35→16:4 | `d2w` takes `it */` (charwise) | `d2w` whose last word ends a line also stops at end of line. |

## Full inventory

Every in-scope row of `:h index` (nvim 0.12.1), in index order. The category drives triage; the
motion, scroll and object rows above carry the detail.

### Normal mode (`normal-index`) — 216 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| — | `CTRL-@` |  | not used / reserved | not used |
| `CTRL-A` | `CTRL-A` | 2 | edit | add N to number at/after cursor |
| `CTRL-B` | `CTRL-B` | 1 | scroll / page | scroll N screens Backwards |
| `CTRL-C` | `CTRL-C` |  | files / tags / buffers / misc | interrupt current (search) command |
| `CTRL-D` | `CTRL-D` |  | scroll / page | scroll Down N lines (default: half a screen) |
| `CTRL-E` | `CTRL-E` |  | scroll / page | scroll N lines upwards (N lines Extra) |
| `CTRL-F` | `CTRL-F` | 1 | scroll / page | scroll N screens Forward |
| `CTRL-G` | `CTRL-G` |  | files / tags / buffers / misc | display current file name and position |
| `<BS>` | `<BS>` | 1 | motion | same as "h" |
| `CTRL-H` | `CTRL-H` | 1 | motion | same as "h" |
| `<Tab>` | `<Tab>` | 1 | navigation (not an operator target) | go to N newer entry in jump list |
| `CTRL-I` | `CTRL-I` | 1 | navigation (not an operator target) | same as <Tab> |
| `<NL>` | `<NL>` | 1 | motion | same as "j" |
| `<S-NL>` | `<S-NL>` | 1 | scroll / page | same as CTRL-F |
| `CTRL-J` | `CTRL-J` | 1 | motion | same as "j" |
| — | `CTRL-K` |  | not used / reserved | not used |
| `CTRL-L` | `CTRL-L` |  | files / tags / buffers / misc | redraw screen |
| `<CR>` | `<CR>` | 1 | motion | cursor to the first CHAR N lines lower |
| `<S-CR>` | `<S-CR>` | 1 | scroll / page | same as CTRL-F |
| `CTRL-M` | `CTRL-M` | 1 | motion | same as <CR> |
| `CTRL-N` | `CTRL-N` | 1 | motion | same as "j" |
| `CTRL-O` | `CTRL-O` | 1 | navigation (not an operator target) | go to N older entry in jump list |
| `CTRL-P` | `CTRL-P` | 1 | motion | same as "k" |
| — | `CTRL-Q` |  | not used / reserved | not used, or used for terminal control flow |
| `CTRL-R` | `CTRL-R` | 2 | undo / redo / repeat | redo changes which were undone with 'u' |
| — | `CTRL-S` |  | not used / reserved | not used, or used for terminal control flow |
| `CTRL-T` | `CTRL-T` |  | files / tags / buffers / misc | jump to N older Tag in tag list |
| `CTRL-U` | `CTRL-U` |  | scroll / page | scroll N lines Upwards (default: half a screen) |
| `CTRL-V` | `CTRL-V` |  | mode change | start blockwise Visual mode |
| `CTRL-W` | `CTRL-W {char}` |  | prefix | window commands, see \|CTRL-W\| |
| `CTRL-X` | `CTRL-X` | 2 | edit | subtract N from number at/after cursor |
| `CTRL-Y` | `CTRL-Y` |  | scroll / page | scroll N lines downwards |
| `CTRL-Z` | `CTRL-Z` |  | files / tags / buffers / misc | suspend program (or start new shell) |
| — | `CTRL-[ <Esc>` |  | not used / reserved | not used |
| `CTRL-\_CTRL-N` | `CTRL-\ CTRL-N` |  | mode change | go to Normal mode (no-op) |
| `CTRL-\_CTRL-G` | `CTRL-\ CTRL-G` |  | mode change | go to Normal mode (no-op) |
| — | `CTRL-\ a - z` |  | not used / reserved | reserved for extensions |
| — | `CTRL-\ others` |  | not used / reserved | not used |
| `CTRL-]` | `CTRL-]` |  | files / tags / buffers / misc | :ta to ident under cursor |
| `CTRL-^` | `CTRL-^` |  | files / tags / buffers / misc | edit Nth alternate file (equivalent to ":e #N") |
| `CTRL-<Tab>` | `CTRL-<Tab>` |  | files / tags / buffers / misc | same as `g<Tab>` : go to last accessed tab page |
| — | `CTRL-_` |  | not used / reserved | not used |
| `<Space>` | `<Space>` | 1 | motion | same as "l" |
| `!` | `!{motion}{filter}` | 2 | operator | filter Nmove text through the {filter} command |
| `!!` | `!!{filter}` | 2 | edit | filter N lines through the {filter} command |
| `quote` | `"{register}` |  | marks / registers / macros | use {register} for next delete, yank or put ({.%#:} only work with put) |
| `#` | `#` | 1 | motion | search backward for the Nth occurrence of the ident under the cursor |
| `$` | `$` | 1 | motion | cursor to the end of Nth next line |
| `%` | `%` | 1 | motion | find the next (curly/square) bracket on this line and go to its match, or go to matching comment bracket, or go to matching preprocessor directive. |
| `N%` | `{count}%` | 1 | motion | go to N percentage in the file |
| `&` | `&` | 2 | edit | repeat last :s |
| `'` | `'{a-zA-Z0-9}` | 1 | motion | cursor to the first CHAR on the line with mark {a-zA-Z0-9} |
| `''` | `''` | 1 | motion | cursor to the first CHAR of the line where the cursor was before the latest jump. |
| `'(` | `'(` | 1 | motion | cursor to the first CHAR on the line of the start of the current sentence |
| `')` | `')` | 1 | motion | cursor to the first CHAR on the line of the end of the current sentence |
| `'<` | `'<` | 1 | motion | cursor to the first CHAR of the line where highlighted area starts/started in the current buffer. |
| `'>` | `'>` | 1 | motion | cursor to the first CHAR of the line where highlighted area ends/ended in the current buffer. |
| `'[` | `'[` | 1 | motion | cursor to the first CHAR on the line of the start of last operated text or start of put text |
| `']` | `']` | 1 | motion | cursor to the first CHAR on the line of the end of last operated text or end of put text |
| `'{` | `'{` | 1 | motion | cursor to the first CHAR on the line of the start of the current paragraph |
| `'}` | `'}` | 1 | motion | cursor to the first CHAR on the line of the end of the current paragraph |
| `(` | `(` | 1 | motion | cursor N sentences backward |
| `)` | `)` | 1 | motion | cursor N sentences forward |
| `star` | `*` | 1 | motion | search forward for the Nth occurrence of the ident under the cursor |
| `+` | `+` | 1 | motion | same as <CR> |
| `<S-Plus>` | `<S-+>` | 1 | scroll / page | same as CTRL-F |
| `,` | `,` | 1 | motion | repeat latest f, t, F or T in opposite direction N times |
| `-` | `-` | 1 | motion | cursor to the first CHAR N lines higher |
| `<S-Minus>` | `<S-->` | 1 | scroll / page | same as CTRL-B |
| `.` | `.` | 2 | undo / redo / repeat | repeat last change with count replaced with N |
| `/` | `/{pattern}<CR>` | 1 | motion | search forward for the Nth occurrence of {pattern} |
| `/<CR>` | `/<CR>` | 1 | motion | search forward for {pattern} of last search |
| `0` | `0` | 1 | motion | cursor to the first char of the line |
| `count` | `1` |  | count | prepend to command to give a count |
| `count` | `2` |  | count | " |
| `count` | `3` |  | count | " |
| `count` | `4` |  | count | " |
| `count` | `5` |  | count | " |
| `count` | `6` |  | count | " |
| `count` | `7` |  | count | " |
| `count` | `8` |  | count | " |
| `count` | `9` |  | count | " |
| `:` | `:` | 1 | motion | start entering an Ex command |
| `N:` | `{count}:` |  | mode change | start entering an Ex command with range from current line to N-1 lines down |
| `;` | `;` | 1 | motion | repeat latest f, t, F or T N times |
| `<` | `<{motion}` | 2 | operator | shift Nmove lines one 'shiftwidth' leftwards |
| `<<` | `<<` | 2 | edit | shift N lines one 'shiftwidth' leftwards |
| `=` | `={motion}` | 2 | operator | filter Nmove lines through "indent" |
| `==` | `==` | 2 | edit | filter N lines through "indent" |
| `>` | `>{motion}` | 2 | operator | shift Nmove lines one 'shiftwidth' rightwards |
| `>>` | `>>` | 2 | edit | shift N lines one 'shiftwidth' rightwards |
| `?` | `?{pattern}<CR>` | 1 | motion | search backward for the Nth previous occurrence of {pattern} |
| `?<CR>` | `?<CR>` | 1 | motion | search backward for {pattern} of last search |
| `@` | `@{a-z}` | 2 | marks / registers / macros | execute the contents of register {a-z} N times |
| `@:` | `@:` |  | marks / registers / macros | repeat the previous ":" command N times |
| `@@` | `@@` | 2 | marks / registers / macros | repeat the previous @{a-z} N times |
| `A` | `A` | 2 | mode change | append text after the end of the line N times |
| `B` | `B` | 1 | motion | cursor N WORDS backward |
| `C` | `["x]C` | 2 | edit | change from the cursor position to the end of the line, and N-1 more lines [into register x]; synonym for "c$" |
| `D` | `["x]D` | 2 | edit | delete the characters under the cursor until the end of the line and N-1 more lines [into register x]; synonym for "d$" |
| `E` | `E` | 1 | motion | cursor forward to the end of WORD N |
| `F` | `F{char}` | 1 | motion | cursor to the Nth occurrence of {char} to the left |
| `G` | `G` | 1 | motion | cursor to line N, default last line |
| `H` | `H` | 1 | motion | cursor to line N from top of screen |
| `I` | `I` | 2 | mode change | insert text before the first CHAR on the line N times |
| `J` | `J` | 2 | edit | Join N lines; default is 2 |
| `K` | `K` |  | files / tags / buffers / misc | lookup Keyword under the cursor with 'keywordprg' |
| `L` | `L` | 1 | motion | cursor to line N from bottom of screen |
| `M` | `M` | 1 | motion | cursor to middle line of screen |
| `N` | `N` | 1 | motion | repeat the latest '/' or '?' N times in opposite direction |
| `O` | `O` | 2 | mode change | begin a new line above the cursor and insert text, repeat N times |
| `P` | `["x]P` | 2 | edit | put the text [from register x] before the cursor N times |
| `R` | `R` | 2 | mode change | enter replace mode: overtype existing characters, repeat the entered text N-1 times |
| `S` | `["x]S` | 2 | edit | delete N lines [into register x] and start insert; synonym for "cc". |
| `T` | `T{char}` | 1 | motion | cursor till after Nth occurrence of {char} to the left |
| `U` | `U` | 2 | undo / redo / repeat | undo all latest changes on one line |
| `V` | `V` |  | mode change | start linewise Visual mode |
| `W` | `W` | 1 | motion | cursor N WORDS forward |
| `X` | `["x]X` | 2 | edit | delete N characters before the cursor [into register x] |
| `Y` | `["x]Y` |  | edit | yank N lines [into register x]; synonym for "yy" Note: Mapped to "y$" by default. \|default-mappings\| |
| `ZZ` | `ZZ` |  | files / tags / buffers / misc | write if buffer changed and close window |
| `ZQ` | `ZQ` |  | files / tags / buffers / misc | close window without writing |
| `[` | `[{char}` |  | prefix | square bracket command (see \|[\| below) |
| — | `\` |  | not used / reserved | not used |
| `]` | `]{char}` |  | prefix | square bracket command (see \|]\| below) |
| `^` | `^` | 1 | motion | cursor to the first CHAR of the line |
| `_` | `_` | 1 | motion | cursor to the first CHAR N - 1 lines lower |
| `` ` `` | `` `{a-zA-Z0-9} `` | 1 | motion | cursor to the mark {a-zA-Z0-9} |
| `` `( `` | `` `( `` | 1 | motion | cursor to the start of the current sentence |
| `` `) `` | `` `) `` | 1 | motion | cursor to the end of the current sentence |
| `` `< `` | `` `< `` | 1 | motion | cursor to the start of the highlighted area |
| `` `> `` | `` `> `` | 1 | motion | cursor to the end of the highlighted area |
| `` `[ `` | `` `[ `` | 1 | motion | cursor to the start of last operated text or start of putted text |
| `` `] `` | `` `] `` | 1 | motion | cursor to the end of last operated text or end of putted text |
| `` `` `` | `` `` `` | 1 | motion | cursor to the position before latest jump |
| `` `{ `` | `` `{ `` | 1 | motion | cursor to the start of the current paragraph |
| `` `} `` | `` `} `` | 1 | motion | cursor to the end of the current paragraph |
| `a` | `a` | 2 | mode change | append text after the cursor N times |
| `b` | `b` | 1 | motion | cursor N words backward |
| `c` | `["x]c{motion}` | 2 | operator | delete Nmove text [into register x] and start insert |
| `cc` | `["x]cc` | 2 | edit | delete N lines [into register x] and start insert |
| `d` | `["x]d{motion}` | 2 | operator | delete Nmove text [into register x] |
| `dd` | `["x]dd` | 2 | edit | delete N lines [into register x] |
| `do` | `do` | 2 | edit | same as ":diffget" |
| `dp` | `dp` | 2 | edit | same as ":diffput" |
| `e` | `e` | 1 | motion | cursor forward to the end of word N |
| `f` | `f{char}` | 1 | motion | cursor to Nth occurrence of {char} to the right |
| `g` | `g{char}` |  | prefix | extended commands, see \|g\| below |
| `h` | `h` | 1 | motion | cursor N chars to the left |
| `i` | `i` | 2 | mode change | insert text before the cursor N times |
| `j` | `j` | 1 | motion | cursor N lines downward |
| `k` | `k` | 1 | motion | cursor N lines upward |
| `l` | `l` | 1 | motion | cursor N chars to the right |
| `m` | `m{A-Za-z}` |  | marks / registers / macros | set mark {A-Za-z} at cursor position |
| `n` | `n` | 1 | motion | repeat the latest '/' or '?' N times |
| `o` | `o` | 2 | mode change | begin a new line below the cursor and insert text, repeat N times |
| `p` | `["x]p` | 2 | edit | put the text [from register x] after the cursor N times |
| `q` | `q{0-9a-zA-Z"}` |  | marks / registers / macros | record typed characters into named register {0-9a-zA-Z"} (uppercase to append) |
| `q` | `q` |  | marks / registers / macros | (while recording) stops recording |
| `Q` | `Q` | 2 | marks / registers / macros | replay last recorded register |
| `q:` | `q:` |  | mode change | edit : command-line in command-line window |
| `q/` | `q/` |  | mode change | edit / command-line in command-line window |
| `q?` | `q?` |  | mode change | edit ? command-line in command-line window |
| `r` | `r{char}` | 2 | edit | replace N chars with {char} |
| `s` | `["x]s` | 2 | edit | (substitute) delete N characters [into register x] and start insert |
| `t` | `t{char}` | 1 | motion | cursor till before Nth occurrence of {char} to the right |
| `u` | `u` | 2 | undo / redo / repeat | undo changes |
| `v` | `v` |  | mode change | start charwise Visual mode |
| `w` | `w` | 1 | motion | cursor N words forward |
| `x` | `["x]x` | 2 | edit | delete N characters under and after the cursor [into register x] |
| `y` | `["x]y{motion}` |  | operator | yank Nmove text [into register x] |
| `yy` | `["x]yy` |  | edit | yank N lines [into register x] |
| `z` | `z{char}` |  | prefix | commands starting with 'z', see \|z\| below |
| `{` | `{` | 1 | motion | cursor N paragraphs backward |
| `bar` | `\|` | 1 | motion | cursor to column N |
| `}` | `}` | 1 | motion | cursor N paragraphs forward |
| `~` | `~` | 2 | edit | 'tildeop' off: switch case of N characters under cursor and move the cursor N characters to the right |
| `~` | `~{motion}` |  | operator | 'tildeop' on: switch case of Nmove text |
| `<C-End>` | `<C-End>` | 1 | motion | same as "G" |
| `<C-Home>` | `<C-Home>` | 1 | motion | same as "gg" |
| `<C-Left>` | `<C-Left>` | 1 | motion | same as "b" |
| `<C-LeftMouse>` | `<C-LeftMouse>` |  | mouse | ":ta" to the keyword at the mouse click |
| `<C-Right>` | `<C-Right>` | 1 | motion | same as "w" |
| `<C-RightMouse>` | `<C-RightMouse>` |  | mouse | same as "CTRL-T" |
| `<C-Tab>` | `<C-Tab>` |  | files / tags / buffers / misc | same as "g<Tab>" |
| `<Del>` | `["x]<Del>` | 2 | edit | same as "x" |
| `N<Del>` | `{count}<Del>` |  | edit | remove the last digit from {count} |
| `<Down>` | `<Down>` | 1 | motion | same as "j" |
| `<End>` | `<End>` | 1 | motion | same as "$" |
| `<F1>` | `<F1>` |  | files / tags / buffers / misc | same as <Help> |
| `<Help>` | `<Help>` |  | files / tags / buffers / misc | open a help window |
| `<Home>` | `<Home>` | 1 | motion | same as "0" |
| `<Insert>` | `<Insert>` | 2 | mode change | same as "i" |
| `<Left>` | `<Left>` | 1 | motion | same as "h" |
| `<LeftMouse>` | `<LeftMouse>` | 1 | mouse | move cursor to the mouse click position |
| `<MiddleMouse>` | `<MiddleMouse>` | 2 | mouse | same as "gP" at the mouse click position |
| `<PageDown>` | `<PageDown>` |  | scroll / page | same as CTRL-F |
| `<PageUp>` | `<PageUp>` |  | scroll / page | same as CTRL-B |
| `<Right>` | `<Right>` | 1 | motion | same as "l" |
| `<RightMouse>` | `<RightMouse>` |  | mouse | start Visual mode, move cursor to the mouse click position |
| `<S-Down>` | `<S-Down>` | 1 | scroll / page | same as CTRL-F |
| `<S-Left>` | `<S-Left>` | 1 | motion | same as "b" |
| `<S-LeftMouse>` | `<S-LeftMouse>` |  | mouse | same as "*" at the mouse click position |
| `<S-Right>` | `<S-Right>` | 1 | motion | same as "w" |
| `<S-RightMouse>` | `<S-RightMouse>` |  | mouse | same as "#" at the mouse click position |
| `<S-Up>` | `<S-Up>` | 1 | scroll / page | same as CTRL-B |
| `<Undo>` | `<Undo>` | 2 | undo / redo / repeat | same as "u" |
| `<Up>` | `<Up>` | 1 | motion | same as "k" |
| `<ScrollWheelDown>` | `<ScrollWheelDown>` |  | mouse | move window three lines down |
| `<S-ScrollWheelDown>` | `<S-ScrollWheelDown>` |  | mouse | move window one page down |
| `<ScrollWheelUp>` | `<ScrollWheelUp>` |  | mouse | move window three lines up |
| `<S-ScrollWheelUp>` | `<S-ScrollWheelUp>` |  | mouse | move window one page up |
| `<ScrollWheelLeft>` | `<ScrollWheelLeft>` |  | mouse | move window six columns left |
| `<S-ScrollWheelLeft>` | `<S-ScrollWheelLeft>` |  | mouse | move window one page left |
| `<ScrollWheelRight>` | `<ScrollWheelRight>` |  | mouse | move window six columns right |
| `<S-ScrollWheelRight>` | `<S-ScrollWheelRight>` |  | mouse | move window one page right |

### `g` prefix — 67 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `g_CTRL-G` | `g CTRL-G` |  | files / tags / buffers / misc | show information about current cursor position |
| `g_CTRL-H` | `g CTRL-H` |  | mode change | start Select block mode |
| `g_CTRL-]` | `g CTRL-]` |  | files / tags / buffers / misc | \|:tjump\| to the tag under the cursor |
| `g#` | `g#` | 1 | motion | like "#", but without using "\<" and "\>" |
| `g$` | `g$` | 1 | motion | when 'wrap' off go to rightmost character of the current line that is on the screen; when 'wrap' on go to the rightmost character of the current screen line |
| `g&` | `g&` | 2 | edit | repeat last ":s" on all lines |
| `g'` | `g'{mark}` | 1 | motion | like \|'\| but without changing the jumplist |
| `` g` `` | `` g`{mark} `` | 1 | motion | like \|`\| but without changing the jumplist |
| `gstar` | `g*` | 1 | motion | like "*", but without using "\<" and "\>" |
| `g+` | `g+` |  | undo / redo / repeat | go to newer text state N times |
| `g,` | `g,` | 1 | navigation (not an operator target) | go to N newer position in change list |
| `g-` | `g-` |  | undo / redo / repeat | go to older text state N times |
| `g0` | `g0` | 1 | motion | when 'wrap' off go to leftmost character of the current line that is on the screen; when 'wrap' on go to the leftmost character of the current screen line |
| `g8` | `g8` |  | files / tags / buffers / misc | print hex value of bytes used in UTF-8 character under the cursor |
| `g;` | `g;` | 1 | navigation (not an operator target) | go to N older position in change list |
| `g<` | `g<` |  | files / tags / buffers / misc | display previous command output |
| `g?` | `g?` | 2 | operator | Rot13 encoding operator |
| `g?g?` | `g??` | 2 | edit | Rot13 encode current line |
| `g?g?` | `g?g?` | 2 | edit | Rot13 encode current line |
| `gD` | `gD` | 1 | motion | go to definition of word under the cursor in current file |
| `gE` | `gE` | 1 | motion | go backwards to the end of the previous WORD |
| `gH` | `gH` |  | mode change | start Select line mode |
| `gI` | `gI` | 2 | mode change | like "I", but always start in column 1 |
| `gJ` | `gJ` | 2 | edit | join lines without inserting space |
| `gN` | `gN` | 1,2 | motion | find the previous match with the last used search pattern and Visually select it |
| `gP` | `["x]gP` | 2 | edit | put the text [from register x] before the cursor N times, leave the cursor after it |
| `gQ` | `gQ` |  | files / tags / buffers / misc | switch to "Ex" mode with Vim editing |
| `gR` | `gR` | 2 | mode change | enter Virtual Replace mode |
| `gT` | `gT` |  | files / tags / buffers / misc | go to the previous tab page |
| `gU` | `gU{motion}` | 2 | operator | make Nmove text uppercase |
| `gV` | `gV` |  | mode change | don't reselect the previous Visual area when executing a mapping or menu in Select mode |
| `g]` | `g]` |  | files / tags / buffers / misc | :tselect on the tag under the cursor |
| `g^` | `g^` | 1 | motion | when 'wrap' off go to leftmost non-white character of the current line that is on the screen; when 'wrap' on go to the leftmost non-white character of the current screen line |
| `g_` | `g_` | 1 | motion | cursor to the last CHAR N - 1 lines lower |
| `ga` | `ga` |  | files / tags / buffers / misc | print ascii value of character under the cursor |
| `gd` | `gd` | 1 | motion | go to definition of word under the cursor in current function |
| `ge` | `ge` | 1 | motion | go backwards to the end of the previous word |
| `gf` | `gf` |  | files / tags / buffers / misc | start editing the file whose name is under the cursor |
| `gF` | `gF` |  | files / tags / buffers / misc | start editing the file whose name is under the cursor and jump to the line number following the filename. |
| `gg` | `gg` | 1 | motion | cursor to line N, default first line |
| `gh` | `gh` |  | mode change | start Select mode |
| `gi` | `gi` | 2 | mode change | like "i", but first move to the \|'^\| mark |
| `gj` | `gj` | 1 | motion | like "j", but when 'wrap' on go N screen lines down |
| `gk` | `gk` | 1 | motion | like "k", but when 'wrap' on go N screen lines up |
| `gm` | `gm` | 1 | motion | go to character at middle of the screenline |
| `gM` | `gM` | 1 | motion | go to character at middle of the text line |
| `gn` | `gn` | 1,2 | motion | find the next match with the last used search pattern and Visually select it |
| `go` | `go` | 1 | motion | cursor to byte N in the buffer |
| `gp` | `["x]gp` | 2 | edit | put the text [from register x] after the cursor N times, leave the cursor after it |
| `gq` | `gq{motion}` | 2 | operator | format Nmove text |
| `gr` | `gr{char}` | 2 | edit | virtual replace N chars with {char} |
| `gs` | `gs` |  | files / tags / buffers / misc | go to sleep for N seconds (default 1) |
| `gt` | `gt` |  | files / tags / buffers / misc | go to the next tab page |
| `gu` | `gu{motion}` | 2 | operator | make Nmove text lowercase |
| `gv` | `gv` |  | mode change | reselect the previous Visual area |
| `gw` | `gw{motion}` | 2 | operator | format Nmove text and keep cursor |
| `gx` | `gx` |  | files / tags / buffers / misc | execute application for filepath at cursor |
| `g@` | `g@{motion}` |  | operator | call 'operatorfunc' |
| `g~` | `g~{motion}` | 2 | operator | swap case for Nmove text |
| `g<Down>` | `g<Down>` | 1 | motion | same as "gj" |
| `g<End>` | `g<End>` | 1 | motion | same as "g$" but go to the rightmost non-blank character instead |
| `g<Home>` | `g<Home>` | 1 | motion | same as "g0" |
| `g<LeftMouse>` | `g<LeftMouse>` |  | mouse | same as <C-LeftMouse> |
| — | `g<MiddleMouse>` |  | mouse | same as <C-MiddleMouse> |
| `g<RightMouse>` | `g<RightMouse>` |  | mouse | same as <C-RightMouse> |
| `g<Tab>` | `g<Tab>` |  | files / tags / buffers / misc | go to last accessed tab page |
| `g<Up>` | `g<Up>` | 1 | motion | same as "gk" |

### `z` prefix — 52 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `z<CR>` | `z<CR>` |  | scroll / page | redraw, cursor line to top of window, cursor on first non-blank |
| `zN<CR>` | `z{height}<CR>` |  | scroll / page | redraw, make window {height} lines high |
| `z+` | `z+` |  | scroll / page | cursor on line N (default line below window), otherwise like "z<CR>" |
| `z-` | `z-` |  | scroll / page | redraw, cursor line at bottom of window, cursor on first non-blank |
| `z.` | `z.` |  | scroll / page | redraw, cursor line to center of window, cursor on first non-blank |
| `z=` | `z=` |  | spell | give spelling suggestions |
| `zA` | `zA` |  | fold | open a closed fold or close an open fold recursively |
| `zC` | `zC` |  | fold | close folds recursively |
| `zD` | `zD` |  | fold | delete folds recursively |
| `zE` | `zE` |  | fold | eliminate all folds |
| `zF` | `zF` |  | fold | create a fold for N lines |
| `zG` | `zG` |  | spell | temporarily mark word as correctly spelled |
| `zH` | `zH` |  | scroll / page | when 'wrap' off scroll half a screenwidth to the right |
| `zL` | `zL` |  | scroll / page | when 'wrap' off scroll half a screenwidth to the left |
| `zM` | `zM` |  | fold | set 'foldlevel' to zero |
| `zN` | `zN` |  | fold | set 'foldenable' |
| `zO` | `zO` |  | fold | open folds recursively |
| `zR` | `zR` |  | fold | set 'foldlevel' to the deepest fold |
| `zW` | `zW` |  | spell | temporarily mark word as incorrectly spelled |
| `zX` | `zX` |  | fold | re-apply 'foldlevel' |
| `z^` | `z^` |  | scroll / page | cursor on line N (default line above window), otherwise like "z-" |
| `za` | `za` |  | fold | open a closed fold, close an open fold |
| `zb` | `zb` |  | scroll / page | redraw, cursor line at bottom of window |
| `zc` | `zc` |  | fold | close a fold |
| `zd` | `zd` |  | fold | delete a fold |
| `ze` | `ze` |  | scroll / page | when 'wrap' off scroll horizontally to position the cursor at the end (right side) of the screen |
| `zf` | `zf{motion}` |  | fold | create a fold for Nmove text |
| `zg` | `zg` |  | spell | permanently mark word as correctly spelled |
| `zh` | `zh` |  | scroll / page | when 'wrap' off scroll screen N characters to the right |
| `zi` | `zi` |  | fold | toggle 'foldenable' |
| `zj` | `zj` | 1 | fold | move to the start of the next fold |
| `zk` | `zk` | 1 | fold | move to the end of the previous fold |
| `zl` | `zl` |  | scroll / page | when 'wrap' off scroll screen N characters to the left |
| `zm` | `zm` |  | fold | subtract one from 'foldlevel' |
| `zn` | `zn` |  | fold | reset 'foldenable' |
| `zo` | `zo` |  | fold | open fold |
| `zp` | `zp` |  | edit | paste in block-mode without trailing spaces |
| `zP` | `zP` |  | edit | paste in block-mode without trailing spaces |
| `zr` | `zr` |  | fold | add one to 'foldlevel' |
| `zs` | `zs` |  | scroll / page | when 'wrap' off scroll horizontally to position the cursor at the start (left side) of the screen |
| `zt` | `zt` |  | scroll / page | redraw, cursor line at top of window |
| `zuw` | `zuw` |  | spell | undo \|zw\| |
| `zug` | `zug` |  | spell | undo \|zg\| |
| `zuW` | `zuW` |  | spell | undo \|zW\| |
| `zuG` | `zuG` |  | spell | undo \|zG\| |
| `zv` | `zv` |  | fold | open enough folds to view the cursor line |
| `zw` | `zw` |  | spell | permanently mark word as incorrectly spelled |
| `zx` | `zx` |  | fold | re-apply 'foldlevel' and do "zv" |
| `zy` | `zy` |  | edit | yank without trailing spaces |
| `zz` | `zz` |  | scroll / page | redraw, cursor line at center of window |
| `z<Left>` | `z<Left>` |  | scroll / page | same as "zh" |
| `z<Right>` | `z<Right>` |  | scroll / page | same as "zl" |

### `[` / `]` prefix — 46 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `[_CTRL-D` | `[ CTRL-D` |  | include-file search | jump to first #define found in current and included files matching the word under the cursor, start searching at beginning of current file |
| `[_CTRL-I` | `[ CTRL-I` |  | include-file search | jump to first line in current and included files that contains the word under the cursor, start searching at beginning of current file |
| `[#` | `[#` | 1 | motion | cursor to N previous unmatched #if, #else or #ifdef |
| `['` | `['` | 1 | motion | cursor to previous lowercase mark, on first non-blank |
| `[(` | `[(` | 1 | motion | cursor N times back to unmatched '(' |
| `[star` | `[*` | 1 | motion | same as "[/" |
| `` [` `` | `` [` `` | 1 | motion | cursor to previous lowercase mark |
| `[/` | `[/` | 1 | motion | cursor to N previous start of a C comment |
| `[D` | `[D` |  | include-file search | list all defines found in current and included files matching the word under the cursor, start searching at beginning of current file |
| `[I` | `[I` |  | include-file search | list all lines found in current and included files that contain the word under the cursor, start searching at beginning of current file |
| `[P` | `[P` | 2 | edit | same as "[p" |
| `[[` | `[[` | 1 | motion | cursor N sections backward |
| `[]` | `[]` | 1 | motion | cursor N SECTIONS backward |
| `[c` | `[c` | 1 | diff | cursor N times backwards to start of change |
| `[d` | `[d` |  | include-file search | show first #define found in current and included files matching the word under the cursor, start searching at beginning of current file |
| `[f` | `[f` |  | files / tags / buffers / misc | same as "gf" |
| `[i` | `[i` |  | include-file search | show first line found in current and included files that contains the word under the cursor, start searching at beginning of current file |
| `[m` | `[m` | 1 | motion | cursor N times back to start of member function |
| `[p` | `[p` | 2 | edit | like "P", but adjust indent to current line |
| `[s` | `[s` | 1 | spell | move to the previous misspelled word |
| `[z` | `[z` | 1 | fold | move to start of open fold |
| `[{` | `[{` | 1 | motion | cursor N times back to unmatched '{' |
| `[<MiddleMouse>` | `[<MiddleMouse>` | 2 | mouse | same as "[p" |
| `]_CTRL-D` | `] CTRL-D` |  | include-file search | jump to first #define found in current and included files matching the word under the cursor, start searching at cursor position |
| `]_CTRL-I` | `] CTRL-I` |  | include-file search | jump to first line in current and included files that contains the word under the cursor, start searching at cursor position |
| `]#` | `]#` | 1 | motion | cursor to N next unmatched #endif or #else |
| `]'` | `]'` | 1 | motion | cursor to next lowercase mark, on first non-blank |
| `])` | `])` | 1 | motion | cursor N times forward to unmatched ')' |
| `]star` | `]*` | 1 | motion | same as "]/" |
| `` ]` `` | `` ]` `` | 1 | motion | cursor to next lowercase mark |
| `]/` | `]/` | 1 | motion | cursor to N next end of a C comment |
| `]D` | `]D` |  | include-file search | list all #defines found in current and included files matching the word under the cursor, start searching at cursor position |
| `]I` | `]I` |  | include-file search | list all lines found in current and included files that contain the word under the cursor, start searching at cursor position |
| `]P` | `]P` | 2 | edit | same as "[p" |
| `][` | `][` | 1 | motion | cursor N SECTIONS forward |
| `]]` | `]]` | 1 | motion | cursor N sections forward |
| `]c` | `]c` | 1 | diff | cursor N times forward to start of change |
| `]d` | `]d` |  | include-file search | show first #define found in current and included files matching the word under the cursor, start searching at cursor position |
| `]f` | `]f` |  | files / tags / buffers / misc | same as "gf" |
| `]i` | `]i` |  | include-file search | show first line found in current and included files that contains the word under the cursor, start searching at cursor position |
| `]m` | `]m` | 1 | motion | cursor N times forward to end of member function |
| `]p` | `]p` | 2 | edit | like "p", but adjust indent to current line |
| `]s` | `]s` | 1 | spell | move to next misspelled word |
| `]z` | `]z` | 1 | fold | move to end of open fold |
| `]}` | `]}` | 1 | motion | cursor N times forward to unmatched '}' |
| `]<MiddleMouse>` | `]<MiddleMouse>` | 2 | mouse | same as "]p" |

### Text objects (`objects`) — 36 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `v_aquote` | `a"` |  | text object | double quoted string |
| `v_a'` | `a'` |  | text object | single quoted string |
| `v_a(` | `a(` |  | text object | same as ab |
| `v_a)` | `a)` |  | text object | same as ab |
| `v_a<` | `a<` |  | text object | "a <>" from '<' to the matching '>' |
| `v_a>` | `a>` |  | text object | same as a< |
| `v_aB` | `aB` |  | text object | "a Block" from `[{` to `]}` (with brackets) |
| `v_aW` | `aW` |  | text object | "a WORD" (with white space) |
| `v_a[` | `a[` |  | text object | "a []" from '[' to the matching ']' |
| `v_a]` | `a]` |  | text object | same as a[ |
| `` v_a` `` | `` a` `` |  | text object | string in backticks |
| `v_ab` | `ab` |  | text object | "a block" from "[(" to "])" (with braces) |
| `v_ap` | `ap` |  | text object | "a paragraph" (with white space) |
| `v_as` | `as` |  | text object | "a sentence" (with white space) |
| `v_at` | `at` |  | text object | "a tag block" (with white space) |
| `v_aw` | `aw` |  | text object | "a word" (with white space) |
| `v_a{` | `a{` |  | text object | same as aB |
| `v_a}` | `a}` |  | text object | same as aB |
| `v_iquote` | `i"` |  | text object | double quoted string without the quotes |
| `v_i'` | `i'` |  | text object | single quoted string without the quotes |
| `v_i(` | `i(` |  | text object | same as ib |
| `v_i)` | `i)` |  | text object | same as ib |
| `v_i<` | `i<` |  | text object | "inner <>" from '<' to the matching '>' |
| `v_i>` | `i>` |  | text object | same as i< |
| `v_iB` | `iB` |  | text object | "inner Block" from `[{` and `]}` |
| `v_iW` | `iW` |  | text object | "inner WORD" |
| `v_i[` | `i[` |  | text object | "inner []" from '[' to the matching ']' |
| `v_i]` | `i]` |  | text object | same as i[ |
| `` v_i` `` | `` i` `` |  | text object | string in backticks without the backticks |
| `v_ib` | `ib` |  | text object | "inner block" from "[(" to "])" |
| `v_ip` | `ip` |  | text object | "inner paragraph" |
| `v_is` | `is` |  | text object | "inner sentence" |
| `v_it` | `it` |  | text object | "inner tag block" |
| `v_iw` | `iw` |  | text object | "inner word" |
| `v_i{` | `i{` |  | text object | same as iB |
| `v_i}` | `i}` |  | text object | same as iB |

### Operator-pending (`operator-pending-index`) — 3 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `o_v` | `v` |  | operator force | force operator to work charwise |
| `o_V` | `V` |  | operator force | force operator to work linewise |
| `o_CTRL-V` | `CTRL-V` |  | operator force | force operator to work blockwise |

### Visual mode (`visual-index`) — 83 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `v_CTRL-\_CTRL-N` | `CTRL-\ CTRL-N` |  | visual-mode control | stop Visual mode |
| `v_CTRL-\_CTRL-G` | `CTRL-\ CTRL-G` |  | visual-mode control | go to Normal mode |
| `v_CTRL-A` | `CTRL-A` | 2 | visual-mode edit | add N to number in highlighted text |
| `v_CTRL-C` | `CTRL-C` |  | visual-mode control | stop Visual mode |
| `v_CTRL-G` | `CTRL-G` |  | visual-mode control | toggle between Visual mode and Select mode |
| `v_<BS>` | `<BS>` | 2 | visual-mode control | Select mode: delete highlighted area |
| `v_CTRL-H` | `CTRL-H` | 2 | visual-mode control | same as <BS> |
| `v_CTRL-O` | `CTRL-O` |  | visual-mode control | switch from Select to Visual mode for one command |
| `v_CTRL-V` | `CTRL-V` |  | visual-mode control | make Visual mode blockwise or stop Visual mode |
| `v_CTRL-X` | `CTRL-X` | 2 | visual-mode edit | subtract N from number in highlighted text |
| `v_<Esc>` | `<Esc>` |  | visual-mode control | stop Visual mode |
| `v_CTRL-]` | `CTRL-]` |  | files / tags / buffers / misc | jump to highlighted tag |
| `v_!` | `!{filter}` | 2 | visual-mode edit | filter the highlighted lines through the external command {filter} |
| `v_:` | `:` |  | visual-mode control | start a command-line with the highlighted lines as a range |
| `v_<` | `<` | 2 | visual-mode edit | shift the highlighted lines one 'shiftwidth' left |
| `v_=` | `=` | 2 | visual-mode edit | filter the highlighted lines through the external program given with the 'equalprg' option |
| `v_>` | `>` | 2 | visual-mode edit | shift the highlighted lines one 'shiftwidth' right |
| `v_b_A` | `A` | 2 | visual-mode edit | block mode: append same text in all lines, after the highlighted area |
| `v_C` | `C` | 2 | visual-mode edit | delete the highlighted lines and start insert |
| `v_D` | `D` | 2 | visual-mode edit | delete the highlighted lines |
| `v_b_I` | `I` | 2 | visual-mode edit | block mode: insert same text in all lines, before the highlighted area |
| `v_J` | `J` | 2 | visual-mode edit | join the highlighted lines |
| `v_K` | `K` |  | files / tags / buffers / misc | run 'keywordprg' on the highlighted area |
| `v_O` | `O` |  | visual-mode control | move horizontally to other corner of area |
| `v_P` | `P` |  | visual-mode edit | replace highlighted area with register contents; registers are unchanged |
| `v_R` | `R` | 2 | visual-mode edit | delete the highlighted lines and start insert |
| `v_S` | `S` | 2 | visual-mode edit | delete the highlighted lines and start insert |
| `v_U` | `U` | 2 | visual-mode edit | make highlighted area uppercase |
| `v_V` | `V` |  | visual-mode control | make Visual mode linewise or stop Visual mode |
| `v_X` | `X` | 2 | visual-mode edit | delete the highlighted lines |
| `v_Y` | `Y` |  | visual-mode edit | yank the highlighted lines |
| `v_aquote` | `a"` |  | text object | extend highlighted area with a double quoted string |
| `v_a'` | `a'` |  | text object | extend highlighted area with a single quoted string |
| `v_a(` | `a(` |  | text object | same as ab |
| `v_a)` | `a)` |  | text object | same as ab |
| `v_a<` | `a<` |  | text object | extend highlighted area with a <> block |
| `v_a>` | `a>` |  | text object | same as a< |
| `v_aB` | `aB` |  | text object | extend highlighted area with a {} block |
| `v_aW` | `aW` |  | text object | extend highlighted area with "a WORD" |
| `v_a[` | `a[` |  | text object | extend highlighted area with a [] block |
| `v_a]` | `a]` |  | text object | same as a[ |
| `` v_a` `` | `` a` `` |  | text object | extend highlighted area with a backtick quoted string |
| `v_ab` | `ab` |  | text object | extend highlighted area with a () block |
| `v_ap` | `ap` |  | text object | extend highlighted area with a paragraph |
| `v_as` | `as` |  | text object | extend highlighted area with a sentence |
| `v_at` | `at` |  | text object | extend highlighted area with a tag block |
| `v_aw` | `aw` |  | text object | extend highlighted area with "a word" |
| `v_a{` | `a{` |  | text object | same as aB |
| `v_a}` | `a}` |  | text object | same as aB |
| `v_c` | `c` | 2 | visual-mode edit | delete highlighted area and start insert |
| `v_d` | `d` | 2 | visual-mode edit | delete highlighted area |
| `v_g_CTRL-A` | `g CTRL-A` | 2 | visual-mode edit | add N to number in highlighted text |
| `v_g_CTRL-X` | `g CTRL-X` | 2 | visual-mode edit | subtract N from number in highlighted text |
| `v_gJ` | `gJ` | 2 | visual-mode edit | join the highlighted lines without inserting spaces |
| `v_gq` | `gq` | 2 | visual-mode edit | format the highlighted lines |
| `v_gv` | `gv` |  | visual-mode control | exchange current and previous highlighted area |
| `v_iquote` | `i"` |  | text object | extend highlighted area with a double quoted string (without quotes) |
| `v_i'` | `i'` |  | text object | extend highlighted area with a single quoted string (without quotes) |
| `v_i(` | `i(` |  | text object | same as ib |
| `v_i)` | `i)` |  | text object | same as ib |
| `v_i<` | `i<` |  | text object | extend highlighted area with inner <> block |
| `v_i>` | `i>` |  | text object | same as i< |
| `v_iB` | `iB` |  | text object | extend highlighted area with inner {} block |
| `v_iW` | `iW` |  | text object | extend highlighted area with "inner WORD" |
| `v_i[` | `i[` |  | text object | extend highlighted area with inner [] block |
| `v_i]` | `i]` |  | text object | same as i[ |
| `` v_i` `` | `` i` `` |  | text object | extend highlighted area with a backtick quoted string (without the backticks) |
| `v_ib` | `ib` |  | text object | extend highlighted area with inner () block |
| `v_ip` | `ip` |  | text object | extend highlighted area with inner paragraph |
| `v_is` | `is` |  | text object | extend highlighted area with inner sentence |
| `v_it` | `it` |  | text object | extend highlighted area with inner tag block |
| `v_iw` | `iw` |  | text object | extend highlighted area with "inner word" |
| `v_i{` | `i{` |  | text object | same as iB |
| `v_i}` | `i}` |  | text object | same as iB |
| `v_o` | `o` |  | visual-mode control | move cursor to other corner of area |
| `v_p` | `p` |  | visual-mode edit | replace highlighted area with register contents; deleted text in unnamed register |
| `v_r` | `r` | 2 | visual-mode edit | replace highlighted area with a character |
| `v_s` | `s` | 2 | visual-mode edit | delete highlighted area and start insert |
| `v_u` | `u` | 2 | visual-mode edit | make highlighted area lowercase |
| `v_v` | `v` |  | visual-mode control | make Visual mode charwise or stop Visual mode |
| `v_x` | `x` | 2 | visual-mode edit | delete the highlighted area |
| `v_y` | `y` |  | visual-mode edit | yank the highlighted area |
| `v_~` | `~` | 2 | visual-mode edit | swap case for the highlighted area |

### Insert mode (`insert-index`) — 84 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `i_CTRL-@` | `CTRL-@` |  | insert-mode edit | insert previously inserted text and stop insert |
| `i_CTRL-A` | `CTRL-A` |  | insert-mode edit | insert previously inserted text |
| `i_CTRL-C` | `CTRL-C` |  | mode change | quit insert mode, without checking for abbreviation |
| `i_CTRL-D` | `CTRL-D` |  | insert-mode edit | delete one shiftwidth of indent in the current line |
| `i_CTRL-E` | `CTRL-E` |  | insert-mode edit | insert the character which is below the cursor |
| — | `CTRL-F` |  | not used / reserved | not used (but by default it's in 'cinkeys' to re-indent the current line) |
| `i_CTRL-G_j` | `CTRL-G CTRL-J` |  | insert-mode motion | line down, to column where inserting started |
| `i_CTRL-G_j` | `CTRL-G j` |  | insert-mode motion | line down, to column where inserting started |
| `i_CTRL-G_j` | `CTRL-G <Down>` |  | insert-mode motion | line down, to column where inserting started |
| `i_CTRL-G_k` | `CTRL-G CTRL-K` |  | insert-mode motion | line up, to column where inserting started |
| `i_CTRL-G_k` | `CTRL-G k` |  | insert-mode motion | line up, to column where inserting started |
| `i_CTRL-G_k` | `CTRL-G <Up>` |  | insert-mode motion | line up, to column where inserting started |
| `i_CTRL-G_u` | `CTRL-G u` |  | insert-mode other | start new undoable edit |
| `i_CTRL-G_U` | `CTRL-G U` |  | insert-mode other | don't break undo with next cursor movement |
| `i_<BS>` | `<BS>` |  | insert-mode edit | delete character before the cursor |
| `i_digraph` | `{char1}<BS>{char2}` |  | insert-mode edit | enter digraph (only when 'digraph' option set) |
| `i_CTRL-H` | `CTRL-H` |  | insert-mode edit | same as <BS> |
| `i_<Tab>` | `<Tab>` |  | insert-mode edit | insert a <Tab> character |
| `i_CTRL-I` | `CTRL-I` |  | insert-mode edit | same as <Tab> |
| `i_<NL>` | `<NL>` |  | insert-mode edit | same as <CR> |
| `i_CTRL-J` | `CTRL-J` |  | insert-mode edit | same as <CR> |
| `i_CTRL-K` | `CTRL-K {char1} {char2}` |  | insert-mode edit | enter digraph |
| `i_<CR>` | `<CR>` |  | insert-mode edit | begin new line |
| `i_CTRL-M` | `CTRL-M` |  | insert-mode edit | same as <CR> |
| `i_CTRL-N` | `CTRL-N` |  | completion | find next match for keyword in front of the cursor |
| `i_CTRL-O` | `CTRL-O` |  | mode change | execute a single command and return to insert mode |
| `i_CTRL-P` | `CTRL-P` |  | completion | find previous match for keyword in front of the cursor |
| `i_CTRL-Q` | `CTRL-Q` |  | insert-mode edit | same as CTRL-V, unless used for terminal control flow |
| `i_CTRL-SHIFT-Q` | `CTRL-SHIFT-Q {char}` |  | insert-mode edit | like CTRL-Q unless \|tui-modifyOtherKeys\| is active |
| `i_CTRL-R` | `CTRL-R {register}` |  | insert-mode edit | insert the contents of a register |
| `i_CTRL-R_CTRL-R` | `CTRL-R CTRL-R {register}` |  | insert-mode edit | insert the contents of a register literally |
| `i_CTRL-R_CTRL-O` | `CTRL-R CTRL-O {register}` |  | insert-mode edit | insert the contents of a register literally and don't auto-indent |
| `i_CTRL-R_CTRL-P` | `CTRL-R CTRL-P {register}` |  | insert-mode edit | insert the contents of a register literally and fix indent. |
| — | `CTRL-S` |  | not used / reserved | not used or used for terminal control flow |
| `i_CTRL-T` | `CTRL-T` |  | insert-mode edit | insert one shiftwidth of indent in current line |
| `i_CTRL-U` | `CTRL-U` |  | insert-mode edit | delete all entered characters in the current line |
| `i_CTRL-V` | `CTRL-V {char}` |  | insert-mode edit | insert next non-digit literally |
| `i_CTRL-SHIFT-V` | `CTRL-SHIFT-V {char}` |  | insert-mode edit | like CTRL-V unless \|tui-modifyOtherKeys\| is active |
| `i_CTRL-V_digit` | `CTRL-V {number}` |  | insert-mode edit | insert three digit decimal number as a single byte. |
| `i_CTRL-W` | `CTRL-W` |  | insert-mode edit | delete word before the cursor |
| `i_CTRL-X` | `CTRL-X {mode}` |  | completion | enter CTRL-X sub mode, see \|i_CTRL-X_index\| |
| `i_CTRL-Y` | `CTRL-Y` |  | insert-mode edit | insert the character which is above the cursor |
| `i_<Esc>` | `<Esc>` |  | mode change | end insert mode |
| `i_CTRL-[` | `CTRL-[` |  | mode change | same as <Esc> |
| `i_CTRL-\_CTRL-N` | `CTRL-\ CTRL-N` |  | mode change | go to Normal mode |
| `i_CTRL-\_CTRL-G` | `CTRL-\ CTRL-G` |  | mode change | go to Normal mode |
| — | `CTRL-\ a - z` |  | not used / reserved | reserved for extensions |
| — | `CTRL-\ others` |  | not used / reserved | not used |
| `i_CTRL-]` | `CTRL-]` |  | insert-mode other | trigger abbreviation |
| `i_CTRL-^` | `CTRL-^` |  | insert-mode other | toggle use of \|:lmap\| mappings |
| `i_CTRL-_` | `CTRL-_` |  | insert-mode other | When 'allowrevins' set: toggle 'revins' |
| — | `<Space> to '~'` |  | not used / reserved | not used, except '0' and '^' followed by CTRL-D |
| `i_0_CTRL-D` | `0 CTRL-D` |  | insert-mode edit | delete all indent in the current line |
| `i_^_CTRL-D` | `^ CTRL-D` |  | insert-mode edit | delete all indent in the current line, restore it in the next line |
| `i_<Del>` | `<Del>` |  | insert-mode edit | delete character under the cursor |
| — | `Meta characters (0x80 to 0xff, 128 to 255)` |  | not used / reserved | not used |
| `i_<Left>` | `<Left>` |  | insert-mode motion | cursor one character left |
| `i_<S-Left>` | `<S-Left>` |  | insert-mode motion | cursor one word left |
| `i_<C-Left>` | `<C-Left>` |  | insert-mode motion | cursor one word left |
| `i_<Right>` | `<Right>` |  | insert-mode motion | cursor one character right |
| `i_<S-Right>` | `<S-Right>` |  | insert-mode motion | cursor one word right |
| `i_<C-Right>` | `<C-Right>` |  | insert-mode motion | cursor one word right |
| `i_<Up>` | `<Up>` |  | insert-mode motion | cursor one line up |
| `i_<S-Up>` | `<S-Up>` |  | insert-mode motion | same as <PageUp> |
| `i_<Down>` | `<Down>` |  | insert-mode motion | cursor one line down |
| `i_<S-Down>` | `<S-Down>` |  | insert-mode motion | same as <PageDown> |
| `i_<Home>` | `<Home>` |  | insert-mode motion | cursor to start of line |
| `i_<C-Home>` | `<C-Home>` |  | insert-mode motion | cursor to start of file |
| `i_<End>` | `<End>` |  | insert-mode motion | cursor past end of line |
| `i_<C-End>` | `<C-End>` |  | insert-mode motion | cursor past end of file |
| `i_<PageUp>` | `<PageUp>` |  | insert-mode motion | one screenful backward |
| `i_<PageDown>` | `<PageDown>` |  | insert-mode motion | one screenful forward |
| `i_<F1>` | `<F1>` |  | insert-mode other | same as <Help> |
| `i_<Help>` | `<Help>` |  | insert-mode other | stop insert mode and display help window |
| `i_<Insert>` | `<Insert>` |  | mode change | toggle Insert/Replace mode |
| `i_<LeftMouse>` | `<LeftMouse>` |  | mouse | cursor at mouse click |
| `i_<ScrollWheelDown>` | `<ScrollWheelDown>` |  | mouse | move window three lines down |
| `i_<S-ScrollWheelDown>` | `<S-ScrollWheelDown>` |  | mouse | move window one page down |
| `i_<ScrollWheelUp>` | `<ScrollWheelUp>` |  | mouse | move window three lines up |
| `i_<S-ScrollWheelUp>` | `<S-ScrollWheelUp>` |  | mouse | move window one page up |
| `i_<ScrollWheelLeft>` | `<ScrollWheelLeft>` |  | mouse | move window six columns left |
| `i_<S-ScrollWheelLeft>` | `<S-ScrollWheelLeft>` |  | mouse | move window one page left |
| `i_<ScrollWheelRight>` | `<ScrollWheelRight>` |  | mouse | move window six columns right |
| `i_<S-ScrollWheelRight>` | `<S-ScrollWheelRight>` |  | mouse | move window one page right |

### Insert CTRL-X submode — 18 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `i_CTRL-X_CTRL-D` | `CTRL-X CTRL-D` |  | completion | complete defined identifiers |
| `i_CTRL-X_CTRL-E` | `CTRL-X CTRL-E` |  | completion | scroll up |
| `i_CTRL-X_CTRL-F` | `CTRL-X CTRL-F` |  | completion | complete file names |
| `i_CTRL-X_CTRL-I` | `CTRL-X CTRL-I` |  | completion | complete identifiers |
| `i_CTRL-X_CTRL-K` | `CTRL-X CTRL-K` |  | completion | complete identifiers from dictionary |
| `i_CTRL-X_CTRL-L` | `CTRL-X CTRL-L` |  | completion | complete whole lines |
| `i_CTRL-X_CTRL-N` | `CTRL-X CTRL-N` |  | completion | next completion |
| `i_CTRL-X_CTRL-O` | `CTRL-X CTRL-O` |  | completion | omni completion |
| `i_CTRL-X_CTRL-P` | `CTRL-X CTRL-P` |  | completion | previous completion |
| `i_CTRL-X_CTRL-R` | `CTRL-X CTRL-R` |  | completion | complete contents from registers |
| `i_CTRL-X_CTRL-S` | `CTRL-X CTRL-S` |  | completion | spelling suggestions |
| `i_CTRL-X_CTRL-T` | `CTRL-X CTRL-T` |  | completion | complete identifiers from thesaurus |
| `i_CTRL-X_CTRL-Y` | `CTRL-X CTRL-Y` |  | completion | scroll down |
| `i_CTRL-X_CTRL-U` | `CTRL-X CTRL-U` |  | completion | complete with 'completefunc' |
| `i_CTRL-X_CTRL-V` | `CTRL-X CTRL-V` |  | completion | complete like in : command line |
| `i_CTRL-X_CTRL-Z` | `CTRL-X CTRL-Z` |  | completion | stop completion, text is unchanged |
| `i_CTRL-X_CTRL-]` | `CTRL-X CTRL-]` |  | completion | complete tags |
| `i_CTRL-X_s` | `CTRL-X s` |  | completion | spelling suggestions |

### Insert completion popup — 11 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `complete_CTRL-E` | `CTRL-E` |  | completion | stop completion and go back to original text |
| `complete_CTRL-Y` | `CTRL-Y` |  | completion | accept selected match and stop completion |
| — | `CTRL-L` |  | completion | insert one character from the current match |
| — | `<CR>` |  | completion | insert currently selected match |
| — | `<BS>` |  | completion | delete one character and redo search |
| — | `CTRL-H` |  | completion | same as <BS> |
| — | `<Up>` |  | completion | select the previous match |
| — | `<Down>` |  | completion | select the next match |
| — | `<PageUp>` |  | completion | select a match several entries back |
| — | `<PageDown>` |  | completion | select a match several entries forward |
| — | `other` |  | completion | stop completion and insert the typed character |

### Window commands (`CTRL-W`) — 76 rows

| Tag | Keys | Note | Category | Action |
|---|---|---|---|---|
| `CTRL-W_CTRL-B` | `CTRL-W CTRL-B` |  | window (CTRL-W) | same as "CTRL-W b" |
| `CTRL-W_CTRL-C` | `CTRL-W CTRL-C` |  | window (CTRL-W) | no-op |
| `CTRL-W_CTRL-D` | `CTRL-W CTRL-D` |  | window (CTRL-W) | same as "CTRL-W d" |
| `CTRL-W_CTRL-F` | `CTRL-W CTRL-F` |  | window (CTRL-W) | same as "CTRL-W f" |
| — | `CTRL-W CTRL-G` |  | window (CTRL-W) | same as "CTRL-W g .." |
| `CTRL-W_CTRL-H` | `CTRL-W CTRL-H` |  | window (CTRL-W) | same as "CTRL-W h" |
| `CTRL-W_CTRL-I` | `CTRL-W CTRL-I` |  | window (CTRL-W) | same as "CTRL-W i" |
| `CTRL-W_CTRL-J` | `CTRL-W CTRL-J` |  | window (CTRL-W) | same as "CTRL-W j" |
| `CTRL-W_CTRL-K` | `CTRL-W CTRL-K` |  | window (CTRL-W) | same as "CTRL-W k" |
| `CTRL-W_CTRL-L` | `CTRL-W CTRL-L` |  | window (CTRL-W) | same as "CTRL-W l" |
| `CTRL-W_CTRL-N` | `CTRL-W CTRL-N` |  | window (CTRL-W) | same as "CTRL-W n" |
| `CTRL-W_CTRL-O` | `CTRL-W CTRL-O` |  | window (CTRL-W) | same as "CTRL-W o" |
| `CTRL-W_CTRL-P` | `CTRL-W CTRL-P` |  | window (CTRL-W) | same as "CTRL-W p" |
| `CTRL-W_CTRL-Q` | `CTRL-W CTRL-Q` |  | window (CTRL-W) | same as "CTRL-W q" |
| `CTRL-W_CTRL-R` | `CTRL-W CTRL-R` |  | window (CTRL-W) | same as "CTRL-W r" |
| `CTRL-W_CTRL-S` | `CTRL-W CTRL-S` |  | window (CTRL-W) | same as "CTRL-W s" |
| `CTRL-W_CTRL-T` | `CTRL-W CTRL-T` |  | window (CTRL-W) | same as "CTRL-W t" |
| `CTRL-W_CTRL-V` | `CTRL-W CTRL-V` |  | window (CTRL-W) | same as "CTRL-W v" |
| `CTRL-W_CTRL-W` | `CTRL-W CTRL-W` |  | window (CTRL-W) | same as "CTRL-W w" |
| `CTRL-W_CTRL-X` | `CTRL-W CTRL-X` |  | window (CTRL-W) | same as "CTRL-W x" |
| `CTRL-W_CTRL-Z` | `CTRL-W CTRL-Z` |  | window (CTRL-W) | same as "CTRL-W z" |
| `CTRL-W_CTRL-]` | `CTRL-W CTRL-]` |  | window (CTRL-W) | same as "CTRL-W ]" |
| `CTRL-W_CTRL-^` | `CTRL-W CTRL-^` |  | window (CTRL-W) | same as "CTRL-W ^" |
| `CTRL-W_CTRL-_` | `CTRL-W CTRL-_` |  | window (CTRL-W) | same as "CTRL-W _" |
| `CTRL-W_+` | `CTRL-W +` |  | window (CTRL-W) | increase current window height N lines |
| `CTRL-W_-` | `CTRL-W -` |  | window (CTRL-W) | decrease current window height N lines |
| `CTRL-W_<` | `CTRL-W <` |  | window (CTRL-W) | decrease current window width N columns |
| `CTRL-W_=` | `CTRL-W =` |  | window (CTRL-W) | make all windows the same height & width |
| `CTRL-W_>` | `CTRL-W >` |  | window (CTRL-W) | increase current window width N columns |
| `CTRL-W_H` | `CTRL-W H` |  | window (CTRL-W) | move current window to the far left |
| `CTRL-W_J` | `CTRL-W J` |  | window (CTRL-W) | move current window to the very bottom |
| `CTRL-W_K` | `CTRL-W K` |  | window (CTRL-W) | move current window to the very top |
| `CTRL-W_L` | `CTRL-W L` |  | window (CTRL-W) | move current window to the far right |
| `CTRL-W_P` | `CTRL-W P` |  | window (CTRL-W) | go to preview window |
| `CTRL-W_R` | `CTRL-W R` |  | window (CTRL-W) | rotate windows upwards N times |
| `CTRL-W_S` | `CTRL-W S` |  | window (CTRL-W) | same as "CTRL-W s" |
| `CTRL-W_T` | `CTRL-W T` |  | window (CTRL-W) | move current window to a new tab page |
| `CTRL-W_W` | `CTRL-W W` |  | window (CTRL-W) | go to N previous window (wrap around) |
| `CTRL-W_]` | `CTRL-W ]` |  | window (CTRL-W) | split window and jump to tag under cursor |
| `CTRL-W_^` | `CTRL-W ^` |  | window (CTRL-W) | split current window and edit alternate file N |
| `CTRL-W__` | `CTRL-W _` |  | window (CTRL-W) | set current window height to N (default: very high) |
| `CTRL-W_b` | `CTRL-W b` |  | window (CTRL-W) | go to bottom window |
| `CTRL-W_c` | `CTRL-W c` |  | window (CTRL-W) | close current window (like \|:close\|) |
| `CTRL-W_d` | `CTRL-W d` |  | window (CTRL-W) | split window and jump to definition under the cursor |
| `CTRL-W_f` | `CTRL-W f` |  | window (CTRL-W) | split window and edit file name under the cursor |
| `CTRL-W_F` | `CTRL-W F` |  | window (CTRL-W) | split window and edit file name under the cursor and jump to the line number following the file name. |
| `CTRL-W_g_CTRL-]` | `CTRL-W g CTRL-]` |  | window (CTRL-W) | split window and do \|:tjump\| to tag under cursor |
| `CTRL-W_g]` | `CTRL-W g ]` |  | window (CTRL-W) | split window and do \|:tselect\| for tag under cursor |
| `CTRL-W_g}` | `CTRL-W g }` |  | window (CTRL-W) | do a \|:ptjump\| to the tag under the cursor |
| `CTRL-W_gf` | `CTRL-W g f` |  | window (CTRL-W) | edit file name under the cursor in a new tab page |
| `CTRL-W_gF` | `CTRL-W g F` |  | window (CTRL-W) | edit file name under the cursor in a new tab page and jump to the line number following the file name. |
| `CTRL-W_gt` | `CTRL-W g t` |  | window (CTRL-W) | same as `gt`: go to next tab page |
| `CTRL-W_gT` | `CTRL-W g T` |  | window (CTRL-W) | same as `gT`: go to previous tab page |
| `CTRL-W_g<Tab>` | `CTRL-W g <Tab>` |  | window (CTRL-W) | same as \|g<Tab>\|: go to last accessed tab page |
| `CTRL-W_h` | `CTRL-W h` |  | window (CTRL-W) | go to Nth left window (stop at first window) |
| `CTRL-W_i` | `CTRL-W i` |  | window (CTRL-W) | split window and jump to declaration of identifier under the cursor |
| `CTRL-W_j` | `CTRL-W j` |  | window (CTRL-W) | go N windows down (stop at last window) |
| `CTRL-W_k` | `CTRL-W k` |  | window (CTRL-W) | go N windows up (stop at first window) |
| `CTRL-W_l` | `CTRL-W l` |  | window (CTRL-W) | go to Nth right window (stop at last window) |
| `CTRL-W_n` | `CTRL-W n` |  | window (CTRL-W) | open new window, N lines high |
| `CTRL-W_o` | `CTRL-W o` |  | window (CTRL-W) | close all but current window (like \|:only\|) |
| `CTRL-W_p` | `CTRL-W p` |  | window (CTRL-W) | go to previous (last accessed) window |
| `CTRL-W_q` | `CTRL-W q` |  | window (CTRL-W) | quit current window (like \|:quit\|) |
| `CTRL-W_r` | `CTRL-W r` |  | window (CTRL-W) | rotate windows downwards N times |
| `CTRL-W_s` | `CTRL-W s` |  | window (CTRL-W) | split current window in two parts, new window N lines high |
| `CTRL-W_t` | `CTRL-W t` |  | window (CTRL-W) | go to top window |
| `CTRL-W_v` | `CTRL-W v` |  | window (CTRL-W) | split current window vertically, new window N columns wide |
| `CTRL-W_w` | `CTRL-W w` |  | window (CTRL-W) | go to N next window (wrap around) |
| `CTRL-W_x` | `CTRL-W x` |  | window (CTRL-W) | exchange current window with window N (default: next window) |
| `CTRL-W_z` | `CTRL-W z` |  | window (CTRL-W) | close preview window |
| `CTRL-W_bar` | `CTRL-W \|` |  | window (CTRL-W) | set window width to N columns |
| `CTRL-W_}` | `CTRL-W }` |  | window (CTRL-W) | show tag under cursor in preview window |
| `CTRL-W_<Down>` | `CTRL-W <Down>` |  | window (CTRL-W) | same as "CTRL-W j" |
| `CTRL-W_<Up>` | `CTRL-W <Up>` |  | window (CTRL-W) | same as "CTRL-W k" |
| `CTRL-W_<Left>` | `CTRL-W <Left>` |  | window (CTRL-W) | same as "CTRL-W h" |
| `CTRL-W_<Right>` | `CTRL-W <Right>` |  | window (CTRL-W) | same as "CTRL-W l" |

## nvim default mappings (`:h default-mappings`)

These are not in `index.txt`. Dumped from `nvim --clean` with `nvim_get_keymap`, excluding `<Plug>`
targets.

| Mode | Keys | Mapping |
|---|---|---|
| i | `<C-S>` | vim.lsp.buf.signature_help() |
| i | `<C-U>` | :help i_CTRL-U-default |
| i | `<C-W>` | :help i_CTRL-W-default |
| i | `<S-Tab>` | vim.snippet.jump if active, otherwise <S-Tab> |
| i | `<Tab>` | vim.snippet.jump if active, otherwise <Tab> |
| n | `%` | <Plug>(MatchitNormalForward) |
| n | `&` | :help &-default |
| n | `<C-L>` | :help CTRL-L-default |
| n | `<C-W><C-D>` | Show diagnostics under the cursor |
| n | `<C-W>d` | Show diagnostics under the cursor |
| n | `Y` | :help Y-default |
| n | `[<Space>` | Add empty line above cursor |
| n | `[%` | <Plug>(MatchitNormalMultiBackward) |
| n | `[<C-L>` | :lpfile |
| n | `[<C-Q>` | :cpfile |
| n | `[<C-T>` | :ptprevious |
| n | `[A` | :rewind |
| n | `[B` | :brewind |
| n | `[D` | Jump to the first diagnostic in the current buffer |
| n | `[L` | :lrewind |
| n | `[Q` | :crewind |
| n | `[T` | :trewind |
| n | `[a` | :previous |
| n | `[b` | :bprevious |
| n | `[d` | Jump to the previous diagnostic in the current buffer |
| n | `[l` | :lprevious |
| n | `[q` | :cprevious |
| n | `[t` | :tprevious |
| n | `]<Space>` | Add empty line below cursor |
| n | `]%` | <Plug>(MatchitNormalMultiForward) |
| n | `]<C-L>` | :lnfile |
| n | `]<C-Q>` | :cnfile |
| n | `]<C-T>` | :ptnext |
| n | `]A` | :last |
| n | `]B` | :blast |
| n | `]D` | Jump to the last diagnostic in the current buffer |
| n | `]L` | :llast |
| n | `]Q` | :clast |
| n | `]T` | :tlast |
| n | `]a` | :next |
| n | `]b` | :bnext |
| n | `]d` | Jump to the next diagnostic in the current buffer |
| n | `]l` | :lnext |
| n | `]q` | :cnext |
| n | `]t` | :tnext |
| n | `g%` | <Plug>(MatchitNormalBackward) |
| n | `gO` | vim.lsp.buf.document_symbol() |
| n | `gc` | Toggle comment |
| n | `gcc` | Toggle comment line |
| n | `gra` | vim.lsp.buf.code_action() |
| n | `gri` | vim.lsp.buf.implementation() |
| n | `grn` | vim.lsp.buf.rename() |
| n | `grr` | vim.lsp.buf.references() |
| n | `grt` | vim.lsp.buf.type_definition() |
| n | `grx` | vim.lsp.codelens.run() |
| n | `gx` | Opens filepath or URI under cursor with the system handler (file explorer, web browser, …) |
| o | `%` | <Plug>(MatchitOperationForward) |
| o | `[%` | <Plug>(MatchitOperationMultiBackward) |
| o | `]%` | <Plug>(MatchitOperationMultiForward) |
| o | `an` | Select parent (outer) node |
| o | `g%` | <Plug>(MatchitOperationBackward) |
| o | `gc` | Comment textobject |
| o | `in` | Select child (inner) node |
| s | `<C-S>` | vim.lsp.buf.signature_help() |
| s | `<S-Tab>` | vim.snippet.jump if active, otherwise <S-Tab> |
| s | `<Tab>` | vim.snippet.jump if active, otherwise <Tab> |
| x | `#` | :help v_#-default |
| x | `%` | <Plug>(MatchitVisualForward) |
| x | `*` | :help v_star-default |
| x | `@` | :help v_@-default |
| x | `Q` | :help v_Q-default |
| x | `[%` | <Plug>(MatchitVisualMultiBackward) |
| x | `[n` | Select previous node |
| x | `]%` | <Plug>(MatchitVisualMultiForward) |
| x | `]n` | Select next node |
| x | `a%` | <Plug>(MatchitVisualTextObject) |
| x | `an` | Select parent (outer) node |
| x | `g%` | <Plug>(MatchitVisualBackward) |
| x | `gc` | Toggle comment |
| x | `gra` | vim.lsp.buf.code_action() |
| x | `gx` | Opens filepath or URI under cursor with the system handler (file explorer, web browser, …) |
| x | `in` | Select child (inner) node |

## Vim 9.1 vs Neovim 0.12.1

Index differences (from parsing both `index.txt` files):

- Vim only: `CTRL-W :` (ctrl-w) — same as |:|, edit a command line
- Vim only: `g CTRL-A` (g) — only when compiled with MEM_PROFILE defined: dump a memory profile
- Vim only: `gx` (g) — execute application for file name under the cursor (only with |netrw| plugin)
- Vim only: `CTRL-L` (insert) — when 'insertmode' set: Leave Insert mode
- Vim only: `CTRL-Z` (insert) — when 'insertmode' set: suspend Vim
- nvim only: `gx` (g) — execute application for filepath at cursor
- nvim only: `CTRL-X CTRL-R` (insert-ctrl-x) — complete contents from registers
- nvim only: `CTRL-<Tab>` (normal) — same as `g<Tab>` : go to last accessed tab page
- `Q`: Vim enters Ex mode; nvim replays the last recorded register.
- `Y`: both index it as `yy`; nvim maps it to `y$` by default.
- `g<End>`: nvim goes to the rightmost *non-blank*; Vim's index says "same as `g$`".
- `CTRL-W CTRL-C`: Vim closes the window; nvim makes it a no-op.

Option defaults that differ, or that motion semantics depend on (`vim --clean` vs `nvim --clean`):

| Option | Vim 9.1 | nvim 0.12.1 |
|---|---|---|
| `startofline` | `1` | `0` |
| `scrolloff` | `5` | `0` |
| `sidescroll` | `0` | `1` |
| `whichwrap` | `'b,s'` | `'b,s'` |
| `selection` | `'inclusive'` | `'inclusive'` |
| `iskeyword` | `'@,48-57,_,192-255'` | `'@,48-57,_,192-255'` |
| `matchpairs` | `'(:),{:},[:]'` | `'(:),{:},[:]'` |
| `cpoptions` | `'aABceFsz'` | `'aABceFs_'` |
| `joinspaces` | `1` | `0` |
| `jumpoptions` | `''` | `'clean'` |

The `cpoptions` difference does not change behaviour: Vim's `z` and nvim's `_` both enable the `cw`
special case, and nvim applies `d-special` unconditionally.
