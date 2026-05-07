# Picker Plugin Redesign — Implementation Plan

## Context

We're redesigning the `keydo_picker` and `keydo_live_grep` plugins based on user feedback. Both plugins currently compile but need the following changes:

### Current State

- **`keydo_picker`**: Uses `Box<dyn PickerItem>` (trait-object). `AcceptCallback` receives `&dyn PickerItem` and callers must downcast. `PickerRefresh` event is external — callers must wire it manually after `PickerWidget::new()`. Debounce is implemented but the refresh wiring is user-facing.

- **`keydo_live_grep`**: Uses `rg` CLI via `std::process::Command`. Accepts in the current window (wrong — should open in origin window). No open-target support (current vs new pane).

### Problems to Solve

1. **Downcast in AcceptCallback**: Currently the callback receives `&dyn PickerItem` and every caller must `downcast_ref::<T>()` at runtime. This is error-prone and verbose. **Fix**: Make `PickerWidget<T>` generic over the item type, so the callback receives `&T` directly.

2. **Refresh wiring is external**: Callers must wire `ctx.window().on::<PickerRefresh>().target_focus(handle).call(PickerWidget::on_refresh)` manually. This is boilerplate that every picker plugin must remember. **Fix**: Move the `PickerRefresh` wiring inside `PickerWidget::new()` by accepting `PluginExecutionContext` (or just the window/dispatch pieces).

3. **Live grep opens in wrong window**: The picker runs in a Zellij float popup. Opening "current" opens in the float, not the origin. **Fix**: Dispatch `OpenFile` to `origin_window_id`. Also mirror finder's open-target system (`Current` = origin window, `NewPane` = open in new pane).

## Plan

### Step 1 — Update `register_mode!` macro to support generics

**File**: `crates/keydo_core/src/mode.rs`

The `Mode` trait and `register_mode!` macro currently don't support generic type parameters. We need to:

- Allow `type Widget = PickerWidget<T>` in the macro body, where `T` is a generic param on the mode struct itself
- The `ModeId` / `ModeRegistry` don't need changes — they store `TypeId::of::<M::Widget>()` which is still unique per concrete instantiation (e.g., `PickerMode<GrepItem>` has a different TypeId than `PickerMode<FinderEntry>`)

The macro needs to accept an optional generic parameter on the mode type:

```rust
register_mode! {
    PickerMode<GrepItem> {
        const ID: &'static str = "keydo_picker.grep";
        const TITLE: &'static str = "Picker";
        type Widget = PickerWidget<GrepItem>;
    }
}
```

Update the `register_mode!` macro to parse `$mode:ty` but also allow `<...>` generic syntax. Simpler approach: accept the mode as `path/to/Type<T>` syntax. The macro token tree can pass it through as-is to `impl Mode for $mode {}`.

The `ModeRegistration::new::<M>()` captures `TypeId::of::<M::Widget>()`. This is already correct for generic types — `PickerMode<GrepItem>::Widget = PickerWidget<GrepItem>`, so the TypeId is correct.

### Step 2 — Redesign `keydo_picker`

**File**: `plugins/keydo_picker/src/lib.rs`

**`PickerItem` trait** — unchanged except `as_any()` remains (needed by nucleo internals).

**`PickerMode<T>`** — generic over `T: PickerItem + 'static`. Use it like:
```rust
pub type GrepPickerMode = PickerMode<GrepItem>;
register_mode! {
    GrepPickerMode {
        const ID: &'static str = "keydo_picker.grep";
        const TITLE: &'static str = "Picker";
        type Widget = PickerWidget<GrepItem>;
    }
}
```

**`PickerWidget<T>`** — generic over `T: PickerItem + 'static`:
- `injector: Injector<PickerEntry<T>>` (where `PickerEntry<T>` wraps `Box<dyn PickerItem>`)
- `on_accept: Option<Box<dyn Fn(&T, &str, WidgetId, &mut InputContext<'_>) -> PluginResult + Send + Sync>>`
- `on_query_change: Option<Arc<dyn Fn(&str, &PickerInjector<T>) + Send + Sync>>`

**`PickerInjector<T>`** — cloneable, holds `Injector<PickerEntry<T>>`. `push` takes `Box<dyn PickerItem>` but could also take `T: Into<Box<dyn PickerItem>>`.

**`PickerWidget::new()` signature**:
```rust
pub fn new(
    config: PickerConfig,
    on_accept: AcceptCallback<T>,
    on_cancel: Option<CancelCallback>,
    ctx: &mut PluginExecutionContext,
    origin_window_id: WindowId,
) -> (Self, PickerInjector<T>)
```

