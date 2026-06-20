# Helix movement checklist — `keydo_helix_movement`

Goal: implement every helix movement/selection/goto binding that is feasible, across all modes.
Source: https://docs.helix-editor.com/keymap.html (fetched 2026-06-06).

Legend:
- `[x]` done in the plugin today
- 🟢 feasible now — only needs a pure fn in `keydo_core::movement` + thin `Editor` wrapper + plugin action (the established pattern)
- 🟡 needs a new core primitive/mechanism (named) but no architectural change
- 🟠 needs new infrastructure (named) — a real project
- 🔴 blocked on a subsystem keydo doesn't have yet (LSP, VCS diff)

Known cross-cutting blockers (from v1 deferred scope):
1. ~~**Count prefixes** (`3w`, `G`, `g|`)~~ — DONE: `PendingKeys` accumulates counts in modes that opt in (`Mode::COUNTS`); the firing snapshot (keys + count) rides `DispatchMessage::Keybind` into `ExecutionContext::pending_keys()`.
2. ~~**Pending-char input** (`f`/`t`/`F`/`T`)~~ — DONE via the **key-claim** mechanism: an action returns `WidgetActionOutcome::claim(closure)`; the runner routes subsequent keys straight to the closure (bypassing the keymap trie) until it returns `Flow::Done`. `Flow::Continue` keeps the claim alive for multi-key capture. See `WidgetActionOutcome`/`KeyClaim` (`action/mod.rs`, `tui/widget/mod.rs`) and `runner.rs::run_active_claim`. Still pending: `r` (replace) is an edit, not movement.
3. **Select mode** (`v`) — `move_horizontally`/`move_vertically`/gotos already take `Movement::Extend`, but word motions don't; needs an `EditorSelect` mode + extend variants/transform.
4. **Regex prompt UI** — `s`, `S`, `K`, `Alt-K` need an interactive prompt widget.
5. **Jumplist** — `Ctrl-i`/`Ctrl-o`, `ga`, `gm`, `g.` need jump/file history infra.
6. **Syntax-tree navigation** — tree-sitter + tree-house are already deps and `syntax/` exists (used for highlighting); TS motions need ported tree-walking primitives from helix.

---

## Normal mode — movement

- [x] `h`/`Left` — move_char_left
- [x] `l`/`Right` — move_char_right
- [x] `j`/`Down` — move_visual_line_down — ⚠️ fidelity gap: keydo's `move_vertically` is **textual** (char-column), helix's `j` is visual-line and sticky-column. TODO.md #4 (old_visual_position) covers the sticky column; visual-line movement needs the document formatter's soft-wrap awareness.
- [x] `k`/`Up` — move_visual_line_up — same gap as `j`
- [x] `w` — move_next_word_start
- [x] `b` — move_prev_word_start
- [x] `e` — move_next_word_end
- [x] `W` — move_next_long_word_start
- [x] `B` — move_prev_long_word_start
- [x] `E` — move_next_long_word_end
- [x] (unbound in helix) move_prev_word_end / move_prev_long_word_end — 🟢 pure fns already exist in `movement.rs`; just need `Editor` wrappers + actions if we want them rebindable
- [x] `f` — find_next_char — via key-claim (blocker 2 resolved); normal + extend variants
- [x] `F` — find_prev_char — via key-claim; normal + extend variants
- [x] `t` — find_till_char — via key-claim; normal + extend variants
- [x] `T` — till_prev_char — via key-claim; normal + extend variants
- [ ] `Alt-.` — repeat_last_motion — 🟠 needs last-motion memory; f/t now exist, so this is unblocked (just needs the memory slot + a "last motion" recorder)
- [x] `Home` — goto_line_start
- [x] `End` — goto_line_end
- [x] `G` — goto_line `<n>` (no count: last line)
- [x] `Ctrl-b`/`PageUp` — page_up — 🟢 same shape as existing half-page (use `last_area.height`)
- [x] `Ctrl-f`/`PageDown` — page_down — 🟢
- [x] `Ctrl-u` — page_cursor_half_up — ⚠️ fidelity: helix moves cursor **and scrolls the view**; keydo only moves the cursor (scrolloff catches up). Probably fine; revisit with view mode.
- [x] `Ctrl-d` — page_cursor_half_down — same note
- [ ] `Ctrl-i` — jump_forward — 🟠 blocker 5 (jumplist)
- [ ] `Ctrl-o` — jump_backward — 🟠 blocker 5

