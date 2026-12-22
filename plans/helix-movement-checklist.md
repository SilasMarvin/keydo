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
1. ~~**Count prefixes** (`3w`, `G`, `g|`)~~ — DONE: `PendingKeys` accumulates counts in modes that opt in (`Mode::COUNTS`); the firing snapshot (keys + count) rides `DispatchMessage::Keybind` into `Ctx::pending_keys()`.
2. ~~**Pending-char input** (`f`/`t`/`F`/`T`)~~ — DONE via the **key-claim** mechanism: an action returns `WidgetActionOutcome::claim(closure)`; the runner routes subsequent keys straight to the closure (bypassing the keymap trie) until it returns `ClaimFlow::Release`. `ClaimFlow::Continue` keeps the claim alive for multi-key capture. See `WidgetActionOutcome`/`KeyClaim` (`action/mod.rs`, `tui/widget/mod.rs`) and `runner.rs::run_active_claim`. Still pending: `r` (replace) is an edit, not movement.
3. ~~**Select mode** (`v`)~~ — DONE: `EditorSelect` mode + extend variants of every motion/goto/page/view binding.
4. ~~**Regex prompt UI**~~ — DONE in `keydo_buffer_search` (`SearchPrompt` widget, `CommitSearch`/`CancelSearch` actions). Bindings for `s`/`S`/`K`/`Alt-K`/`*`/`Alt-*`/`/`/`?`/`n`/`N` live in that plugin's defaults layer.
5. **Jumplist** — `Ctrl-i`/`Ctrl-o`, `ga`, `gm`, `g.` need jump/file history infra.
6. **Syntax-tree navigation** — tree-sitter + tree-house are already deps and `syntax/` exists (used for highlighting); TS motions need ported tree-walking primitives from helix.

---

## Normal mode — movement

