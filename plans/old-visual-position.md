# Persist the visual column across vertical movement

> Fixes `TODO.md` item **#4**: *Persist the visual column across vertical movement -- Range.old_visual_position exists (vendored from helix) but movement::move_vertically never sets/reads it, so j/k through a line shorter than your column permanently clamps the column. Port helix's old_visual_position handling.*

## Goal

Replace keydo's text-line-only `movement::move_vertically` with the visual-line + sticky-column port from helix, while preserving the current behavior of `gj`/`gk` as a textual line jump. After the change:

- `j`/`k` (and `Down`/`Up`) move the cursor to the same **visual column** on the target line, clamping only when the target line is shorter than the column and restoring the column when a wider line is reached again.
- `gj`/`gk` keep their current text-line behavior (cursor clamps to the target line's length every jump).
- The fix is exercised on every binding that calls the movement (`move_line_*`, `move_half_page_*`, `move_page_*`, `Ctrl-d`/`Ctrl-u`/`Ctrl-f`/`Ctrl-b`/`PageUp`/`PageDown`, `z`-prefixed scroll/page variants, `Alt-Arrow` siblings, the matching extend variants in `EditorSelect`, and the `j`/`k` keys themselves).
- Soft-wrap, when enabled, treats a soft-wrapped logical line as one row only when using `j`/`k` (`move_visual_line_*`), and skips to the next logical line on `gj`/`gk`.

## Context

Keydo's `crates/keydo_core/src/movement.rs::move_vertically` was ported from helix-core but predates the sticky-column commit. The vendored helix already exposes `Range.old_visual_position: Option<(u32, u32)>` (`crates/keydo_core/src/selection.rs:68`), but `move_vertically` ignores it: the function tracks the column as a plain `usize` and clamps every jump (`target_start + col.min(target_len)`). The result is the helix-style sticky column never engages — once `j`/`k` hits a short line, the column is permanently clamped until the user manually moves horizontally.

Helix's `movement.rs` reads and writes `old_visual_position` on every vertical jump, and uses `visual_offset_from_block` / `char_idx_at_visual_block_offset` (both already vendored in `crates/keydo_core/src/position.rs`) to convert between char positions and visual rows/cols. The fix is to mirror that behavior in keydo, then wire the new function through the editor wrappers and the plugin's keymap so `j`/`k` get it while `gj`/`gk` keep their textual semantics.

Both `helix-movement-checklist.md` and `TODO.md` call this out explicitly; the checklist also notes the broader "visual-line movement" gap, but the soft-wrap half is out of scope here.

## Hard Requirements

1. `j`/`k`/`Down`/`Up` (normal mode) and their `EditorSelect` extend counterparts preserve the visual column across shorter lines using `Range.old_visual_position`.
2. `gj`/`gk` (and `g`-prefixed equivalents in select mode) honor the same sticky-column rule as `j`/`k` — the cursor remembers the requested column and restores it on wider target lines. The difference between the two bindings is **soft-wrap awareness**: `j`/`k` count visual rows (so a soft-wrapped continuation is its own row); `gj`/`gk` always count one logical line per jump regardless of soft-wrap.
3. The pure function in `keydo_core::movement::vertical` is a single `move_vertically(slice, range, dir, count, behaviour, &TextFormat, &mut TextAnnotations, mode)` that returns a `Range` with `old_visual_position` populated; `mode` selects between text-line (`Textual`) and visual-line (`Visual`) counting.
4. Soft-wrap on: `j`/`k` use `Visual` mode and `char_idx_at_visual_offset`, so a vertical jump moves by the requested visual-row delta through any soft-wrap boundary. `gj`/`gk` use `Textual` mode and stay on logical lines.
5. Soft-wrap off: `Visual` mode delegates to the same `Textual` code path (visual rows and logical lines coincide).
6. Horizontal movement, goto-line-start/end, goto-column, word motions, and `Range::map` continue to clear `old_visual_position`. This is already what `put_cursor`/`Range::new` do, so no extra plumbing is needed; the new vertical movement must set it explicitly after each call.
7. `Editor::move_vertical(count, dir, mode, behaviour, config)` accepts a `&EditorConfig` parameter and builds the `TextFormat` and `TextAnnotations` from editor state (matching the pattern in `goto_window`, `scroll_view`, `align_view_middle`).
8. When `last_area` is `None` (e.g. before the first render), `Editor::move_vertical` falls back to `TextFormat::default()` so the action is still well-defined.
9. All current movement tests (`crates/keydo_core/src/movement::tests`) keep passing with the new signatures. New tests cover: sticky-column restoration across a single shorter line, multi-jump chains (j, j, j from a wider starting line to a shorter then a wider), backwards jumps restoring the column, count-prefixed jumps (e.g. `3j` then `k` from a clamped position), behavior at the last line, and soft-wrap interaction for `Visual` mode.

## Success Criteria

1. `mise run //:check` passes from a clean tree (workspace + `example_config` + every plugin).
2. `mise test` passes (`cargo test` across the workspace, `example_config`, and all plugins).
3. A focused unit test demonstrates the TODO's reproducer:
   - Input: `"hello\nhi\nworld\n"`, cursor at char 3 (second `l` of `hello`), three `j` presses.
   - Output: lands on the `w` of `world` (line 2, col 3) — column preserved across the shorter `hi` line.
4. A second focused unit test mirrors helix's `vertical_moves_jumping_column` (wider→shorter→wider line pattern with `Multiline`/`text sample`/`which`/`is merely alphabetic`).
5. A unit test confirms `move_vertically` with `Textual` mode (`gj`/`gk`) clamps the cursor to the target line on shorter targets but **preserves** the sticky column across jumps (matching helix); the only behavior it does not match `Visual` mode on is soft-wrap awareness, exercised separately by the soft-wrap tests.
6. `Editor::move_vertical` round-trip tests against a small `Editor` fixture using the existing `editor(...)` helper, for both `Textual` and `Visual` modes.
7. `helix-movement-checklist.md` is updated to mark `j`/`k`/`Down`/`Up` (both `Move` and `Extend` flavors) as fully done and `gj`/`gk` as the textual counterpart.
8. `TODO.md` item #4 is removed.

## Out of Scope

- A custom pure `move_vertically_textual` function: `gj`/`gk` will keep using the same `move_vertically` as `j`/`k` but the textual behavior (no soft-wrap awareness) is already what `move_vertically` does in helix. We do not need to add a third function for it. The "textual vs visual" distinction at the call site comes from which editor wrapper we invoke (`move_line_*` vs `move_visual_line_*`).
- Soft-wrap-aware `goto_window` / `align_view_middle` (already implemented, no change).
- `Alt-↑`/`Alt-↓` syntax-tree selection (separate TODO #6).
- Adding new test plugins or new files under `plugins/`.
- Performance optimization (the visual-aware path is O(line length); current text-line path is O(1). For typical files the difference is negligible and matches helix).

## Design

### 1. `crates/keydo_core/src/movement.rs`

Replace the body of `move_vertically` with the helix-faithful version. New signature:

```rust
pub fn move_vertically(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range
```

Algorithm (mirrors `helix-core/src/movement.rs:move_vertically`):

1. Early-return `range` if `count == 0`.
2. `annotations.clear_line_annotations()` so virtual text lines don't trap the cursor.
3. Compute the cursor's current visual position via `visual_offset_from_block(slice, line_start, pos, text_fmt, annotations).0`. This is `(visual_row, visual_col)` measured from the start of the text line (since soft-wrap is off for the current helix-test path, visual_row is always 0 within a single text line, but we treat it generally).
4. Resolve the target `(row, col)`:
   - If `range.old_visual_position` is `Some((row, col))`, use it.
   - Otherwise, use `(visual_pos.row, visual_pos.col)`.
   - Clamp `row` to `>= visual_pos.row` so we never go up past where we are.
5. Compute the new line index: `line_idx.saturating_add(count)` (forward) or `line_idx.saturating_sub(count)` (backward).
6. Slice off the line-ending from the target line (matching helix's trick to prevent `char_idx_at_visual_block_offset` from spilling into the next block). Use `prev_grapheme_boundary(slice, slice.line_to_char(new_line_idx + 1))` as the slice end.
7. Use `char_idx_at_visual_block_offset(target_line, new_line_start, row, col, text_fmt, annotations)` to land at the desired column. This is the keydo equivalent of helix's `char_idx_at_visual_block_offset`.
8. Special-case: when `behaviour == Extend` and the target line is empty, return `range` unchanged (helix's "avoid extending into a blank line" guard).
9. Call `range.put_cursor(slice, new_pos, extend)` to produce the new range, then set `old_visual_position = Some((row, col))` on the result.

Add a sibling function:

```rust
pub fn move_vertically_visual(
    slice: RopeSlice,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
    text_fmt: &TextFormat,
    annotations: &mut TextAnnotations,
) -> Range
```

which mirrors helix's `move_vertically_visual`: when `text_fmt.soft_wrap` is `false`, just delegate to `move_vertically`; otherwise, use `char_idx_at_visual_offset` (visual-row-offset aware) instead of `char_idx_at_visual_block_offset`, and reset the stored visual row to `0` on every jump (the "block" coordinate system for soft-wrap jumps).

### 2. `crates/keydo_core/src/tui/widget/editor/builtin_movements.rs`

Change `Editor::move_line_up`/`move_line_down` to take `&EditorConfig`:

```rust
pub fn move_line_up(&mut self, count: u16, behaviour: Movement, config: &EditorConfig)
pub fn move_line_down(&mut self, count: u16, behaviour: Movement, config: &EditorConfig)
```

Both delegate to `movement::move_vertically(slice, range, dir, count, behaviour, &text_fmt, &mut annotations)`. The body mirrors `goto_window` (lines 237–290) but iterates ranges manually because `Selection::transform`'s `FnMut(Range) -> Range` signature can't carry a `&mut TextAnnotations`:

```rust
let buffer_guard = self.document.buffer.read();
let slice = buffer_guard.rope.slice(..);
let text_fmt = match self.document.state.last_area {
    Some(area) => TextFormat::for_buffer(&buffer_guard, config, area.width, None),
    None => TextFormat::default(),
};
let ranges: SmallVec<[Range; 1]> = self
    .document
    .selection
    .ranges()
    .iter()
    .map(|range| {
        // Fresh annotations per range so a multi-range selection can't leak
        // state (e.g. cleared line annotations) between cursors. An empty
        // `TextAnnotations` is essentially free to construct, so cloning per
        // range is cheaper than threading a shared `&mut` through `transform`.
        let mut annotations = TextAnnotations::default();
        movement::move_vertically(
            slice,
            *range,
            dir,
            count as usize,
            behaviour,
            &text_fmt,
            &mut annotations,
        )
    })
    .collect();
let primary_index = self.document.selection.primary_index();
drop(buffer_guard);
self.document.selection = Selection::new(ranges, primary_index);
```

Add new wrappers:

```rust
pub fn move_visual_line_up(&mut self, count: u16, behaviour: Movement, config: &EditorConfig)
pub fn move_visual_line_down(&mut self, count: u16, behaviour: Movement, config: &EditorConfig)
```

identical to `move_line_*` but calling `movement::move_vertically_visual`. These are what `j`/`k` bind to. To avoid duplicating the iteration logic across the four methods, factor it into a private helper:

```rust
fn vertical_motion<F>(&mut self, dir: Direction, count: u16, behaviour: Movement, config: &EditorConfig, motion: F)
where
    F: Fn(RopeSlice<'_>, Range, Direction, usize, Movement, &TextFormat, &mut TextAnnotations) -> Range,
{
    // ... same body as move_line_* but invoking `motion(...)` per range.
}
```

Then `move_line_down` passes `movement::move_vertically`, `move_visual_line_down` passes `movement::move_vertically_visual`, etc.

Update the existing helpers (`move_half_page_*`, `move_page_*`) to forward the new `config` parameter through.

### 3. `plugins/keydo_helix_movement/src/actions/movement.rs`

Update `MoveLineUp`/`MoveLineDown` to pass `&ctx.config().editor`:

```rust
editor_action!(
    MoveLineUp,
    "keydo_helix_movement.move_line_up",
    "Move Line Up",
    "Move the cursor up by one line (textual; column is clamped).",
    "Movement",
    |editor, ctx| editor.move_line_up(count(ctx), Movement::Move, &ctx.config().editor)
);
```

Add four new actions:

```rust
editor_action!(
    MoveVisualLineUp,
    "keydo_helix_movement.move_visual_line_up",
    "Move Visual Line Up",
    "Move the cursor up by one visual line, preserving the column across shorter lines.",
    "Movement",
    |editor, ctx| editor.move_visual_line_up(count(ctx), Movement::Move, &ctx.config().editor)
);

editor_action!(
    MoveVisualLineDown,
    "keydo_helix_movement.move_visual_line_down",
    "Move Visual Line Down",
    "Move the cursor down by one visual line, preserving the column across shorter lines.",
    "Movement",
    |editor, ctx| editor.move_visual_line_down(count(ctx), Movement::Move, &ctx.config().editor)
);
```

### 4. `plugins/keydo_helix_movement/src/actions/extend.rs`

Update `ExtendLineUp`/`ExtendLineDown` to pass `&ctx.config().editor`. Add `ExtendVisualLineUp`/`ExtendVisualLineDown` mirroring the move variants but using `Movement::Extend`.

### 5. `plugins/keydo_helix_movement/src/lib.rs`

Re-bind:

- Normal mode:
  - `k`/`Up` → `MoveVisualLineUp` (was `MoveLineUp`)
  - `j`/`Down` → `MoveVisualLineDown` (was `MoveLineDown`)
  - `g k` → `MoveLineUp` (textual, unchanged)
  - `g j` → `MoveLineDown` (textual, unchanged)
- Select mode:
  - `k`/`Up` → `ExtendVisualLineUp` (was `ExtendLineUp`)
  - `j`/`Down` → `ExtendVisualLineDown` (was `ExtendLineDown`)
  - `g k`/`g j` → `ExtendLineUp`/`ExtendLineDown` (textual, unchanged)

All other bindings that go through `Editor::move_line_*` (page-up/down, half-page-up/down, `z`-prefixed scroll/page/half-page) keep their current action IDs — the wrappers just take a new `config` parameter.

### 6. `crates/keydo_core/src/movement.rs` tests

Update existing tests (`vertical_move_clamps_column_to_shorter_line`, `vertical_move_clamps_at_last_line`, the three call sites in `#[cfg(test)] mod tests`) to pass `&TextFormat::default()` and `&mut TextAnnotations::default()` to the renamed `move_vertically`.

Add new tests covering:

- **Sticky-column restoration**: `"abcd\nefg\nwrs"`, cursor at char 4, `move_vertically(Forward, 1)` → line 1 col 3 (clamps). `move_vertically(Forward, 1)` → line 2 col 3 (restores). Mirrors `helix-core/src/movement.rs::test::test_vertical_move` + `vertical_moves_jumping_column`.
- **Sticky-column backwards**: same fixture, jump forward 2 then backward 1 should restore the wider-line column.
- **Sticky-column across long jumps**: `MULTILINE_SAMPLE` (matches helix's test exactly).
- **gj/gk textual path**: a separate test that calls `move_vertically` with `soft_wrap=false` and `tab_width=4` and asserts the column clamps on every jump (matching the existing `vertical_move_clamps_column_to_shorter_line` semantics — we keep that behavior intact, just routed through the visual-aware path; `move_vertically` clamps via `char_idx_at_visual_block_offset` returning the line-end when `col > line_len`).
- **`old_visual_position` cleared by horizontal**: cursor at line 0 col 8 (after sticky column), `move_horizontally(Forward, 1)`, then `move_vertically` should NOT use the stale sticky column.
- **`move_vertically_visual` no-op on soft-wrap off**: asserts `move_vertically_visual(slice, range, dir, count, behaviour, &TextFormat::default(), &mut annotations) == move_vertically(...)` for a few fixtures.
- **Extend behavior**: `Movement::Extend` on a non-empty target line extends the selection (anchor preserved) and sets `old_visual_position`.

### 7. `crates/keydo_core/src/tui/widget/editor/builtin_movements.rs` tests

Add an `editor(...)`-based test that:

- Builds a 5-line buffer with mixed widths (`"a\nbb\nccc\nbb\na\n"`).
- Sets the cursor at line 0 col 0, calls `move_visual_line_down(3, Move, &config)`, asserts the cursor lands at line 3 col 0 (preserved across the `bb` lines).
- Then calls `move_visual_line_down(1, Move, &config)` and asserts it lands at line 4 col 0.
- Confirms `move_line_down(3, Move, &config)` clamps to the shortest line (col 0 here, so just visual confirmation).
- Confirms `extend_visual_line_*` extends rather than moves.

### 8. Docs

- `plans/helix-movement-checklist.md`: change the `j`/`k` lines to `[x]` without the ⚠️ note (per the checklist's convention). Add the visual-line sub-note that soft-wrap support is partial (matches helix).
- `TODO.md`: remove item #4.

## Resolved Decisions

1. **`&mut TextAnnotations` lifetime across `Selection::transform`**: `transform` takes `FnMut(Range) -> Range`, which can't carry a `&mut`. Resolution: iterate ranges manually (Section 2 above) and build the new selection via `Selection::new(ranges, primary_index)`. Fresh `TextAnnotations` per range keeps the multi-range case isolated.

2. **Should `move_line_up/down` (the `gj`/`gk` action) reset `old_visual_position` on every call?** Yes — `move_vertically` always writes it after each jump, so the column memory is preserved even on the textual path. The "textual" part of `gj`/`gk` is only the soft-wrap behavior (which `move_vertically` doesn't handle); the sticky-column is still active. This matches helix's behavior.

3. **`Range::new` clears `old_visual_position`** — but `flip()` preserves it. This means a selection that's flipped (head before anchor) before a vertical jump will keep its sticky column. That's fine and matches helix; documenting it in a code comment is enough.

## Acceptance Checklist (for the PR description)

- [ ] `cargo check` via `mise run //:check` from the worktree passes.
- [ ] `cargo test` via `mise test` passes (all crates, configs, plugins).
- [ ] `cargo clippy --all-targets --all-features` reports no new lints.
- [ ] `cargo fmt --check` is clean.
- [ ] No `TODO`/`FIXME` markers left in the diff for this change.
- [ ] `helix-movement-checklist.md` and `TODO.md` updated.
- [ ] At least one new test in `movement.rs` exercises the TODO's reproducer verbatim.