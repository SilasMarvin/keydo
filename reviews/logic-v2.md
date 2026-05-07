## Verdict
APPROVED

## Behavior Match

- **Plan/requirement: `accept` removes widget and fires callback** → `accept` calls `selected_entry()`, then callback, then `remove_widget`. ✅
- **Plan/requirement: `cancel` fires cancel callback and removes widget** → `cancel` calls `on_cancel.take()`, then `remove_widget`. ✅
- **Plan/requirement: `select_next` advances selection and clamps at end** → Early-return when `max == 0`; `(self.selected + 1).min(max.saturating_sub(1))` clamps to `max - 1`. ✅
- **Plan/requirement: `select_prev` moves selection backward** → Decrements until 0. ✅
- **Plan/requirement: `on_refresh` processes pending debounced queries** → Takes pending, deduplicates against `last_handled_query`, then runs `handle_query_change`. ✅
- **Plan/requirement: Debounce cancels stale threads** → Generation counter + thread-check implements staleness detection. ✅

---

## 1. `selected_entry` — bounds check ✅ FIXED

**File:** `plugins/keydo_picker/src/lib.rs:259-265`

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

The bounds check is present and correct. When `self.selected >= count` (including the `max == 0` case), `None` is returned. This means:
- `accept` on an empty result set skips the callback (correct — no item selected).
- `accept` on a stale `self.selected` from a previous larger snapshot also returns `None` (correct — no phantom accept).
- The previous latent bug where accept target and render highlight diverged on out-of-bounds is eliminated.

The fix is complete and correct.

---

## 2. Nucleo contract — documented ✅ DOCUMENTED

**File:** `plugins/keydo_picker/src/lib.rs:269-272`

```rust
fn handle_query_change(&mut self, query: String) {
    // Nucleo's Injector is safe for concurrent pushes from any thread.
    // The callback below may push items from the debounce thread while nucleo reindexes.
    self.matcher.restart(true);
    let new_inner = self.matcher.injector();
    self.injector = PickerInjector { inner: new_inner };
    self.selected = 0;

    if let Some(cb) = &self.on_query_change {
        let injector_clone = self.injector.clone();
        cb(&query, &injector_clone);
    }
}
```

**What the comment covers:**
- Thread-safety of concurrent pushes to the injector (from debounce thread) — the comment explicitly cites nucleo's contract here.
- The reindex-on-restart behavior — the comment acknowledges that nucleo reindexes while pushes happen.

**What it does not cover, but doesn't need to:**
The order of operations (restart → get new injector → callback pushes) is not explicitly justified. However, this matches the intended nucleo pattern: `restart` creates a fresh internal state, and the returned injector becomes the authoritative channel for the new session. Nucleo's `restart` is specifically designed so that the new injector can be populated while reindexing proceeds in the background. The comment is sufficient for a Rust plugin.

**Adequacy assessment:** The documentation is present, accurate, and at the right level for a plugin boundary. No further doc changes required.

---

## 3. Remaining Issues — None Found

### 3a. `select_next` snapshot ordering is consistent ✅
**File:** `lib.rs:222-227`

`select_next` gets `matched_item_count` once at call time. If the snapshot changes mid-call (impossible — single-threaded event loop), ordering is stable within the snapshot. Correct.

### 3b. `render_preview` gracefully handles empty snapshot ✅
**File:** `lib.rs:356-358`

```rust
let item = snapshot.matched_items((selected as u32)..).next().map(|m| &m.data.item);
```
`matched_items(range)` returns an empty iterator if `selected >= count`. The `.next()` returns `None` and preview renders "No selection." No crash, no inconsistency.

### 3c. `render_input_and_list` clamping vs `selected_entry` check ✅
**File:** `lib.rs:344-347`

```rust
if !items.is_empty() {
    let idx = selected.min(items.len().saturating_sub(1));
    state.select(Some(idx));
}
```
Render clamps for display. `selected_entry` now returns `None` for out-of-bounds. Both handle the edge case; they no longer contradict each other. Accept target and highlight are now consistent.

### 3d. `selected_item` in `keydo_finder` uses `nth()` — not directly comparable ⚠️ NOT AN ISSUE
**File:** `plugins/keydo_finder/src/widget.rs:311`

```rust
fn selected_item(&self) -> Option<FinderItem> {
    let snapshot = self.matcher.snapshot();
    snapshot.matched_items(0..).nth(self.selected).map(|item| item.data.clone())
}
```
`keydo_finder` uses `nth()` rather than a range skip. This is a different API choice but not a bug — `nth` consumes items up to the target index, which is fine for a single lookup. The `keydo_picker` implementation is not affected.

---

## Edge Cases Verified

| Scenario | Behavior | Status |
|---|---|---|
| Empty result set + `select_next` | Early-return, `self.selected` stays at 0 | ✅ |
| Empty result set + `accept` | `selected_entry` returns `None`, accept callback skipped, widget removed | ✅ |
| Stale `self.selected` after results shrink | Bounds check returns `None`, no phantom accept | ✅ |
| Debounce thread races with main thread | Generation check drops stale refresh | ✅ |
| Empty query + immediate mode | `handle_query_change` called directly, callback invoked | ✅ |
| `on_refresh` runs twice without new query | `last_handled_query` deduplication skips redundant work | ✅ |
| Render with empty snapshot | List shows nothing (no highlight), preview shows "No selection." | ✅ |

---

## Prior Review Issues — Resolved

| # | Issue | Resolution |
|---|---|---|
| 4 | `selected_entry` no bounds check | Fixed — `if self.selected >= count { return None; }` added |
| 5 | Nucleo contract undocumented | Fixed — comment added at `handle_query_change` explaining thread-safety and reindex behavior |
| 6 | `on_query_change` not invoked in immediate mode | No bug — immediate mode calls `handle_query_change` directly |
| 7 | `last_handled_query` deduplication | Intentional; documented as design choice in prior review |
| 8 | `target_focus_raw` untested | Outside scope of `keydo_picker` review |

---

## Conclusion

The two issues flagged in the prior review are fully resolved. `selected_entry` now correctly guards against out-of-bounds access, and the nucleo contract (concurrent injector pushes during reindex) is documented inline. No remaining logical issues in the `keydo_picker` implementation.