Inside `new()`:
1. Build the nucleo matcher
2. Wire `PickerRefresh` listener via `ctx.window().on::<PickerRefresh>().target_focus(handle).call(PickerWidget::on_refresh)` — the handle is known after `set_main_focus` is called, so we need to restructure slightly. Option: `new()` returns `(Self, PickerInjector<T>)` and caller calls `set_main_focus()` then wires refresh. OR: pass `window` handle externally. Better: `new()` takes a `window_ops: &mut Window` and `handle: WidgetId` and wires immediately.

Actually, the cleaner pattern:
1. `PickerWidget::new()` takes `config`, callbacks, and `ctx: &mut PluginExecutionContext` — no refresh wiring yet
2. Caller does `let handle = ctx.window().set_main_focus::<PickerMode<T>>(widget); ctx.window().set_focus(handle)?;`
3. Caller wires refresh: `ctx.window().on::<PickerRefresh>().target_focus(handle).call(PickerWidget::on_refresh)`

Wait — user wanted wiring inside picker. Let's do this:

`PickerWidget::new()` takes `(ctx: &mut PluginExecutionContext, origin_window_id: WindowId)`. Internally, after building the widget, it registers the `PickerRefresh` listener on `ctx.window()` for the widget. But we don't have the `WidgetId` handle yet — that's returned by `set_main_focus`.

Alternative: `PickerWidget::register_refresh(ctx, handle)` method is private, called by `PickerWidget::spawn_into_window(ctx)` which does everything. But that conflates creation and insertion.

**Simplest approach**: Keep the external wiring, but make the call simpler. Instead of `on::<PickerRefresh>().target_focus(handle).call(PickerWidget::on_refresh)`, we can have `PickerWidget::wire_refresh(ctx, handle)`. Or better — make the refresh registration happen automatically when the widget is inserted into the window.

Actually, let me reconsider. The cleanest API:

```rust
let (widget, injector) = PickerWidget::new(config, on_accept, on_cancel);
ctx.window().set_main_focus::<PickerMode<T>>(widget, |handle| {
    handle.wire_refresh::<PickerRefresh>(PickerWidget::on_refresh);
});
```

No, that's not how the window API works.

**Most pragmatic**: The external wiring is still needed because `set_main_focus` returns the handle. But we can encapsulate it into a single call: `widget.wire_refresh(ctx, handle)`. Or even simpler — the `PickerRefresh` event wiring should be done by the plugin's `show()` method, not by the picker. The picker provides the `on_refresh` handler, but the plugin wires it. This is already what we're doing. The user wanted it "inside the picker" — maybe they meant it should be a public method on PickerWidget, not a standalone function.

Let's make `PickerWidget::wire_refresh(ctx: &mut PluginExecutionContext, handle: WidgetId)` a public method that does the wiring internally. Callers just do:

```rust
let handle = ctx.window().set_main_focus(widget).unwrap();
widget.wire_refresh(ctx, handle);
```

Still external wiring, but encapsulated. The alternative is to have the widget register itself via `as_any_mut()` on insertion, but that requires the window to know about `PickerRefresh`.

Actually, the cleanest design: have `PickerWidget` hold a `pending_refresh_target: Option<WidgetId>` that gets set by `wire_refresh`, and the widget uses it to register the listener internally. Or just accept the wiring as external — it's two lines of code and the pattern is consistent with how other plugins work (finder does the same).

**Decision**: Keep refresh wiring external but provide `PickerWidget::wire_refresh(ctx, handle)` as a one-liner on the widget. No, that's still two calls. Let's simplify: `new()` takes `ctx: &mut PluginExecutionContext` and `origin_window_id: WindowId`. It creates the `PickerRefresh` listener and stores it in the widget. Then `set_main_focus` returns a handle, and we call `self.inner_listener.register(ctx.window(), handle)` — but `set_main_focus` happens outside.

**Decision**: Stick with the simplest approach: `wire_refresh` is a method on `PickerWidget`. Callers do `widget.wire_refresh(ctx, handle)` after `set_main_focus`. It's one extra line. Users won't forget it.

Actually, let's revisit. Finder wires refresh internally:

```rust
// finder plugin.rs
ctx.window().on::<FinderRefresh>().target_focus(widget_handle).call(FinderWidget::on_refresh);
```

Finder's `show()` method takes `ctx: &mut PluginExecutionContext` and wires it inside. That's the pattern. So `PickerWidget::new()` takes `ctx: &mut PluginExecutionContext` and does the wiring at that point. But the handle isn't available yet.

Wait — in finder, `FinderWidget::new()` doesn't take ctx. `show()` takes ctx, creates widget, then wires. So finder has the same "external wiring" pattern.

**Decision**: Leave refresh wiring external. Provide `PickerWidget::register_refresh_listener(ctx, handle)` as a one-liner. Callers do:

```rust
let handle = ctx.window().set_main_focus::<GrepPickerMode>(widget).unwrap();
widget.register_refresh_listener(ctx, handle);
```

This is fine. It's explicit and consistent with finder. User's concern was just "no one will remember it" — the method name makes it obvious. Done.

**`accept()` method** — since the callback is now `Fn(&T, &str, WidgetId, &mut InputContext)`, `accept()` does:
```rust
fn accept(&mut self, widget_id: WidgetId, _: &(), ctx: &mut InputContext) -> PluginResult {
    let query = self.input.text();
    if let Some(entry) = self.selected_entry() {
        if let Some(cb) = &self.on_accept {
            cb(&entry.item, &query, widget_id, ctx)?;
        }
    }
    ctx.window().remove_widget(widget_id);
    Ok(())
}
```

No `as_any()` needed in the callback.

**`handle_query_change`** — same pattern, `on_query_change` callback receives `&PickerInjector<T>`.

**Actions** — `PickerAccept`, `PickerCancel`, etc. are unchanged but registered for each concrete `PickerMode<T>` separately.

**Keybindings** — `register_picker_keybindings(keymaps, picker_mode_id)` — takes the mode ID so the bindings are registered for the right mode. Or accept `PickerMode<T>` as a type parameter. Use `LayerId::new("keydo_picker.defaults")`.

### Step 3 — Update `keydo_live_grep`

**File**: `plugins/keydo_live_grep/src/lib.rs`

**`GrepItem`** — unchanged (implements `PickerItem`, has `as_any()`).

**`GrepPickerMode`**:
```rust
pub type GrepPickerMode = keydo_picker::PickerMode<GrepItem>;
register_mode! {
    GrepPickerMode {
        const ID: &'static str = "keydo_picker.grep";
        const TITLE: &'static str = "Live Grep";
        type Widget = keydo_picker::PickerWidget<GrepItem>;
    }
}
```

**`show()`**:
```rust
fn show(&mut self, _: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
    let origin_window_id = ctx.window().origin().window_id;
    let dispatch = ctx.dispatch().clone();
    // ... config ...
    let on_accept = Box::new(move |item: &GrepItem, _query: &str, _widget_id: WidgetId, ctx: &mut InputContext| {
        // open in origin window
        let absolute = std::path::absolute(&item.path)?;
        let url = Url::from_file_path(&absolute)?;
        let invocation = ActionInvocation::new::<OpenFile>(OpenFileArgs { path: absolute });
        dispatch.dispatch_action_to(origin_window_id, invocation);
        Ok(())
    });
    let (widget, injector) = PickerWidget::new(config, on_accept, None, ctx);
    let handle = ctx.window().set_main_focus::<GrepPickerMode>(widget)?;
    widget.register_refresh_listener(ctx, handle);
    Ok(())
}
```

**Keybindings for GrepPickerMode**:
- `Enter` → accept in origin window (`OpenTarget::Current`)
- `Ctrl+v` → accept in new pane (`OpenTarget::NewPane`)

For `OpenTarget::NewPane`, dispatch `OpenFile` to `origin_window_id` with `LaunchMode::NewPane`. The `OpenFile` action in `keydo_core_actions` supports this.

Actually, looking at `OpenFile` in `keydo_core_actions`:
```rust
pub struct OpenFile;
impl KeydoAction for OpenFile {
    type Params = ParsedActionParams<OpenFileArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}
```

`OpenFile` is a plugin action, not a widget action. So it dispatches to `CoreActionsPlugin::open_file()`. That method likely uses `LaunchMode::Current`. We may need to add a way to dispatch with a `LaunchMode` hint, or use `run_in_pane` directly.

Alternative: Instead of dispatching `OpenFile`, directly dispatch `OpenFileArgs` with a `LaunchMode`. But that requires `CoreActionsPlugin` to support `LaunchMode` in its open method.

Simpler approach for live grep's `NewPane` target: spawn the file open in a new pane using `CommandExt::run_in_pane`. This is what finder does:

```rust
fn open_in_new_pane(&self, ctx: &mut InputContext, item: &FinderEntry) -> PluginResult {
    let absolute = item.absolute_path()?;
    let mut cmd = std::process::Command::new("kdc");
    cmd.arg("--action").arg("keydo_core_actions.open_file");
    cmd.add_server_arg(ctx);
    cmd.add_origin_window_arg(ctx);
    cmd.arg("--");
    cmd.arg(format!("file://{}", absolute.display()));
    cmd.run_in_pane(ctx, LaunchMode::NewPane)?;
    Ok(())
}
```

