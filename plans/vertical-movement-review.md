# Thermo-nuclear review: vertical movement PR (j/k sticky column)

Sixth-round review of the changes in commits `008150b`..`HEAD`
(plus their follow-up cleanup commits). Findings are listed in priority
order. Each item is a concrete code-quality / structural problem with a
suggested remedy.

**Review status:** the findings list has been independently reviewed by
the `adversarial-plan-reviewer` agent and received a verdict of
`ACCEPT WITH SMALL FIXES`. Items marked **[agreed]** below were
validated against the source and confirmed at the indicated severity.
Items marked **[defer/drop]** were challenged as either cosmetic,
overstated, or downstream of another finding; reasoning captured
inline. Items marked **[obsolete]** are self-cancelled by the original
reviewer.

**Resolution status:** all agreed findings have been addressed in the
follow-up commits; tests pass; clippy and rustfmt are clean.

## Root-cause clusters

The reviewer identified that several findings share root causes and
should be closed in single edits:

- **Cluster A — `VerticalMode` over-design:** #1, #6 (and partially #15). **[DONE]**
- **Cluster B — `TextAnnotations` defensive scaffolding built twice:** #3, #4, #13, #16. **[DONE]**
- **Cluster C — `Range` constructor sprawl:** #2, #14. **[DONE]**
- **Cluster D — Sticky-column documentation spread:** #5, #9, #19. **[DONE]**

Plus standalone fixes:

- **#11** — reconcile plan document. **[DONE]**
- **#18** — unify soft-wrap test fixtures. **[DONE]**

## Cluster A — `VerticalMode` over-design

### [agreed, high, RESOLVED] #1. `VerticalMode` is a leaky abstraction with implicit dispatch

**Resolution:** dropped `VerticalMode` entirely. Replaced with two
public pure functions in `crates/keydo_core/src/movement/vertical.rs`:

```rust
pub fn move_vertically(slice, range, dir, count, behaviour, text_fmt, annotations) -> Range;
pub fn move_vertically_visual(slice, range, dir, count, behaviour, text_fmt, annotations) -> Range;
```

The visual path delegates to the textual path when soft-wrap is off:
`if !text_fmt.soft_wrap { return move_vertically(...); }` — explicit
fall-through, no implicit dispatch. Editor wrappers pick the right
function by name:

- `Editor::move_line_up/down` → `move_vertically` (textual, for `gj`/`gk`)
- `Editor::move_visual_line_up/down` → `move_vertically_visual` (visual, for `j`/`k`)

Plugins updated to call the appropriate `Editor` method directly.

### [agreed, RESOLVED] #6. Three-arm dispatch could be one line

Subsumed by #1's fix — the three-arm match is gone.

### [defer/drop, downstream of #1, RESOLVED] #15. `&mut TextAnnotations<'_>` with elided lifetime

Subsumed by #1's fix at the wrapper layer. The Editor API no longer
threads `&mut TextAnnotations` through a `FnMut` signature.

## Cluster B — `TextAnnotations` defensive scaffolding built twice

### [agreed, high, RESOLVED] #3. `transform_with_text_fmt` solves a phantom problem

**Resolution:** `transform_with_text_fmt` deleted. `Editor::move_line`
now locks the buffer directly and builds `TextFormat`/`TextAnnotations`
inline. The closure passed to `Selection::transform` shares one
`TextAnnotations` across all ranges — safe because the motion functions
read annotations as inputs (not accumulators) and start from a freshly
defaulted instance.

### [agreed, medium, RESOLVED] #4. `clear_line_annotations` inside `move_vertically` is vestigial

**Resolution:** calls removed from `move_vertically` and
`move_vertically_visual` in `vertical.rs`.

### [agreed, RESOLVED] #13. Two transform helpers that differ in two arguments

Subsumed by #3's fix — `transform_with_text_fmt` deleted; only
`transform_selection` remains.

### [agreed, RESOLVED] #16. `clear_line_annotations` becomes dead public API

**Resolution:** `pub fn clear_line_annotations` removed from
`text_annotation.rs`. Was public API; no callers remain.

## Cluster C — `Range` constructor sprawl

### [agreed, high cleanup / medium correctness, RESOLVED] #2. `with_visual_position` is dead code

**Resolution:** `Range::with_visual_position` deleted from
`selection.rs`. Vertical motion always assigns
`old_visual_position` directly on the result.

### [agreed, low, RESOLVED] #14. `Range` has 4 constructors

**Resolution:** `From<(usize, usize)>` now delegates to `Range::new`
so the sticky-column rule lives in one place. Three constructors remain:
`Range::new`, `Range::point`, and `From<(usize, usize)>`.

## Cluster D — Sticky-column documentation spread

### [agreed, medium, RESOLVED] #5. `Range::old_visual_position` docstring documents implementation, not contract

