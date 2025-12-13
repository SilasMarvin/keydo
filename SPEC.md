# Keydo Overview, Architecture & Lifecycle

Keydo is a client/server text editor: the server owns buffers, widgets, and plugins; clients send events (open, input, resize) and receive rendered frames to display.

## Components
- **Server (`keydo`)**: owns buffers and a single `Window` (widget graph), runs the event loop, and returns `ratatui::Buffer` frames to clients.
- **Client**: sends `ClientEvent` (open URL, terminal input, resize, etc.) and receives frames to render.
- **Plugins**: user-provided crates implementing `Plugin`; register for events and mutate window via `WindowOps` (no direct `&mut Window` access).

## Event & Render Flow
1. Client sends a `ClientEvent`.
2. Server handler populates an `ActionContext` with initial events.
3. Event queue drains:
   - Plugins run first with `PluginContext` (buffers + `WindowOps` + `ActionContext`), mutating the window immediately and/or staging `WindowCommand`s.
   - Widget event listeners run via `WindowRuntime::dispatch_widget_event` with `WidgetEventContext` (buffers + staged `WindowOps`).
   - After each dispatch pass, `WindowRuntime::apply_commands` mutates the `Window` and buffers, possibly firing events (through `ActionContext`).
4. When the queue is empty, server renders:
   - Build `WidgetRenderContext` (read-only buffers, window id/size).
   - `Window::render` renders docked/main/floating widgets; render is side-effect free (no commands applied here).

## Contexts
- **WindowOps**: window mutation API for the current tick. In plugins it's immediate; in widgets it's staged. Supports widget add/remove, focus, active buffer, and listener registration (`on/off`).
- **PluginContext**: `window(): WindowOps`, `buffers: &mut BufferMap`, `actions: &mut ActionContext`. Use `fire::<E>(payload)` to emit events.
- **WidgetEventContext**: `window(): WindowOps`, `buffers: &mut BufferMap`. Used by widget event handlers.
- **WidgetRenderContext**: `buffers: &BufferMap`, `window_id`, `window_size`. Used by widget render; no mutations.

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

## Events
- Events implement `KeydoEvent` and carry a payload. Examples: `WindowOpened(WindowId)`, `ChangedActiveBuffer(BufferId)`, terminal-derived input (`TerminalEvent`).
- Discover existing events by searching for `KeydoEvent` implementations in `crates/keydo_core`.
- Add new events by implementing `KeydoEvent` and firing via `ActionContext::fire` or `PluginContext::fire`; plugins/widgets subscribe with `on::<Event>()...`.

## End-to-end example (happy path)
1. Client sends `ClientEvent::Open(url)`.
2. Server handler opens buffer, fires `OpenedBuffer(buffer_id)` into `ActionContext`.
3. Plugin sees `OpenedBuffer`, enqueues `add_docked_widget(StatusBar, Bottom, …)` and registers a listener for `ChangedActiveBuffer`.
4. `WindowRuntime::apply_commands` mutates `Window` to add the docked widget.
5. Event queue empties; server builds `WidgetRenderContext` and calls `Window::render`, producing a frame for the client.

## Invariants
- UI mutations happen only through `WindowOps` during event dispatch; render is pure.
- Command queues are per-tick and applied before responding to the client.
- Widgets live in `Window` (docked, floating, main); buffer state lives in `BufferMap`. Avoid direct mutation outside `WindowRuntime::apply_commands`.
