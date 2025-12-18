# Keydo Overview, Architecture & Lifecycle

Keydo is a client/server text editor: the server owns buffers, widgets, and plugins; clients send events (open, input, resize) and receive rendered frames to display.

## Components
- **Server (`keydo`)**: owns buffers and a single `Window` (widget graph), runs the event loop, and returns `ratatui::Buffer` frames to clients.
- **Client**: sends `ClientEvent` (open URL, terminal input, resize, etc.) and receives frames to render.
- **Plugins**: user-provided crates implementing `Plugin`; register for events and mutate window via `WindowOps` (no direct `&mut Window` access).

## Event & Render Flow
1. Client sends a `ClientEvent`.
2. Server handler populates an `EventQueue` with initial events.
3. Event queue drains:
   - Plugins run first with `PluginExecutionContext` (buffers + window snapshot + `WindowOps` + `EventQueue`/`ActionQueue`), mutating the window immediately and/or staging `WindowCommand`s.
   - Widget event listeners run via `Window::dispatch_widget_event` with `WidgetInputContext` (buffers + window snapshot + staged `WindowOps`).
   - After each dispatch pass, `Window::apply_commands` mutates the `Window` and buffers, possibly firing events (through `EventQueue`).
4. When the queue is empty, server renders:
   - Build `WidgetRenderContext` (read-only buffers, window snapshot).
   - `Window::render` renders docked/main/floating widgets; render is side-effect free (no commands applied here).

## Contexts
- **WindowOps**: window mutation API for the current tick. In plugins it's immediate; in widgets it's staged. Supports widget add/remove, focus, active buffer, and listener registration (`on/off`).
- **PluginExecutionContext**: holds `buffers`, `settings`, a `WindowSnapshot`, mutable window ops, `EventQueue`, and `ActionQueue`/registry helpers (`dispatch_*`, `fire`).
- **WidgetInputContext**: holds `buffers`, `settings`, a `WindowSnapshot`, staged `WindowOps`, `EventQueue`, and `ActionQueue`/registry helpers.
- **WidgetRenderContext**: read-only `buffers`, `settings`, and a `WindowSnapshot`. Used by widget render; no mutations.

## Window Commands (at a glance)
- Add docked widget (position, size, priority) and get back an id.
- Add floating widget (z-index, area calculator) and get back an id.
- Set the main widget (returns id).
- Remove a widget by id.
- Set the active buffer by id.
- Register/unregister widget listeners via fluent `on().target(id).call(...)` / `off()` helpers.

## Plugins
- Register handlers in `setup` via `PluginRegistrar::on::<Event>().call(...)`.
- Handlers may be stateless/stateful and may take `&mut PluginContext` to access buffers, mutate the window, or fire events.
- To add UI: e.g. `let id = ctx.window().add_docked_widget(widget, DockPosition::Bottom, 1, 100); ctx.window().on::<ChangedActiveBuffer>().target::<MyWidget>(id).call(MyWidget::handler);`

## Actions & Keybindings
Keybindings are a first-class input layer that maps key sequences to editor behavior. The keybinding system is mode-aware (modal-editor style), supports multi-key sequences, and is designed to be introspectable (e.g. which-key style hints).

### Terminology
- **Mode**: a named editor state (e.g. `Normal`, `Insert`, `FuzzySearch`). Modes may be defined by core or plugins.
- **Key chord**: one terminal key press plus modifiers (e.g. `Ctrl+P`, `Esc`, `a`).
- **Key sequence**: one or more key chords (e.g. `g g`, `<leader> f f`).
- **Binding**: a `(mode, key sequence) -> action invocation` mapping with optional metadata (title/description/grouping).
- **Layer**: a set of bindings with an owner and a priority; layers can be installed/removed at runtime.
- **Action**: a stable, named command registered during setup and invokable by keybindings and other UX (command palette, menus, help).

### Modes
- Modes are identified by a stable, namespaced string (e.g. `core.normal`, `simple_movement.normal`, `fuzzy_search.search`).
- Plugins may define new modes; mode definitions include human-facing metadata (title/description).
- The runtime maintains an active mode stack. The top-of-stack is the current mode.
- There are two kinds of modes:
  - **Long-lived modes** (e.g. `Normal`, `Insert`) represent editor state and are not tied to any widget lifetime.
  - **Widget-scoped modes** represent transient UI flows and are associated with a `WidgetId` at activation time.
- Activating a widget-scoped mode requires providing the associated `WidgetId`.
- **Transient/widget-scoped modes** start empty: they do not inherit any bindings unless explicitly configured.
- When a widget-scoped mode is active, it is associated with exactly one widget instance (by `WidgetId`), and it is automatically popped when that widget is removed.

### Actions
- Actions are registered during setup (core and plugin initialization) and are expected to be stable for the lifetime of the process.
- Actions are defined similarly to events: an action has an id and an optional payload type (often `()`), and a handler is registered to execute it.
- Actions may be restricted to one or more modes. If invoked outside an allowed mode, the runtime emits an error message and performs no action.
- Actions provide metadata for discovery and UI (title; optionally description/category).
- User code (the `keydo` binary) binds keys to actions by action id; action ids must be stable and discoverable. If an action requires a payload, the binding must supply it.

