# Architecture Review: Picker Plugin Redesign

## Verdict
NEEDS_FIXES

## Plan Compliance
The implementation does not correspond to a formal plan file in this review session; the review focuses on architectural soundness of the actual code. The following observations reflect deviations from idiomatic patterns and design issues found in the code.

---

## 1. `PickerWidget<T>` Generic Design — SOUND WITH CAVEATS

**What works:** The generic `PickerWidget<T: PickerItem>` is well-designed at a high level. `T` is constrained to `Any + Send + Sync + 'static`, which enables safe downcasting via `as_any()` / `as_any_mut()`. The `Focusable` implementation correctly composes over `Renderable` (the trait bound is `Focusable: Renderable`). The nucleo-based filtering, injection, and snapshot pattern is appropriate for a fuzzy picker.

**Caveat — `as_any_mut()` on `GrepItem`:**
`plugins/keydo_live_grep/src/lib.rs:43`
```rust
fn as_any(&self) -> &dyn std::any::Any {
    self
}
```
Only `as_any()` is implemented; `as_any_mut()` is not. This means if any future code path calls `as_any_mut()` on a `GrepItem` or `dyn PickerItem`, it will fail to compile. The trait `PickerItem` does not require either method — only `as_any()` is declared — but callers using the unspecialized `PickerItem` trait object may expect both. **Fix:** Either implement `as_any_mut()` on `GrepItem`, or make it a required method in the `PickerItem` trait.

**Caveat — `ColumnSpec::width` type leak:**
`plugins/keydo_picker/src/lib.rs:79`
```rust
pub struct ColumnSpec {
    pub header: String,
    pub width: Constraint,  // re-exports from keydo_core::plugin::deps::ratatui
}
```
`ColumnSpec` embeds `Constraint` directly, exposing the `ratatui` dep type in the public API. This couples the config type to the rendering dep, making it impossible to configure the picker without a direct dep on ratatui's layout types. **Fix:** Define an opaque width unit (e.g., `pub enum ColumnWidth { Percentage(u8), Fixed(u16), Min, Fill }`) and convert to `Constraint` internally at render time.

---

## 2. Mode Implementation — `GrepPickerMode` CORRECT, `PickerMode<T>` DEAD

**Correct pattern (`GrepPickerMode`):**
`plugins/keydo_live_grep/src/lib.rs:63-72`
```rust
impl Mode for GrepPickerMode {
    const ID: &'static str = Self::ID;
    const TITLE: &'static str = Self::TITLE;
    const DESCRIPTION: &'static str = Self::DESCRIPTION;
    type Widget = PickerWidget<GrepItem>;
}
keydo_core::mode::__inventory::submit! {
    keydo_core::mode::ModeRegistration::new::<GrepPickerMode>()
}
```
This is the correct pattern. `GrepPickerMode` is defined *in the plugin crate*, satisfying the orphan rule for implementing the foreign `Mode` trait on a local type. The `inventory::submit!` call registers the mode with the global registry at link time. This is clean and matches how `register_mode!` would expand.

**Dead code — `PickerMode<T>`:**
`plugins/keydo_picker/src/lib.rs:279-285`
```rust
pub struct PickerMode<T: PickerItem>(PhantomData<T>);

pub trait ModeItem {
    type Item: PickerItem;
}

impl<T: PickerItem> ModeItem for PickerMode<T> {
    type Item = T;
}
```
This code is never used. No `impl Mode for PickerMode<T>`, no actions, no registration. `PickerMode<T>` provides no functionality and should be removed. The orphan rule makes it impossible to implement `Mode` on `PickerMode<T>` from `keydo_picker` anyway (both the trait and the type are foreign relative to each other).

**Mode keymap registration:**
`plugins/keydo_live_grep/src/lib.rs:171-177`
```rust
layer.bind::<GrepPickerMode>().action::<GrepAccept>().keys("Enter");
layer.bind::<GrepPickerMode>().action::<GrepCancel>().keys("Esc");
layer.bind::<GrepPickerMode>().action::<GrepNext>().keys("Down");
layer.bind::<GrepPickerMode>().action::<GrepPrev>().keys("Up");
```
This is the correct API usage for binding mode-specific keymaps.

---

## 3. Callback Approach — SIGNATURE INCONSISTENCY AND DESIGN CONCERN

**Inconsistent cancel callback:**
`plugins/keydo_picker/src/lib.rs:64-65`
```rust
pub type AcceptCallback<T> = Box<dyn Fn(&T, &str, WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>;
pub type CancelCallback = Box<dyn Fn(WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>;
```
- `AcceptCallback` receives: `(&item, &query, widget_id, &mut ctx)`
- `CancelCallback` receives: `(widget_id, &mut ctx)` — no query, no item

If the cancel handler needs the current query text (to implement "Esc to search: cancel or clear" patterns), it cannot get it. The signatures should be aligned. **Fix:** Add query parameter to `CancelCallback`: `Box<dyn Fn(&str, WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>`.

**Callback is the wrong abstraction for query-driven population:**
The design models the picker widget as having callbacks for accept/cancel, but the query-driven result population is handled via `on_query_change` + `PickerInjector<T>` which is cloned and passed out. This is a reasonable approach, but it means the plugin must hold a `PickerInjector<T>` (or a callback that receives one) to push items — and this injector becomes a shared handle to a running `Nucleo<PickerEntry<T>>`.