- [x] `h`/`Left` — move_char_left
- [x] `l`/`Right` — move_char_right
- [x] `j`/`Down` — move_visual_line_down — helix-faithful visual-line + sticky-column port (`Range::old_visual_position` + `char_idx_at_visual_block_offset`); full soft-wrap awareness via `move_vertically_visual`.
- [x] `k`/`Up` — move_visual_line_up — same as `j`
- [x] `w` — move_next_word_start
- [x] `b` — move_prev_word_start
- [x] `e` — move_next_word_end
- [x] `W` — move_next_long_word_start
- [x] `B` — move_prev_long_word_start
- [x] `E` — move_next_long_word_end
- [x] (unbound in helix) move_prev_word_end / move_prev_long_word_end — 🟢 pure fns, `Editor` wrappers, and `MovePrevWordEnd`/`MovePrevLongWordEnd` actions all exist; no binding in this plugin (Helix doesn't bind these either).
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
- [ ] `gn` — goto_next_buffer — 🟡 depends on window/buffer-list ops; check the `CtxMut` window ops
- [ ] `gp` — goto_previous_buffer — 🟡 same
- [ ] `g.` — goto_last_modification — 🟠 needs history recording (TODO.md #6, undo wiring) first
- [x] `gw` — goto_word (label overlay) — `keydo_flash`, drawn with `DecorationSink::overlay`

## Match mode (movement subset)

- [x] `mm` — match_brackets — plaintext bracket-scan port (depth-counting, 16k scan cap); TS-aware version still wants blocker 6

## View mode (`z`/`Z` prefix)

Done via `align_on_next_render` (generalized from `center_on_next_render`) + `Editor::scroll_view`. The `z` prefix is plain key chords — no minor mode needed. Remaining: `Z` (sticky view mode) needs sticky minor modes in the keymap layer — 🟠.

- [ ] `Z` — sticky view mode — 🟠 sticky minor modes

Sticky `Z` group would mirror every `z` binding (`Zz`/`Zc`/`Zt`/`Zb`/`Zm`/`Zj`/`Zk`/page-scroll) but keep the view position persistent across subsequent commands.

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
- [x] `s` — select_regex — bound in `keydo_buffer_search` defaults (blocker 4 resolved)
- [x] `S` — split_selection — same
- [x] `Alt-s` — split_selection_on_newline — 🟢 no prompt needed
- [x] `K` / `Alt-K` — keep/remove_selections — bound in `keydo_buffer_search` defaults
- [ ] `Alt-o`/`Alt-i`/`Alt-p`/`Alt-n`/`Alt-a`/`Alt-I` — syntax-node selection — 🟡 blocker 6
- [x] `Alt-e` / `Alt-b` — move_parent_node_end/start — `keydo_core::object::move_to_node_boundary`; `MoveParentNode{End,Start}` in normal, `ExtendParentNode{End,Start}` in select.

## Mode changes (normal + select modes)

- [x] `i` — `InsertBefore` — insert before cursor / collapse
- [x] `a` — `AppendAfter` — append after cursor (previously named `InsertAfter`; renamed for Helix fidelity)
- [x] `I` — `InsertAtLineStart` — insert at first non-whitespace of each line; an empty line gets its computed indent (`Editor::insert_with_indent`)
- [x] `A` — `AppendAtLineEnd` — append one past last char of each line; an empty line gets its computed indent
- [x] `o` / `O` — `OpenBelow` / `OpenAbove` — indented by `IndentContext`, continuing line comments, count opens that many lines; leaving insert mode empties an opened line you have only deleted from, in the same undo step (`AutoIndent::take_ended`, as the editor settles); typing elsewhere empties it in that edit's step (`AutoIndent::trimming`)
- [x] `c` / `Alt-c` — `ChangeSelection` / `ChangeSelectionNoYank` — whole-line selections reopen an indented line above in the same undo step
- [x] `r` — replace_char — `Editor::replace_with_char` (point range + count → N graphemes → N copies; non-empty range → each char becomes one `ch`, length preserved, count ignored, selection stays); key-claim capture (matches the `f`/`t` pattern); bound in `EditorNormal` and `EditorSelect`; select mode stays.
- [x] `>` / `<` — indent / unindent — `Editor::indent` / `Editor::unindent` (with the buffer's resolved `Indentation`) wrap `keydo_core::movement::indent::{indent_unit, unindent_leading_chars}`; `IndentSelection`/`UnindentSelection` actions apply the count prefix and exit select mode only when the transaction was applied. Bound in `EditorNormal` and `EditorSelect`.
- [x] `=` — format_selections — `keydo_core_actions::indent::ReindentSelection`: tree-sitter reindent of the selected lines. LSP range formatting arrives with the formatter providers.
- [x] `J` / `Alt-J` — join_selections / join_selections_space — `Editor::join_selections`; drops leading whitespace and repeated comment tokens; a one-line selection joins the count prefix of lines below (Helix ignores the count).
- [x] `~` / `` ` `` / `A-` `` ` `` — switch_case / switch_to_lowercase / switch_to_uppercase — pure-fn transforms in `keydo_core::movement::case` (`Toggle`/`Upper`/`Lower`); `Editor::change_case` wraps them with the established `change_by_selection` + `apply_prepared_edit` pattern; `SwitchCase`/`SwitchToUppercase`/`SwitchToLowercase` actions bound in both `EditorNormal` and `EditorSelect`; select mode exits on apply (matches helix). Count prefixes are intentionally ignored, matching helix source (verified in `helix-term/src/commands.rs::switch_case_impl`).
- [x] `Ctrl-a` / `Ctrl-x` — increment / decrement (number under cursor) — `Editor::increment_number` (signed `i64` amount) wraps `keydo_core::movement::increment::integer`; `IncrementNumber`/`DecrementNumber` actions apply the count prefix (with sign) and exit select mode only when the transaction was actually applied. Bound in `EditorNormal` and `EditorSelect`.
- [ ] `Alt-u` / `Alt-U` — earlier / later (undo tree navigation) — 🟠 depends on history shape (TODO.md #6)
- [ ] `Alt-.` — repeat_last_motion — 🟠 needs last-motion memory slot; unblocked now that motions exist

## Bracket-line keys (`[` / `]` space)

- [x] `[ Space` / `] Space` — `InsertNewlineAbove` / `InsertNewlineBelow` — wraps new `Editor::insert_newline_above/below` methods; inserts the blank line **without moving the cursor** (matches helix's `add_newline_impl`, which applies `Transaction::change` without `with_selection`); one change per selection range (so multiple cursors on the same line produce multiple new blank lines, per helix issue #12448 / PR #12465); collapses the selection and exits select mode. Keymap parser uses capitalized `"Space"`.

## Insert-mode editing keys (Helix default keymap)

Currently only movement keys are bound in insert mode; Helix also binds these editing keys. All 🟡 unless noted.

- [x] `Backspace` — delete_char_backward — through `EditorView::edit`; leading whitespace deletes back to the previous indent stop. `Ctrl-h` / `Shift-Backspace` unbound.
- [ ] `Ctrl-d` / `Del` — delete_char_forward
- [ ] `Ctrl-w` / `Alt-Backspace` — delete_word_backward
- [ ] `Alt-d` / `Alt-Del` — delete_word_forward
- [ ] `Ctrl-u` — kill_to_line_start
- [ ] `Ctrl-k` — kill_to_line_end
- [ ] `Ctrl-s` — commit_undo_checkpoint
- [ ] `Ctrl-r` — insert_register (paste a named register at cursor)
- [x] `Tab` / `Shift-Tab` — `keydo_core_actions::indent::{SmartTab, InsertTab}`; snippet-session and completion-list bindings still lie over them.
- [x] `Enter` — insert_newline — through `EditorView::edit` (`IndentContext::insert_newline`): computed indent, trailing-whitespace trim, pair split, comment continuation. `Ctrl-j` unbound.

Out of scope for this plugin (edits, not movement): `Ctrl-c` (toggle comments), `select_regex`'s edit cousins, yank/paste/registers, undo (`u` — TODO.md #6).

---

## Suggested attack order

1. ~~**🟢 batch, no blockers**~~ — DONE (this was the first PR; all entries shipped).
2. ~~**View mode** (`z`)~~ — DONE (`align_on_next_render` + `scroll_view`).
3. ~~**Select mode** (`v`)~~ — DONE (blocker 3 resolved).
4. ~~**Pending-char input** (`f`/`t`/`F`/`T`)~~ — DONE via the key-claim mechanism (blocker 2).
5. ~~**Count prefixes** (`G`, `g|`, `3w`)~~ — DONE (blocker 1).
6. ~~**mm bracket-scan fallback**~~ — DONE (plaintext depth-counting port; TS-aware version still behind blocker 6).
7. ~~**Prompt UI** (`s`/`S`/`K`)~~ — DONE in `keydo_buffer_search` (blocker 4).
8. **Next cheap wins** (still 🟢 or one-editor-method 🟡):
   - ~~`r` — one new `Editor::replace_with_char` method + action~~ — DONE
   - ~~`~` / `` ` `` / `A-` `` ` `` — one new `Editor::change_case` method + three actions~~ — DONE
   - ~~`Ctrl-a` / `Ctrl-x` — one new `Editor::increment_number` method + two actions~~ — DONE
   - ~~`>` / `<` — one new `Editor::indent` / `unindent` method + two actions~~ — DONE
   - Insert-mode editing keys (`Ctrl-h` / `Ctrl-w` / `Ctrl-u` / `Ctrl-k` / etc.) — each maps to an existing transaction primitive; pure binding work
9. **Independent infra projects** (pick by appetite):
   - Jumplist (`Ctrl-i`/`Ctrl-o`, `ga`, `gm`, `g.`) — blocker 5
   - `Alt-.` repeat-last-motion — new memory slot
   - ~~`gw` goto_word — overlay/decoration UI~~ — DONE (`keydo_flash`)
   - Sticky `Z` view mode — sticky minor modes in keymap layer
10. **TS navigation** (blocker 6): all unimpaired `[f`/`]f`/`[t`/`]t`/`[a`/`]a`/`[c`/`]c`/`[T`/`]T` + syntax-node selection (`Alt-o`/`Alt-i`/`Alt-p`/`Alt-n`/`Alt-a`/`Alt-I`/`Alt-e`/`Alt-b`).

Not feasible until their subsystems exist: LSP gotos/diagnostics, VCS change motions.