#### Widget method actions (widget-scoped modes only)
- In a widget-scoped mode, actions may be implemented by calling a widget method.
- The runtime never stores widget references in the action registry; it resolves the active mode’s `WidgetId` at invocation time, looks up the widget, and calls the method (similar to widget event listener dispatch).
- If the widget for the active widget-scoped mode no longer exists, the runtime automatically pops the mode, removes any keybinding layers associated with it, emits an error message, and performs no action.

### Bindings and Handlers
- A binding targets an **action invocation**:
  - an action id, plus an optional payload (when required).
- Plugins may also install bindings that invoke function handlers directly for private/ephemeral behavior, but user-facing configuration should bind to actions.
- Every binding should have a title/description suitable for which-key-style UI; action metadata can serve as a default.

### Layers
- Bindings come from one or more layers. Layers have:
  - a stable owner identity (core/plugin/widget-flow),
  - a priority (higher wins), and
  - optional inheritance configuration (e.g. inherit another layer’s bindings into a mode).
- Layers may be added and removed at runtime. Removing a layer removes all bindings contributed by that layer.
- Layers may optionally be associated with a widget-scoped mode instance; such layers are removed when that mode is popped (including automatic pops due to widget removal).
- Conflicts are resolved deterministically:
  - higher-priority layers take precedence for the same `(mode, key sequence)`,
  - ties are broken in a stable, well-defined way (implementation-defined, but deterministic).

### Resolution and which-key UX
- Key sequences are matched incrementally:
  - if the current prefix matches one or more bindings, input collection continues and which-key may show possible continuations,
  - if no binding matches the current prefix, the input is not handled by keybindings.
- Which-key UI is powered by binding metadata and key sequence prefixes:
  - prefix nodes may define group titles,
  - leaf nodes show the resolved binding title/description.

### Input fallthrough
- Keybindings are consulted before widget input handlers.
- Input falls through to the focused widget’s `handle_input` only when the current input does not match any binding prefix in the current mode.

### Example: Fuzzy Search (widget-scoped mode + widget method actions)
Mode and actions are defined during plugin setup (APIs shown are illustrative):
```rust
reg.define_widget_mode::<FuzzyWidget>("FuzzySearch")
    .title("Fuzzy Search")
    .transient();

reg.define_action::<FuzzySearchOpen>().call(FuzzyPlugin::open);

reg.define_action::<FuzzySearchAccept>()
    .in_mode("FuzzySearch")
    .call(FuzzyWidget::accept);

reg.define_action::<FuzzySearchCancel>()
    .in_mode("FuzzySearch")
    .call(FuzzyWidget::cancel);
```

Opening fuzzy search creates the widget and activates the widget-scoped mode with that widget id:
```rust
fn open(&mut self, _payload: (), ctx: &mut PluginContext<'_>) -> PluginResult {
    let widget_id = ctx.window().add_floating_widget(FuzzyWidget::new(), 50, /* area */ ...);
    ctx.window().set_focus(widget_id);
    ctx.modes().push_widget_scoped("FuzzySearch", widget_id);

    ctx.keymaps()
        .layer("fuzzy_search.defaults")
        .priority(10)
        .bind("FuzzySearch", "Enter", "fuzzy_search.accept")
        .bind("FuzzySearch", "Esc", "fuzzy_search.cancel");

    Ok(())
}
```

User keybindings override plugin defaults by installing a higher-priority layer in the `keydo` binary:
```rust
keymaps
    .layer("user.keymap")
    .priority(100)
    .bind("FuzzySearch", "Enter", "fuzzy_search.accept")
    .bind("FuzzySearch", "Esc", "fuzzy_search.cancel");
```

## Events
- Events implement `KeydoEvent` and carry a payload. Examples: `WindowOpened(WindowId)`, `ChangedActiveBuffer(BufferId)`, terminal-derived input (`TerminalEvent`).
- Discover existing events by searching for `KeydoEvent` implementations in `crates/keydo_core`.
- Add new events by implementing `KeydoEvent` and firing via `ActionContext::fire` or `PluginContext::fire`; plugins/widgets subscribe with `on::<Event>()...`.

## End-to-end example (happy path)
1. Client sends `ClientEvent::Open(url)`.
2. Server handler opens buffer, fires `OpenedBuffer(buffer_id)` into `ActionContext`.
3. Plugin sees `OpenedBuffer`, enqueues `add_docked_widget(StatusBar, Bottom, …)` and registers a listener for `ChangedActiveBuffer`.
4. `Window::apply_commands` mutates `Window` to add the docked widget.
5. Event queue empties; server builds `WidgetRenderContext` and calls `Window::render`, producing a frame for the client.

## Invariants
- UI mutations happen only through `WindowOps` during event dispatch; render is pure.
- Command queues are per-tick and applied before responding to the client.
- Widgets live in `Window` (docked, floating, main); buffer state lives in `BufferMap`. Avoid direct mutation outside `Window::apply_commands`.