The concern: `on_query_change` fires a closure that calls `injector.push(...)` from a **background thread** (the debounce thread at `plugins/keydo_picker/src/lib.rs:248`), while nucleo's injector is **not thread-safe by default** for concurrent pushes from multiple threads. `nucleo::Injector` is designed to be safe for concurrent pushes from multiple threads, so this is likely fine — but it is not documented or asserted, and the design makes no mention of this thread-safety guarantee. **Fix:** Add a comment at the `PickerInjector::push` site noting that nucleo's `Injector` is safe for concurrent pushes from any thread.

**`on_query_change` signature may be too constrained:**
`plugins/keydo_picker/src/lib.rs:67`
```rust
pub type QueryChangeCallback<T> = Arc<dyn Fn(&str, &PickerInjector<T>) + Send + Sync>;
```
The callback receives only the query string and the injector. There is no `ExecutionContext` or `PluginExecutionContext` passed in, meaning the callback cannot perform async or blocking operations that need context access. For `GrepItem`, this works because the grep search is done synchronously in the callback thread — but this design does not scale to async sources (e.g., database queries, HTTP requests). **Suggestion:** Consider passing `&PluginExecutionContext` to enable async query sources, or clearly document this limitation.

---

## 4. Event Wiring — CORRECT BUT REQUIRES EXPLICIT CALLER DISPATCH

**Correct registration pattern:**
`plugins/keydo_picker/src/lib.rs:150-151`
```rust
pub fn register_refresh_listener(ctx: &mut PluginExecutionContext, handle: u64) {
    ctx.window().on::<PickerRefresh>().target_focus_raw::<Self>(handle).call(Self::on_refresh);
}
```
This is structurally correct: `target_focus_raw` sets up the listener with the raw widget ID and `TypeId::of::<Self>()`. The `.call(Self::on_refresh)` call infers `M = EventHandlerWithContext` because `on_refresh` takes 3 args including `&mut InputContext`. The signature:
```rust
pub fn on_refresh(&mut self, _: &(), _: &mut InputContext<'_>) -> PluginResult
```
correctly satisfies `EventHandler<PickerRefresh, PickerWidget<T>, EventHandlerWithContext>` (via the blanket impl `impl EventHandler<E, W, EventHandlerWithContext> for F where F: Fn(&mut W, &E::Payload, &mut InputContext) -> PluginResult`).

**The dispatch-after-input pattern is fragile:**
`plugins/keydo_picker/src/lib.rs:239-261`
The debounce logic spawns a thread that calls `dispatch.dispatch_event::<PickerRefresh>(())`. This works, but:
1. The thread is never joined — `std::thread::spawn` returns a `JoinHandle` that is dropped immediately, which is fine for fire-and-forget but the thread will continue running even if the widget is removed.
2. If the widget is removed (`remove_widget` in `accept` or `cancel`), the pending thread may still fire a `PickerRefresh` at a widget that no longer exists.
3. The atomic generation counter prevents stale debounces from firing, but the window may already be `None`/`Gone` by the time the event is delivered.

**Fix:** Capture an `Arc<AtomicBool>` for "widget is alive" and check it in the debounce thread before dispatching:
```rust
let alive = Arc::new(AtomicBool::new(true));
// store `alive` in the widget so cancel() can set it false
let dispatch = self.dispatch.clone();
std::thread::spawn(move || {
    std::thread::sleep(Duration::from_millis(debounce_ms));
    if !alive.load(Ordering::Relaxed) { return; }
    dispatch.dispatch_event::<PickerRefresh>(());
});
```

Alternatively, use a oneshot channel instead of a raw thread + event dispatch, which would guarantee delivery or明确的 failure.

---

## Misplacements

- **`ColumnSpec` belongs in `keydo_picker`, but its `width` field leaks ratatui types** — see section 1 above. If `ColumnSpec` is meant to be a portable config type (usable without a ratatui dep), it should define its own width units.

- **`PickerMode<T>` and `ModeItem` are defined in `keydo_picker` but can never be used for `Mode` impls from `keydo_picker`** — the orphan rule prevents it, so this dead code should be removed. If the intent was to provide a reusable `Mode` pattern, the impl would need to live in a crate that owns either the trait or the type — which is impossible for a generic type.

---

## Summary of Required Fixes

| # | File | Line | Issue | Severity |
|---|------|------|-------|----------|
| 1 | `keydo_live_grep/src/lib.rs` | 43 | `GrepItem` missing `as_any_mut()` — inconsistent with `as_any()` | Medium |
| 2 | `keydo_picker/src/lib.rs` | 79 | `ColumnSpec::width` exposes `ratatui::Constraint` in public API | Medium |
| 3 | `keydo_picker/src/lib.rs` | 65 | `CancelCallback` missing query parameter — inconsistent with `AcceptCallback` | Low |
| 4 | `keydo_picker/src/lib.rs` | 248 | Debounce thread outlives widget; no "alive" guard | Medium |
| 5 | `keydo_picker/src/lib.rs` | 279-285 | `PickerMode<T>` and `ModeItem` are dead code — orphan rule makes them unusable | Low |
| 6 | `keydo_picker/src/lib.rs` | 67 | `QueryChangeCallback` does not receive context — limits to sync-only sources | Design note |