## Select/extend mode (`v`)

- [x] `v` — select_mode / exit_select_mode — `EditorSelect` mode; `v`/`Esc` exit back to normal
- [x] extend variants of all movement bindings — chars/lines/words/paragraphs/gotos/pages/window; selection-manipulation, view, `d`, and mode-change keys rebound unchanged

## Goto mode (`g` prefix)

- [x] `gg` — goto_file_start (`<n>gg` goes to line n)
- [x] `ge` — goto_last_line
- [x] `gh` — goto_line_start
- [x] `gl` — goto_line_end
- [x] `gs` — goto_first_nonwhitespace
- [x] `g|` — goto_column
- [x] `gt` — goto_window_top — 🟢 `view_position.anchor` + `vertical_offset` + `last_area` all exist on document state; pure fn + wrapper
- [x] `gc` — goto_window_center — 🟢
- [x] `gb` — goto_window_bottom — 🟢
- [x] `gj` — move_line_down (textual) — 🟢 trivially; note today's `j` IS textual, so `gj`/`j` are identical until visual-line movement lands
- [x] `gk` — move_line_up (textual) — 🟢 same
- [ ] `gf` — goto_file (open file under selection) — 🟡 window already supports open-file-at-position (recent commit); needs path extraction from selection
- [ ] `gd` — goto_definition — 🔴 LSP
- [ ] `gy` — goto_type_definition — 🔴 LSP
- [ ] `gr` — goto_reference — 🔴 LSP
- [ ] `gi` — goto_implementation — 🔴 LSP
- [ ] `ga` — goto_last_accessed_file — 🟠 blocker 5 (file-access history)
- [ ] `gm` — goto_last_modified_file — 🟠 blocker 5
- [ ] `gn` — goto_next_buffer — 🟡 depends on window/buffer-list ops; check `WindowOps` surface
- [ ] `gp` — goto_previous_buffer — 🟡 same
- [ ] `g.` — goto_last_modification — 🟠 needs history recording (TODO.md #6, undo wiring) first
- [ ] `gw` — goto_word (label overlay) — 🟠 needs an overlay/decoration UI; lowest priority

## Match mode (movement subset)

- [x] `mm` — match_brackets — plaintext bracket-scan port (depth-counting, 16k scan cap); TS-aware version still wants blocker 6

## View mode (`z`/`Z` prefix)

Done via `align_on_next_render` (generalized from `center_on_next_render`) + `Editor::scroll_view`. The `z` prefix is plain key chords — no minor mode needed. Remaining: `Z` (sticky view mode) needs sticky minor modes in the keymap layer — 🟠.

- [ ] `Z` — sticky view mode — 🟠 sticky minor modes

- [x] `zz`/`zc` — align_view_center
- [x] `zt` — align_view_top
- [x] `zb` — align_view_bottom
- [x] `zm` — align_view_middle (horizontal)
- [x] `zj`/`z↓` — scroll_down
- [x] `zk`/`z↑` — scroll_up
- [x] `z Ctrl-f`/`zPageDown` — page_down
- [x] `z Ctrl-b`/`zPageUp` — page_up
- [x] `z Ctrl-u` — page_cursor_half_up
- [x] `z Ctrl-d` — page_cursor_half_down

## Unimpaired (`[`/`]`)

- [x] `]p` / `[p` — goto_next/prev_paragraph — 🟢 pure-fn port from helix `movement.rs`
- [ ] `]f` / `[f` — goto_next/prev_function — 🟡 blocker 6 (TS textobject queries)
- [ ] `]t` / `[t` — goto_next/prev_class — 🟡 blocker 6
- [ ] `]a` / `[a` — goto_next/prev_parameter — 🟡 blocker 6
- [ ] `]c` / `[c` — goto_next/prev_comment — 🟡 blocker 6
- [ ] `]T` / `[T` — goto_next/prev_test — 🟡 blocker 6
- [ ] `]d` / `[d` / `]D` / `[D` — diagnostics — 🔴 LSP
- [ ] `]g` / `[g` / `]G` / `[G` — VCS changes — 🔴 no diff provider

## Insert mode — movement keys

- [x] `Left` / `Right` / `Up` / `Down`
- [x] `Home` — goto_line_start — 🟢 just a binding (action exists)
- [x] `End` — goto_line_end_newline
- [x] `PageUp` / `PageDown` — 🟢 once page_up/page_down exist

## Selection manipulation (normal mode)

- [x] `;` — collapse_selection
- [x] `x` — extend_line_below
- [x] `X` — extend_to_line_bounds — 🟢 pure fn
- [x] `Alt-x` — shrink_to_line_bounds — 🟢 pure fn
- [x] `Alt-;` — flip_selections — 🟢 `Range::flip` likely vendored already
- [x] `Alt-:` — ensure_selections_forward — 🟢
- [x] `%` — select_all — 🟢
- [ ] `&` — align_selections — 🟡 multi-cursor only useful w/ multiple ranges; `Selection` is already multi-range (SmallVec) so doable, but it's an *edit* (inserts spaces)
- [x] `_` — trim_selections — 🟢
- [x] `,` — keep_primary_selection — 🟢 (multi-range Selection exists)
- [x] `Alt-,` — remove_primary_selection — 🟢
- [ ] `C` — copy_selection_on_next_line — 🟡 multi-cursor creation; data model supports it, rendering may not (TODO.md #3: selections aren't highlighted yet)
- [ ] `Alt-C` — copy_selection_on_prev_line — 🟡 same
- [x] `(` / `)` — rotate_selections — 🟢 (only meaningful once multi-cursor creation exists)
- [ ] `Alt-(` / `Alt-)` — rotate_selection_contents — 🟡 edit, not movement; defer
- [x] `Alt--` — merge_selections — 🟢
- [x] `Alt-_` — merge_consecutive_selections — 🟢
- [ ] `s` — select_regex — 🟠 blocker 4 (prompt UI)
- [ ] `S` — split_selection — 🟠 blocker 4
- [x] `Alt-s` — split_selection_on_newline — 🟢 no prompt needed
- [ ] `K` / `Alt-K` — keep/remove_selections (regex) — 🟠 blocker 4
- [ ] `Alt-o`/`Alt-i`/`Alt-p`/`Alt-n`/`Alt-a`/`Alt-I` — syntax-node selection — 🟡 blocker 6
- [ ] `Alt-e` / `Alt-b` — move_parent_node_end/start — 🟡 blocker 6

Out of scope for this plugin (edits, not movement): `J`, `Alt-J`, `Ctrl-c`, `select_regex`'s edit cousins, yank/paste/registers, undo (`u` — TODO.md #6).

---

## Suggested attack order

1. **🟢 batch, no blockers** (~1 PR): page_up/page_down, `X`, `Alt-x`, `Alt-;`, `Alt-:`, `%`, `_`, `,`, `Alt-,`, `Alt--`, `Alt-_`, `Alt-s`, `(`/`)`, `gj`/`gk`, `gt`/`gc`/`gb`, `]p`/`[p`, insert-mode Home/PageUp/PageDown, prev_word_end wrappers.
2. **View mode** (`z`): one core primitive (view_position control) unlocks ten bindings. Decide on sticky `Z` separately.
3. **Select mode** (`v`): extend variants — biggest UX win; pairs with TODO.md #3 (render selections).
4. ~~**Pending-char input** (`f`/`t`/`F`/`T`)~~ — DONE via the key-claim mechanism (see blocker 2 above).
5. ~~**Count prefixes** (`G`, `g|`, `3w`)~~ — done.
6. **mm bracket-scan fallback**, then TS navigation (blocker 6) for the full match/unimpaired/syntax-node set.
7. **Jumplist** (`Ctrl-i`/`Ctrl-o`, `ga`/`gm`), prompt UI (`s`/`S`/`K`), `gw` labels — independent infra projects, order by appetite.

Not feasible until their subsystems exist: LSP gotos/diagnostics, VCS change motions.
