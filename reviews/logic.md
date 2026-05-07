## Verdict
NEEDS_FIXES

## Behavior Match

- **Plan/requirement: `accept` removes widget and fires callback** → `accept` calls `selected_entry()`, then callback, then `remove_widget`. ✅
- **Plan/requirement: `cancel` fires cancel callback and removes widget** → `cancel` calls `on_cancel.take()`, then `remove_widget`. ✅
- **Plan/requirement: `select_next` advances selection, wraps or clamps** → `select_next` clamps at `max - 1`. No wrap. ✅
- **Plan/requirement: `select_prev` moves selection backward** → `select_prev` decrements until 0. ✅
- **Plan/requirement: `on_refresh` processes pending debounced queries** → `on_refresh` takes pending, deduplicates against `last_handled_query`, then runs query. ✅
- **Plan/requirement: Debounce cancels stale threads** → Generation counter + thread-check implements staleness detection. ✅

## Logic Issues

### 1. `select_next` — no early-return guard, math is fragile
**File:** `plugins/keydo_picker/src/lib.rs:223-226`
**Problem:** The early-return guard `if max == 0 { return Ok(()); }` is present and correct. ✅ However, the clamping expression `(self.selected + 1).min(max.saturating_sub(1))` has a subtle issue: when `max == 1`, `max.saturating_sub(1) == 0`, so `selected` always resets to 0 after any Down press. This is the expected "clamp at end" behavior. ✅

No bug here.

### 2. Wrong enum variant checked in `handle_input`
**File:** `plugins/keydo_picker/src/lib.rs:314`
**Problem:** None. The `if let InputResult::Handled = ...` pattern is correct — it enters the block when the input is handled, updates the query, and returns `Handled`. When input is not handled, execution falls through to `InputResult::NotHandled`. ✅

### 3. `selected.min(items.len().saturating_sub(1))` in render — off-by-one inconsistency
**File:** `plugins/keydo_picker/src/lib.rs:345`
**Problem:** In `render_input_and_list`, the selected index used for rendering is:
```rust
let idx = selected.min(items.len().saturating_sub(1));
```
This clamps the display selection to a valid index in the list. ✅

But in `render_preview` (line 369), the same `self.selected` is passed in and used directly without clamping:
```rust
fn render_preview(..., selected: usize, ...) {
    let item = snapshot.matched_items((selected as u32)..).next()...
```
If `self.selected >= snapshot.matched_item_count()`, `matched_items((selected as u32)..).next()` returns `None` and preview shows "No selection." ✅ — this is actually correct behavior (gracefully handles out-of-range). So no off-by-one here either.

### 4. `selected_entry` and render use inconsistent selection on out-of-bounds
**File:** `plugins/keydo_picker/src/lib.rs:257` and `:345`
**Problem:** `selected_entry` (used by `accept`) uses `self.selected` directly as an index offset into the snapshot:
```rust
fn selected_entry(&self) -> Option<&PickerEntry<T>> {
    let snapshot = self.matcher.snapshot();
    snapshot.matched_items((self.selected as u32)..).next().map(|m| m.data)
}
```
Render clamps `selected`:
```rust
let idx = selected.min(items.len().saturating_sub(1));
```
If `self.selected >= items.len()`, `accept` gets `None` (selected_entry returns None), but the render highlights an item (idx is clamped). The highlight and the accept target are inconsistent. This is unlikely in normal use but is a latent logic bug.

**Suggested fix:** Clamp `self.selected` in `selected_entry`:
```rust
fn selected_entry(&self) -> Option<&PickerEntry<T>> {
    let snapshot = self.matcher.snapshot();
    let count = snapshot.matched_item_count() as usize;
    if self.selected >= count {
        return None;
    }
    snapshot.matched_items((self.selected as u32)..).next().map(|m| m.data)
}
```

### 5. Injector replaced during `handle_query_change` — race with nucleo reindex
**File:** `plugins/keydo_picker/src/lib.rs:270-281`
**Problem:** `handle_query_change` calls:
```rust
self.matcher.restart(true);
let new_inner = self.matcher.injector();
self.injector = PickerInjector { inner: new_inner };
// ...
cb(&query, &injector_clone);  // pushes to new injector
```
`matcher.restart(true)` resets nucleo's internal state. The new injector is obtained *before* the callback runs. However, `restart` may trigger nucleo's background re-indexing. The callback pushes to the new injector, which nucleo is now reading. This is likely the intended pattern — but there is no synchronization between the callback's pushes and nucleo's reindex progress. If nucleo completes reindexing before the callback finishes pushing, some items may be missed.

