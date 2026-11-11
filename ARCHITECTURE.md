# Architecture

This document is the source of truth for how keydo works and why it is designed this way.
It is written for readers who may not yet know keydo, Rust inventory, or the surrounding ecosystem.

## What is keydo?

Keydo is a Rust library for building a modal, widget‑oriented text editor.
A “user config” is a Rust binary that links against the keydo crates and defines behavior
(modes, actions, keymaps, plugins). That binary is the editor instance.

Plugins are Rust crates. Cargo is the plugin manager.
A plugin is just a crate that is built and linked into the user config binary.
There is no dynamic plugin loader; everything is compiled together.

## Core Concepts (the short version)

- **Widgets** render UI and (if focusable) receive input.
- **Modes** describe the state of a focusable widget and gate which actions apply.
- **Actions** are the unit of behavior; keymaps resolve to actions.
- **Plugins** contribute actions and event handlers without editing core code.

Actions are the connective tissue between keymaps, widgets, and plugins.

## Widgets

Widgets are either render‑only or focusable:

- **Render‑only widgets** draw but never receive input.
- **Focusable widgets** receive input and always have an active mode.

The window maintains a focus stack of widget ids. This makes “most recently focused” explicit
and enables dispatch strategies beyond “currently focused.”

Only focus changes allow input routing: user keybindings resolve against the focused widget’s
mode and therefore can never target an unfocused widget.

## Modes

A mode is a logical state tied to a specific widget type that changes which actions are valid.
Modes are not global; they always apply to a particular focusable widget instance.

Key properties:

- A mode targets a single widget type via `Mode::Widget`.
- Focusable widgets always carry a non‑empty mode stack.

Why this matters:

- Mode changes stay local to the widget that owns them.
- There is no global “current mode” to drift or desync.

## Plugins

Plugins extend the system without modifying core.

- Plugins register actions and event handlers.
- Plugins can contribute keymaps and listeners during setup.
- Plugin actions are registered before plugin setup, so keymaps can bind to them immediately.

The intent is to keep feature code modular and avoid a centralized registry file.

## Actions (primary focus)

Actions are the unit of behavior in keydo.
Keymaps resolve to actions; actions then dispatch to a plugin, a widget, or a closure the config
registered.

### Kinds

- **Plugin actions** operate on plugin state or global behavior.
- **Widget actions** operate on a widget instance and require a valid widget type + mode.
- **Inline actions** are closures a config registers under an id
  (`ActionRegistryBuilder::register_inline_action`). One takes no arguments and runs against the
  window it is dispatched to, wherever that window's focus is. It is searched for, bound
  (`bind::<M>().inline_action(..)`) and run by id like any other action.

A key can also be bound straight to a closure (`bind::<M>().func(..)`). That closure has no id, so
only its key runs it and nothing lists it.

### Dispatch

Widget actions choose a target widget via an explicit dispatch strategy:

- **Focused** (default): use the currently focused widget.
- **Main**: use the main/root widget.
- **FocusStackMostRecent**: pick the most recent focus entry that matches the action binding.

Dispatch is explicit so we can always answer: “Which widget did this action run on?”

### User keybindings vs programmatic dispatch

User keybindings always resolve against the **focused** widget. The keymap trie is selected by
the focused widget’s type + active mode, so a key binding can only yield actions that are valid
for that widget/mode pair.

Because keymaps are built per widget type + mode, it is impossible for a user keybinding to
resolve to an action that cannot handle the focused widget.

Developers can still dispatch actions manually (e.g., via code) and choose a different dispatch
strategy such as `Main` or `FocusStackMostRecent`. That path is explicit and intentional.

### Typed bindings (compile‑time)

Widget actions are bound to widget types and modes at compile time.
This is the core safety feature of the system.

- The action registration macro encodes the widget type and mode(s) into a binding.
- The compiler enforces that the action’s widget type matches the mode’s widget type.
- This prevents accidental cross‑widget or cross‑mode action wiring.

Runtime dispatch still validates the target widget type + mode,
but the *set of valid bindings* is guaranteed by the type system.

### Inventory‑driven registration (what “inventory” means)

Keydo uses the Rust `inventory` crate to collect registrations at compile time.
`inventory` lets a crate submit data into a global list that is linked into the final binary.

In keydo:

- Widget actions use `register_widget_action_in!` to submit bindings into inventory.
- Plugin actions use `register_plugin_action!` to submit plugin actions into inventory.

This keeps registrations local to the feature code while still producing a centralized,
validated registry at runtime.

Registration flow:

1. Register all widget actions collected via inventory before plugins configure keymaps.
2. For each plugin, register inventory‑provided plugin actions.
3. Let the plugin set up listeners, actions, and keymaps.