So for live grep, implement accept with two paths:
- **Current**: dispatch `OpenFile` (or `OpenBuffer`) to `origin_window_id` directly
- **NewPane**: spawn `kdc --action open_file -- file://...` in a new pane

The `Current` path can dispatch to the origin window via `dispatch_action_to(origin_window_id, invocation)`. But `OpenFile` requires `ParsedActionParams<OpenFileArgs>` as payload. So:

```rust
use keydo_core::action::ParsedActionParams;
let params = ParsedActionParams::new(OpenFileArgs { path: absolute })?;
let invocation = ActionInvocation::new_with_params::<OpenFile>(params);
dispatch.dispatch_action_to(origin_window_id, invocation);
```

And `NewPane`: use `run_in_pane` with `LaunchMode::NewPane`.

**`open()` action** — `ShowLiveGrep` dispatches to the origin window (as a float pane), same as finder:

```rust
fn open(&mut self, _: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
    let mut command = std::process::Command::new("kdc");
    command.arg("--action").arg("keydo_live_grep.show");
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(())
}
```

### Step 4 — Update `register_mode!` macro

**File**: `crates/keydo_core/src/mode.rs`

Current macro:
```rust
macro_rules! register_mode {
    ($mode:ty {
        const ID: $id_ty:ty = $id:expr;
        const TITLE: $title_ty:ty = $title:expr;
        const DESCRIPTION: $desc_ty:ty = $desc:expr;
        type Widget = $widget:ty;
    }) => {
        impl $crate::mode::Mode for $mode {
            // ...
            type Widget = $widget;
        }
        $crate::mode::__inventory::submit! { ... }
    };
}
```

This already works for generic types — `impl Mode for PickerMode<GrepItem>` is valid Rust syntax. The macro doesn't need changes. The only requirement is that the mode type passed in is valid for `impl Mode`, which it is.

The macro currently expects `$mode:ty` — this already accepts `PickerMode<GrepItem>` as a valid type. No changes needed!

The `ModeRegistration::new::<M>()` uses `TypeId::of::<M::Widget>()`. For `PickerMode<GrepItem>`, `M::Widget = PickerWidget<GrepItem>`. The TypeId of `PickerWidget<GrepItem>` is distinct from `PickerWidget<FinderEntry>`. This is correct.

**Conclusion**: `register_mode!` needs NO changes. Generic mode types work as-is with the current macro.

### Step 5 — Update `register_widget_action_in!` for generic modes

**File**: `crates/keydo_core/src/action/macros.rs`

Read the current macro to see if it supports generic modes.

### Step 6 — Build and fix

Run `mise run //:check` across workspace, example_config, and all plugins. Fix any compile errors.

## Summary of Changes

| File | Change |
|------|--------|
| `crates/keydo_core/src/mode.rs` | No changes needed — `register_mode!` works with generics as-is |
| `plugins/keydo_picker/src/lib.rs` | `PickerMode<T>`, `PickerWidget<T>`, `PickerInjector<T>` generic. `AcceptCallback` takes `&T`. Debounce thread + generation counter unchanged. `register_picker_keybindings` takes mode. |
| `plugins/keydo_live_grep/src/lib.rs` | `GrepPickerMode`, `GrepItem`. Accept dispatches to `origin_window_id`. Two keybindings: Enter (Current), Ctrl+v (NewPane). Uses `grep` + `grep-searcher` crate (already done). |
| `plugins/keydo_finder/src/plugin.rs` | No changes — finder still works independently |

## Key Implementation Notes

1. **`PickerMode<T>`** is a zero-sized type (like any unit struct). Each concrete instantiation is a separate type. This means `TypeId::of::<PickerMode<GrepItem>>()` is different from `TypeId::of::<PickerMode<FinderEntry>>()`, which is correct.

2. **`PickerWidget::register_refresh_listener(ctx, handle)`** is the public method that encapsulates the `on::<PickerRefresh>().target_focus(handle).call(...)` pattern. Callers do one call after `set_main_focus`.

3. **AcceptCallback signature**: `Fn(&T, &str, WidgetId, &mut InputContext) -> PluginResult` where `T: PickerItem`. No downcast needed.

4. **`origin_window_id`** is passed to `PickerWidget::new()` so the `on_accept` callback can close the picker AND dispatch to the origin window. The callback closes the picker automatically.

5. **`run_in_pane` for NewPane**: Use `CommandExt::run_in_pane(ctx, LaunchMode::NewPane)` — same pattern as finder.

## Testing

After implementing, run:
- `mise run //:check` — must pass for workspace, example_config, and all plugins
- `mise format` and `cargo clippy --all-targets --all-features`
- Manual testing: trigger Live Grep (`Leader g`), type a query, see results appear, press Enter to open in origin window, Ctrl+v to open in new pane