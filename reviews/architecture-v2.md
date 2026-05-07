## Verdict
NEEDS_FIXES

## Plan Compliance
No formal plan was provided for this review pass. Changes were evaluated against architectural best practices and the issue checklist.

---

## Fixes Confirmed

### 1. GrepItem has `as_any()` — ✅ FIXED
`plugins/keydo_live_grep/src/lib.rs:32-35`:
```rust
fn as_any(&self) -> &dyn std::any::Any {
    self
}
```
`GrepItem` correctly implements `as_any()` on the `PickerItem` trait. This enables type downcasting in consumers.

---

### 2. CancelCallback signature consistent with AcceptCallback — ✅ CONSISTENT
`plugins/keydo_picker/src/lib.rs:89-90`:
```rust
pub type AcceptCallback<T> = Box<dyn Fn(&T, &str, WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>;
pub type CancelCallback = Box<dyn Fn(WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>;
```
Both callbacks share:
- `Send + Sync` bounds
- Return `PluginResult`
- `WidgetId` parameter
- `&mut InputContext<'_>` parameter

The only difference is that `AcceptCallback` receives the selected item (`&T`) and query (`&str`) — information that's naturally unavailable on cancel. This asymmetry is intentional and correct.

---

### 3. Alive guard in debounce thread — ✅ FIXED
`plugins/keydo_picker/src/lib.rs:311-319`:
```rust
std::thread::spawn(move || {
    std::thread::sleep(Duration::from_millis(debounce_ms));
    if !alive.load(Ordering::Relaxed) {
        return;
    }
    if debounce_gen.load(Ordering::Relaxed) != generation {
        return;
    }
    dispatch.dispatch_event::<PickerRefresh>(());
});
```
The guard is correctly placed **after** the sleep, and also **before** dispatching the event. If the widget is removed while the thread is sleeping, it returns without dispatching. If the generation has advanced (new query typed), it also returns. Correct.

---

## Architectural Issues

### Issue 1 — Dead Code: `PickerMode<T>` and `ModeItem`
**File:** `plugins/keydo_picker/src/lib.rs:456-463`

```rust
pub struct PickerMode<T: PickerItem>(PhantomData<T>);

pub trait ModeItem {
    type Item: PickerItem;
}

impl<T: PickerItem> ModeItem for PickerMode<T> {
    type Item = T;
}
```

**Problem:** These are defined as `pub` but are never referenced by any consumer — including `GrepPickerMode` in `keydo_live_grep`, which defines its own concrete `GrepPickerMode` struct that directly implements the `Mode` trait. `PickerMode<T>` and `ModeItem` serve no purpose in the public API and are dead code.

**Suggested fix:** Remove `PickerMode<T>`, `ModeItem`, and the `impl<T: PickerItem> ModeItem for PickerMode<T>` block entirely. If a generic picker mode is needed in the future, it can be re-added when a real consumer appears.

---

## Reuse Problems
- **None identified.** No duplicated helpers or missed reuse opportunities detected.

---

## Misplacements
- **None identified.** Code is in appropriate layers:
  - Picker infrastructure lives in `keydo_picker` (shared crate)
  - Grep-specific logic lives in `keydo_live_grep` (consumer crate)
  - Event types, widget traits, and callback types are in correct locations

---

## Summary

Three of four items in the checklist are fully resolved. One remaining issue:

| # | Issue | Severity |
|---|-------|----------|
| 1 | `GrepItem::as_any()` | ✅ Fixed |
| 2 | Callback signature consistency | ✅ Fixed |
| 3 | Alive guard in debounce thread | ✅ Fixed |
| 4 | `PickerMode<T>` / `ModeItem` dead code | ⚠️ Remove |

Remove the dead code at `lib.rs:456-463` to reach full approval.