### Why this design

We chose an action registry + typed bindings + inventory collection because it creates a stable
contract between keymaps, actions, and widgets without hard‑coding wiring in a central location.

Pros:

- **Locality**: actions live with the widget or plugin that owns them.
- **Typed safety**: bindings are compile‑time constrained by widget + mode types.
- **Composable**: multiple modes can reuse the same action or exclude it by binding.
- **Discoverable**: the registry is complete and queryable for action search and help.
- **Extensible**: plugins can register actions without changing core.

Cons:

- **Runtime validation still exists**: dispatch must confirm the target widget’s mode/type.
- **Inventory indirection**: registration order must be respected and can be non‑obvious.
- **Type erasure**: widget actions use erased handlers, which can complicate debugging.

We accept these tradeoffs because they preserve modularity and keep feature code decoupled.

## How a keypress becomes behavior (end‑to‑end)

1. A terminal input arrives.
2. The focused widget’s type + mode select the keymap trie.
3. A key binding resolves to an action invocation.
4. Dispatch selects a target widget based on the invocation’s dispatch strategy.
5. The action binding validates the widget type + mode.
6. The action handler runs with a widget or plugin context.

## Dispatch ordering

Everything reaches the server's main loop as a message on one channel: keys and other terminal
input, `kdc --action` requests, what the file watcher finds, and what code sends with
`DispatchBus`. Code that handles one message often sends more: picking a completion sends the
edit, `j k` sends leaving insert mode and then a save, an edit sends `EditedBuffer`.

What the bus sends is one of two kinds, and the kind decides the order. An **event** reports what
has happened (`EditedBuffer`, `SavedBuffer`; a redraw is ordered as one). An **action** asks for
something to be done: an action for a window, a server action, a setting change.

**Guarantees** (enforced in `ServerRunner::run_batch` and `RunnerDispatchSink`), for what code on
the loop sends — a handler, a settle, a widget's `Drop`, the runner announcing edits:

- Events are handled in the order sent. Edits reach `EditedBuffer` handlers in the order they
  were made.
- Every event is handled before the next action starts, so no action runs while a handler has
  yet to hear what the last one did. A handler that edits and sends an action has the edit
  announced before that action runs.
- An action is handled with everything it leads to — the events it causes, and the actions sent
  while it and they are handled — before the action sent after it. A handler that sends A then B
  gets A, all A leads to, then B: `j k` saves what leaving insert mode left behind, as typing the
  two keys would.
- All of it is handled before the next queued message. A key's consequences are all in place
  before the next key is read, so typing ahead never runs against a state the earlier key had
  not finished making.
- What is sent from anywhere else (a spawned task, an LSP reader, a worker thread) is queued
  behind everything already sent, as input is. Such a result was asked for against an earlier
  state and checks it is still current (an epoch, a generation) before it acts.
- Nothing chooses between the two: where the sending code runs decides. The runner's task holds a
  `tokio` task-local naming its loop for its whole life; the sink checks it is its own. A
  `DispatchBus` carries no ordering of its own: a bus stored in a struct and used both on the loop
  and from a worker gets both, and moving a send into `tokio::spawn`, `spawn_blocking` or a thread
  queues it behind input.
- Windows are painted once the batch and everything it led to is handled, and every
  `PAINT_EVERY` sent messages in between, so a burst of reactions still draws.

**Failure behaviour:** a chain of sends `MAX_DEPTH` deep from one queued message (a handler that
sends what it handles) logs an error and gives way: the next waiting action, when it is events
that keep coming, and the next queued message are handled before the chain goes on, and again
every `MAX_DEPTH` sends after that. Nothing is dropped and events keep their order, so input is
slowed but never stops; what is let through runs before the chain has finished, so the other
guarantees do not hold for it. Many messages sent by one handler are not a chain and never give
way.

**Constraints:**

- A handler cannot see the outcome of what it sends; it runs after the handler returns. Work
  that must wait for an asynchronous result (format, then save) chains the next step in the
  handler for the result, not in the queue.
- An event that asks for something is still ordered as an event: ahead of every waiting action.
  A request that must take its turn among actions is sent as an action.
- An action carrying the epoch it was made against is dropped as stale when a handler for an
  event edits the buffer first; the two changes were made against the same text.

**Evolution:**

- A synchronous `ctx.run_action` for a handler that needs the outcome, once the window borrow and
  deferred `WindowOp`s let a nested action see what the outer one queued.
- Preferring queued input over asynchronous results that are ready, as Helix and Neovim do, if an
  async result ever needs to be held back while typing.

## Settings (changing the config while keydo runs)

