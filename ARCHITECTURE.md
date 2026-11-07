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
Keymaps resolve to actions; actions then dispatch to either a plugin or a widget.

### Kinds

- **Plugin actions** operate on plugin state or global behavior.
- **Widget actions** operate on a widget instance and require a valid widget type + mode.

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

## Settings (changing the config while keydo runs)

The config is compiled into the user's binary, so a change made while keydo runs lasts for the
session only. `keydo_core::settings` is the closed list of what can change: each `Setting` is
named by its path in `GlobalConfig` (`editor.soft_wrap.enable`, `theme.name`) and is a flag,
a number or text. Users reach them through `keydo_core_actions.set <name> <value>` and
`keydo_core_actions.toggle <name>`.

**Guarantees** (enforced in `ServerRunner::configure`):

- A change is a `(setting, edit)` sent with `DispatchBus::configure`. The runner applies it to a
  copy of the config between handlers and swaps the copy in, so every handler and frame reads
  one consistent config. A handler does not see its own change until the next message.
- A change to `theme.name` loads the theme before anything is swapped; if it fails to load, the
  config and runtime stay as they were and the user gets a `UserNotification`.
- The theme switches on the same syntax loader, which resolves highlights against the new
  theme's scopes on each language's next use. A worker still holding the previous runtime draws
  with the wrong colours until it next asks, and never panics: `Theme::highlight` is total.
- Every applied change is announced as `SettingChanged`, carrying the setting.

**Constraints:** a setting belongs in the list only if every reader takes it from `ctx.config()`
when it needs it. Anything read once at startup (the leader key, the keymaps built from it, the
editor movement factory) is not a setting. Plugin-owned settings would need a registry in place
of the static list.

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