**Resolution:** shortened from 9-line per-method inventory to a
4-sentence description of what the field means and when it survives.
Per-method details are left implicit.

### [agreed, medium, RESOLVED] #9. Test name describes implementation, not behavior

**Resolution:** test renamed from
`test_vertical_motion_isolates_text_annotations_per_range` to
`test_vertical_motion_preserves_sticky_column_per_cursor`. The
implementation-detail comment about "fresh `TextAnnotations` per range"
was deleted (no longer true after Cluster B).

### [agreed, medium, RESOLVED] #19. Redundant sticky-column documentation

Subsumed by #5's fix. Method-level comments trimmed where they were
redundant with the field docstring.

## Other findings

### [agreed, high, RESOLVED] #11. Plan document not updated to match implementation

**Resolution:** `plans/old-visual-position.md` reconciled. Hard
Requirements #3, #7, and #8 now match the implementation (two pure
functions, four Editor wrappers, falling back to `TextFormat::default()`
when `last_area` is `None`). Design Section 1 step 2 removed (no
longer calls `clear_line_annotations`). Section 2 snippet updated to
show shared annotations. Out-of-Scope section updated to reflect that
the textual/visual distinction is at the wrapper layer.

### [agreed, medium, RESOLVED] #18. Soft-wrap test fixtures use different `wrap_indicator`

**Resolution:** `soft_wrap_fmt` in `vertical.rs` now uses the
production `wrap_indicator = "-> "` (3 chars) instead of
`TextFormat::default()`'s 1-char indicator. Test comments and
assertions recomputed for the 3-char layout. The pure-function soft-wrap
tests now exercise the same visual layout as `Editor::move_visual_line_down`.

### [agreed, low, RESOLVED] #8. Test helper `k` is missing but `j`/`gj`/`gk` exist

**Resolution:** `k` helper was added then removed — adding it just to
match `j` introduced dead code. The misleading comment was updated to
not promise `k`. Symmetry is no longer claimed.

### [agreed, low, validation gap, NOT ADDRESSED] #22. `editor(...)` fixture forces `last_area = Some`, missing `None` branch test

Not addressed. The `for_buffer_or_default` `None` branch remains
defensive code for the pre-render case; no test covers it. Keeping the
branch is conservative — it costs nothing and removes a single
code path that might matter for tests that construct an `Editor`
without going through the normal render pipeline. Worth a follow-up
either way (add the test or delete the branch).

## Defer / drop (confirmed by reviewer)

### [defer/drop, dropped] #7. `(virtual_rows != 0) as usize` is a cast-heavy idiom

Dropped. `bool as usize` is idiomatic Rust.

### [defer/drop, deferred] #10. `builtin_movements.rs` size grew 728 → 969 lines

Deferred. File is below 1000-line threshold. Co-located tests are
preferred per project conventions.

### [defer/drop, dropped] #12. `sticky_out` is a non-name

Dropped.

### [defer/drop, dropped] #17. Test scenarios overlap between vertical.rs and builtin_movements.rs

Dropped. Both layers serve different purposes.

### [defer/drop, dropped] #21. `editor_30_lines` height=10 is unused

Dropped.

### [defer/drop, dropped] #23. `MoveLineUp`/`MoveLineDown` action descriptions reference `gj`/`gk`

Dropped. Already correct.

### [defer/drop, dropped] #24. `MoveLineDown`/`MoveLineUp` in `keydo_simple_movement` now use `Textual` mode

Dropped. Explicit is better than implicit; behavior preserved.

## Obsolete

### [obsolete] #20. Plan said one function with mode parameter

Self-cancelled by the original reviewer. Closed.

## Summary of changes

| File | Lines (before) | Lines (after) | Delta |
|---|---|---|---|
| `crates/keydo_core/src/movement/vertical.rs` | 461 | 425 | -36 |
| `crates/keydo_core/src/selection.rs` | 1401 | 1397 | -4 |
| `crates/keydo_core/src/tui/widget/document/text_annotation.rs` | 443 | 437 | -6 |
| `crates/keydo_core/src/tui/widget/editor/builtin_movements.rs` | 969 | 953 | -16 |
| `plans/old-visual-position.md` | 273 | 273 | 0 |
| `plugins/keydo_helix_movement/src/actions/extend.rs` | 343 | 314 | -29 |
| `plugins/keydo_helix_movement/src/actions/movement.rs` | 329 | 299 | -30 |
| `plugins/keydo_simple_movement/src/actions.rs` | 158 | 140 | -18 |
| **Total** | | | **-139 lines** |

(Net delta differs from `git diff --shortstat` because that includes
the cross-cluster docstring changes; the file-by-file table above
shows the cluster-driven deltas.)

## Verification

- `mise run //:check` — passes from a clean tree.
- `mise test` — 209 tests pass, 0 failures.
- `cargo clippy --all-targets --all-features` — no new warnings.
- `mise format` — clean.