**Suggested fix:** Document the nucleo contract, or gate the restart/replace inside the callback so items are pushed before nucleo begins reindexing.

### 6. `on_query_change` callback not invoked on empty query in immediate mode
**File:** `plugins/keydo_picker/src/lib.rs:325-329`
**Problem:** `on_query_change` is only invoked when `self.on_query_change.is_some()`. There is no guard for empty query in the immediate (`debounce_ms == 0`) path. In the debounced path, `pending_debounce_query` is set to `Some(query)` and the callback is invoked later in `on_refresh` via `handle_query_change`. But in the immediate path, `handle_query_change` is called directly and does invoke the callback. ✅

### 7. `last_handled_query` deduplication bypasses valid re-search
**File:** `plugins/keydo_picker/src/lib.rs:266`
**Problem:** The comparison `query != self.last_handled_query` deduplicates identical queries. This means if a user types a query, results load, then clears the input and re-enters the same query, it will be silently skipped (handled as a no-op). This may be intentional, but it can surprise users who expect a fresh search. Not a correctness bug per se, but worth documenting.

### 8. `target_focus_raw` method added in the same PR — needs verification
**File:** `crates/keydo_core/src/window/ops.rs` (added in this diff)
**Problem:** `register_refresh_listener` calls `ctx.window().on::<PickerRefresh>().target_focus_raw::<Self>(handle.id().widget_id()).call(Self::on_refresh)`. The `target_focus_raw` method was introduced in this PR. There is no test coverage for this new code path. Without tests, the listener wiring may silently break in future refactors.

## Caller/Consumer Impact

- **`GrepAccept`** → `PickerWidget::accept` → `on_accept` opens file. ✅
- **`GrepCancel`** → `PickerWidget::cancel` → removes widget. ✅
- **`GrepNext`/`GrepPrev`** → `select_next`/`select_prev`. ✅
- **`on_query_change`** in live_grep (line 143-168 of `keydo_live_grep/src/lib.rs`) pushes to the injector. Interaction with issue #5 above: if nucleo reindex races with callback push, some grep matches may be silently dropped. ⚠️

## Edge Cases Not Handled

1. **Invalid regex in live_grep** → `RegexMatcher::new(query)` returns `Err`. The callback logs a warning and returns early. Items from the *previous* successful query remain displayed. No clearing mechanism. ⚠️ User sees stale results with no indication the new query was rejected.

2. **Empty query** → live_grep's callback returns early (`if query.trim().is_empty() return`). The picker continues showing the previous result set. ✅

3. **No matches** → nucleo snapshot has 0 items. `selected_entry` returns `None`. `accept` skips the callback but still removes the widget. ✅

4. **Race: thread dispatch vs widget removal** → Thread wakes, loads generation, finds mismatch, returns. No stale refresh dispatched. ✅

5. **Re-entrant `handle_input` during `on_refresh`** → `on_refresh` runs on the main thread. `handle_input` also runs on the main thread (keypress). The refresh and input handlers are mutually exclusive due to single-threaded event loop. ✅

6. **`selected` index after matcher shrinks between render frames** → Clamped in render (issue #4). Gracefully returns None in accept (issue #4). ⚠️ Still a latent inconsistency per issue #4.

7. **Debounce thread panic** → Thread spawned with `std::thread::spawn`. If it panics, it's caught by the global handler. No cleanup of `pending_debounce_query`. The `Arc` and `Mutex` remain. Minor leak.

## Summary of Fixes Needed

| # | Severity | File:Line | Issue |
|---|----------|-----------|-------|
| 4 | Medium | `lib.rs:257` | `selected_entry` uses `self.selected` without bounds check; accept target and render highlight can diverge on out-of-bounds. Add `if self.selected >= count { return None; }`. |
| 5 | Medium | `lib.rs:270-281` | Injector replaced and callback runs while nucleo may be reindexing. Document or gate the restart/replace to serialize the push-then-reindex sequence. |
| 1 | Low | `keydo_live_grep/src/lib.rs` | Invalid regex leaves stale results visible. Consider clearing or showing an error state on `Err` from `RegexMatcher::new`. |
| 8 | Low | `ops.rs:550-561` | `target_focus_raw` has no test coverage. Add integration test to verify the refresh listener wires correctly. |