The config is compiled into the user's binary, so a change made while keydo runs lasts for the
session only. Each part of `GlobalConfig` that can change has an action in
`keydo_core_actions::settings`: `SetTheme` takes a theme name, `SetSoftWrap` a `Switch` (`on`,
`off` or `toggle`), `SetScrolloff` a `u16`, and so on. A binding names the action and its typed
params:

```rust
layer.bind::<EditorNormal>().action_with_payload::<SetSoftWrap, _>(Switch::Toggle);
```

From the palette or `kdc --action` the same action reads its params as typed:
`keydo_core_actions.set_soft_wrap toggle`.

Each is an ordinary plugin action that is also a `keydo_core::settings::SettingAction`, whose
`apply(params, &mut GlobalConfig) -> bool` makes its change. Running it sends a `SettingChange`
with `DispatchBus::configure`, which is the one way to change the config; code outside a handler
(the theme picker previewing a theme) sends `SettingChange::new::<SetTheme>(name)` the same way.

The config and the runtime built for it live in a `keydo_core::live_config::LiveConfig`, an
`ArcSwap` of a `ConfigSnapshot { config, runtime, revision }`.

**Guarantees** (enforced in `ServerRunner::configure` and `LiveConfig`):

- Nothing stores a config or a runtime. A handler context and a frame each load one
  `ConfigSnapshot` when they start, and `ctx.config()` / `ctx.runtime()` read it, so each sees
  one consistent config throughout. Anything that reads later (a preview worker) clones
  `ctx.live_config()` and loads it each time it needs one.
- Only the runner changes the config: `LiveConfig::new` hands it the one `LiveConfigWriter`. A
  `SettingChange` is dispatched as an action (see [Dispatch ordering](#dispatch-ordering)) and
  applied to a copy; config and runtime are stored together and `revision` goes up. A handler
  does not see its own change; the action sent after it and the input queued behind it do.
- A toggle reads the config it is applied to, so two queued toggles cancel out.
- Only a theme can fail, to load; `GlobalRuntime::with_theme` loads it before anything moves, and
  on a failure the config stays as it was and the user gets a `UserNotification`.
- The theme switches on the same syntax loader, which resolves highlights against the new
  theme's scopes on each language's next use. Highlights resolved before the switch index the old
  scopes; they draw in the wrong colours until resolved again, and never panic:
  `Theme::highlight` is total.
- Every window is settled after a change. State derived from an earlier snapshot (a diff
  highlighted on a worker) records the `revision` it was derived at and is derived again when it
  is behind.

**Constraints:** a part of the config gets a setting action only if every reader takes it from
the snapshot when it needs it. Anything read once at startup (the leader key, the keymaps built
from it, the editor movement factory) has none; only review enforces this today. Plugins take
their options in their constructors and have no settings.

**Evolution:**

- Split `GlobalConfig` into the startup config and the live settings, and have
  `SettingAction::apply` take only the settings, so the type system enforces the constraint above.
- Give each highlight capture a fixed id when queries compile, and have each `Theme` map those ids
  to styles when it loads. A theme switch then changes nothing shared: no scope generation, no
  re-highlighting, and a worker holding an old snapshot stays consistent.
- Plugin settings: a typed extension map in the live settings (`settings.get::<LineNumbers>()`),
  with `SettingAction` applying to it the way it applies to core fields today.
- When widgets that derive state from the config multiply, replace polling `revision` in `settle`
  with an event carrying the old and new config, so each compares only the fields it reads.

## Client/server split (kdc + keydo_user_instance)

The editor runs as two processes: `kdc` (terminal client) and a detached `keydo_user_instance`
daemon per workspace, speaking tarpc over Unix sockets in both directions (requests one way,
render callbacks the other). The wire types live in `keydo_server_common`.

**Constraint:** the two binaries are built from different Cargo lockfiles (the workspace builds
`kdc`; `example_config` builds the daemon). The wire types embed third-party serde shapes (e.g.
`ratatui::buffer::Cell` inside `RenderPayload`), so if the two lockfiles resolve those crates to
different versions, the pair fails mid-session with opaque deserialization errors. The lockfiles
must keep the ratatui family (and any other crate whose types appear in `keydo_server_common`)
at identical versions — when bumping one side, bump both and rebuild/reinstall both binaries.
Reinstall with `--locked` so neither binary re-resolves dependencies on its own.

## References

- `crates/keydo_core/src/mode.rs` (mode identifiers + non‑empty mode stack)
- `crates/keydo_core/src/action/registry.rs` (action registry, bindings, dispatch)
- `crates/keydo_core/src/action/macros.rs` (inventory registration helpers)
- `crates/keydo/src/builder.rs` (registration order)
- `crates/keydo_core/src/window/window.rs` (focus + mode state on widgets)
