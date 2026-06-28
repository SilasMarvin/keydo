# Plugin action dispatch: linear scan → ActionId→plugin index

> Resolves TODO #6.
>
> Revisions after adversarial plan review (2026-06-28): pattern-match sites
> re-counted; error-path moved to startup panic (not runtime dispatch error);
> `RunnablePlugin::handle_action` simplified to drop `Option`; duplicate-plugin
> guard added in `KeydoBuilder::add_plugin`; runner-level test added;
> `ActionRegistry::plugin_owner` accessor dropped in favour of iterating
> `actions.actions()` directly; hand-rolled `Debug` for `ActionKind::Plugin`.

## Problem

`ServerRunner::dispatch_invocation` (`crates/keydo/src/server/runner.rs`,
around L751) handles `ActionKind::Plugin` by iterating every registered plugin
and calling `RunnablePlugin::handle_action` until one returns `Some(outcome)`:

```rust
for plugin in self.plugins.iter_mut() {
    match plugin.handle_action(&invocation.action, payload.as_ref(), &mut plugin_ctx) {
        Ok(Some(outcome)) => { handled = Some(outcome); break; }
        Ok(None) => {}
        Err(err) => { /* return */ }
    }
}
```

This is `O(P)` per dispatch where `P = number of plugins`. Each `handle_action`
also does a `HashMap::get` against the plugin's local `action_handlers` map
(`crates/keydo_core/src/plugin/mod.rs:547-560`).

Two facts make the scan pure overhead:

1. **Action IDs are globally unique.** `ActionRegistryBuilder::register_plugin_action`
   already rejects duplicates with `RegisterActionError::DuplicateActionId`. A
   given `ActionId` can only be registered by one plugin.
2. **The owner is known at registration time.** The
   `register_action!` macro (`crates/keydo_core/src/action/macros.rs:106`) submits
   a `PluginActionRegistration { plugin: TypeId, register: fn(...) }` that flows
   into `PluginRegistrar::register_typed_action_internal` (`crates/keydo_core/src/plugin/mod.rs:267`).
   The generic parameter `P` (the plugin type) is statically available there.

So this is a lookup, not arbitration. We can replace the iteration with a single
`HashMap<ActionId, usize>` indexed at registration.

## Constraints from AGENTS.md / SPEC.md

- No backward-compat shims: this is pre-user; pay down design debt now.
- "Default to generic, composable extension points": the index must be a reusable
  piece of infrastructure, not a runner-internal hack.
- "Make constraints and evolution paths explicit": document the 1:1 ownership
  invariant in code comments; the runner constructor panics loudly if a
  registered plugin action has no owner in the runner's plugin list.

## Design

### (A) Store owner TypeId on `ActionKind::Plugin`

`ActionKind::Plugin` becomes `Plugin { owner: TypeId }`. Every match site that
wrote `ActionKind::Plugin =>` or `matches!(..., ActionKind::Plugin)` updates to
`ActionKind::Plugin { .. }`. The `owner` field is `Copy + Send + Sync`.

**Why not a separate `plugin_owner: Option<TypeId>` field on `RegisteredAction`?**
Redundant with `kind == ActionKind::Plugin` and easy to desync. The
"Plugin action always has exactly one owner" invariant belongs in the type.

**`Debug` for the new variant.** `TypeId`'s `Debug` prints `"TypeId(0x1234...)"`,
which is noise in tracing logs. Implement `Debug` for `ActionKind` manually,
printing the owner plugin's type name via `std::any::type_name::<T>()` resolved
through a small `TypeId → &'static str` lookup table or `type_name_of_val`-style
helper. (See "Hand-rolled Debug" below.)

### (B) Runner builds `ActionId → plugin_index` index at startup

The runner owns `Vec<Box<dyn RunnablePlugin>>` and needs `ActionId → plugin
index`. The registry has `ActionId → owner TypeId`. Bridging them is a
`TypeId → plugin index` table that we build when the runner is constructed.

**Where to build the bridge:**
- **NOT** in the registry. Registry is metadata; plugin instances are runner state.
- **NOT** in `KeydoBuilder` alone. The builder doesn't dispatch.
- **YES** in `ServerRunner::new`. The runner already iterates plugin metadata
  at startup; it has both inputs (`&[Box<dyn RunnablePlugin>]` and
  `&ActionRegistry`).

`KeydoBuilder::add_plugin<P>` pushes `TypeId::of::<P>()` into a parallel
`plugin_type_ids: Vec<TypeId>` as it pushes the wrapper into `plugins`. Both
vectors are populated in lock-step — there is no API path that mutates one
without the other. The runner takes `plugin_type_ids` as a constructor argument.

### (C) Startup invariant check (panic, not runtime error)

`ServerRunner::new` iterates `actions.actions()`. For each
`ActionKind::Plugin { owner }`:

1. Look up `owner` in `plugin_type_ids`. If absent, **panic** with a message
   that includes the offending `ActionId` and the missing `TypeId`. This is a
   build/configuration bug — there is no runtime recovery from "registry says
   plugin X owns action Y, but plugin X isn't loaded".
2. Build `plugin_action_index: AHashMap<ActionId, usize>` keyed by `ActionId`,
   valued by the index in `self.plugins` corresponding to that `TypeId`.

A single `TypeId → usize` lookup table (`AHashMap<TypeId, usize>`) is built
first as part of the same loop, then consulted to translate `owner → idx`.

The panic-vs-RunnerError choice matters: returning a soft error at dispatch
time would let a startup bug surface at the first invocation, possibly far
from the misconfiguration. A startup panic is loud, immediate, and surfaces
the action ID and missing TypeId in one place.

### (D) Dispatch becomes a single direct call

Replace the loop in `dispatch_invocation`:

```rust
let idx = *self.plugin_action_index.get(&invocation.action).expect(
    "plugin action index missing for an action the registry knows about; \
     this is a ServerRunner::new invariant violation",
);
let outcome = self.plugins[idx]
    .handle_action(&invocation.action, payload.as_ref(), &mut plugin_ctx)?;
```

(`expect` is correct here because the invariant is enforced at startup; the
`expect` is unreachable at runtime in a healthy build.)

### (E) Simplify `RunnablePlugin::handle_action`

Today: `Result<Option<PluginActionOutcome>, PluginDispatchError>`. The `None`
branch means "I don't handle this action" (the linear-scan fallback). After
this change, every call to `handle_action` is a direct dispatch to the owner,
so `Option` is dead weight.

- Change `RunnablePlugin::handle_action` signature to
  `Result<PluginActionOutcome, PluginDispatchError>`.
- In `PluginWrapper<P>::handle_action`, the inner
  `action_handlers.get(action_id) else { return Ok(None) }` becomes
  unreachable. Replace with `debug_assert!(self.action_handlers.contains_key(action_id), ...)`
  followed by an unconditional call.
- Drop the `None | Some(Done) => {}` arm in `dispatch_invocation` (runner.rs:808).

`PluginActionOutcome::Done` is currently the only variant. If a future
non-trivial outcome variant lands, the dispatch site must handle it — but the
exhaustive match in `dispatch_invocation` already enforces that today.

### (F) Reject duplicate plugin types in `KeydoBuilder::add_plugin`

`add_plugin<P>` may be called twice with the same `P`. Today this is harmless
(no invariant broken). After this change, two wrappers with the same `TypeId`
would silently corrupt `TypeId → index` lookup at startup.

Add a `HashSet<TypeId>` to `KeydoBuilder`. On `add_plugin<P>`, check whether
`TypeId::of::<P>()` is already present; if so, return a new
`Error::DuplicatePluginType { type_id: TypeId }` variant. Document the
invariant in `KeydoBuilder`'s doc comment ("each plugin type may only be
added once").

### (G) Hand-rolled `Debug` for `ActionKind::Plugin`

To avoid `TypeId(0x...)` noise in tracing logs, implement `Debug` for
`ActionKind` manually. The owner plugin's name comes from
`std::any::type_name::<T>()` — but `TypeId` doesn't carry the name. We can't
do reverse-lookup from `TypeId` to `&'static str` without a side table.

Two reasonable approaches:

(a) **Store the type name alongside the TypeId.** Change
    `ActionKind::Plugin` to `Plugin { owner: TypeId, owner_name: &'static str }`.
    The `&'static str` is set by the registrar at registration time using
    `std::any::type_name::<P>()`. Costs 16 bytes per variant; pays for itself
    in log quality.

(b) **Resolve the name from the runner's plugin list.** The runner knows
    `Vec<TypeId>`; at log time it can produce a name for any TypeId in its
    list. But this requires the runner to pass a resolver to `tracing`, which
    is awkward.

(c) **Drop to debug-only formatting via a tracing helper** that the runner
    passes (or that lives on the `ActionRegistry`).

(a) is the simplest and most contained. The `&'static str` is trivially
available at the call site (`type_name::<P>()` is a const-context expression
in stable Rust for `P: 'static`).

I'll go with (a): `ActionKind::Plugin { owner: TypeId, owner_name: &'static str }`,
hand-rolled `Debug` printing `Plugin(<owner_name>)`.

## Concrete change list

### 1. `crates/keydo_core/src/action/registry.rs`

- `ActionKind::Plugin` → `ActionKind::Plugin { owner: TypeId, owner_name: &'static str }`.
- Hand-rolled `impl Debug for ActionKind` printing `Plugin(<owner_name>)` and
  `Widget { handler, bindings }` as today.
- `register_plugin_action<A>` takes a new `owner: TypeId, owner_name: &'static str`
  parameter, stores both.
- **No** new public `plugin_owner` accessor — the runner iterates `actions.actions()`
  directly.
- Drop the `#[derive(Debug)]` on `ActionKind` (replace with manual impl).

### 2. `crates/keydo_core/src/plugin/mod.rs`

- `PluginRegistrar::register_typed_action_internal`:
  - Change `self.actions.register_plugin_action::<A>()` to
    `self.actions.register_plugin_action::<A>(TypeId::of::<P>(), std::any::type_name::<P>())`.
- `RunnablePlugin::handle_action` signature:
  `Result<PluginActionOutcome, PluginDispatchError>` (drop the `Option`).
- `PluginWrapper<P>::handle_action`: replace the `else { return Ok(None) }` arm
  with a `debug_assert!` and an unconditional call.

### 3. `crates/keydo_core/src/action/mod.rs`

- `resolve_dispatch` match arm: `ActionKind::Plugin { .. } =>` (we don't need `owner`/`owner_name` here).

### 4. `crates/keydo_core/src/action/request.rs`

- `matches!(registered.kind(), ActionKind::Plugin)` → `matches!(registered.kind(), ActionKind::Plugin { .. })`.

### 5. `crates/keydo_core/src/action/search.rs` (tests only)

- Four `register_plugin_action::<…>()` calls → `register_plugin_action::<…>(TypeId::of::<TestPlugin>(), std::any::type_name::<TestPlugin>())`.
- (No updates to `crates/keydo_core/src/action/registry.rs` `mod tests` — it
  uses `register_widget_action` exclusively.)

### 6. `plugins/keydo_command_palette/src/lib.rs`

- `action_is_available`: `ActionKind::Plugin => true,` → `ActionKind::Plugin { .. } => true,`.
- `is_plugin = matches!(action.kind, ActionKind::Plugin)` →
  `is_plugin = matches!(action.kind, ActionKind::Plugin { .. })`.

### 7. `crates/keydo/src/builder.rs`

- Add `plugin_type_ids: Vec<TypeId>` and `seen_plugin_type_ids: HashSet<TypeId>`
  to `KeydoBuilder`.
- `add_plugin<P>` checks `seen_plugin_type_ids.insert(TypeId::of::<P>())`;
  returns `Error::DuplicatePluginType { type_id }` if false.
- Push `TypeId::of::<P>()` to `plugin_type_ids` alongside the wrapper.
- Pass both `plugins` and `plugin_type_ids` through `Keydo::build`.

### 8. `crates/keydo/src/lib.rs`

- `Keydo` carries `plugin_type_ids: Vec<TypeId>`.
- Forward to `ServerRunner::new`.

### 9. `crates/keydo/src/server/runner.rs`

- New field `plugin_action_index: AHashMap<ActionId, usize>`.
- `ServerRunner::new` signature gains `plugin_type_ids: Vec<TypeId>`.
- In `new`, build `type_id_to_index: AHashMap<TypeId, usize>` from
  `plugins.iter().zip(plugin_type_ids.iter())`. Then iterate
  `actions.actions()` and for each `ActionKind::Plugin { owner, .. }`,
  look up `type_id_to_index[&owner]` (panic if missing — startup invariant
  violation), insert `(action_id, idx)` into `plugin_action_index`.
- `dispatch_invocation`: the `ActionKind::Plugin { .. }` arm collapses to a
  single `self.plugins[idx].handle_action(...)` call. Drop the `Option`/loop/match
  ceremony around the outcome.
- Add `RunnerError` variants only if we find runtime paths that need them —
  the design says no.

### 10. Tests

- `crates/keydo_core/src/action/registry.rs`:
  - `register_plugin_action_stores_owner_type_id_and_name`: register an action,
    finish the registry, assert the stored `RegisteredAction.kind` exposes the
    correct `owner`/`owner_name`.
  - `widget_actions_do_not_have_owner`: register a widget action, assert its
    `kind` is `Widget { .. }` (not `Plugin { .. }`).
  - `plugin_action_debug_prints_owner_name`: assert `format!("{kind:?}")`
    contains the owner plugin's name.
- `crates/keydo_core/src/plugin/mod.rs` (new `#[cfg(test)] mod tests`):
  - End-to-end: construct a `PluginRegistrar<TestPlugin>`, register an action,
    finalize the registry, assert the registry's `Plugin { owner, owner_name }`
    has `owner == TypeId::of::<TestPlugin>()` and `owner_name` containing
    `"TestPlugin"`.
- `crates/keydo/src/server/runner.rs` (new `#[cfg(test)] mod tests`):
  - **Dispatch routing**: two plugins, each owning a distinct `ActionId`.
    Construct a `ServerRunner`. Call `dispatch_invocation` (or a thin
    helper extracted from it that takes the rest of the args by value) and
    assert the right plugin's handler fired and the other's didn't.
  - **Startup invariant panic**: register a plugin action for owner `P`, do
    NOT add a plugin of type `P`, assert `ServerRunner::new` panics.
- `crates/keydo/src/builder.rs`:
  - `add_plugin_rejects_duplicate_plugin_type`: register the same plugin type
    twice and assert the second call returns `Error::DuplicatePluginType`.

## Call-graph walk for the TypeId invariant

```
register_action!(OpenCommandPalette, CommandPalettePlugin::open)
  └─ macros::register_action! expands to:
       inventory::submit!(PluginActionRegistration {
           plugin: TypeId::of::<__Plugin>(),
           ...
       })
     where __Plugin = <<OpenCommandPalette as KeydoAction>::Target
                       as PluginTargetOf>::Plugin = CommandPalettePlugin
     (crates/keydo_core/src/action/macros.rs:152-165)

KeydoBuilder::add_plugin::<CommandPalettePlugin>(plugin)
  └─ (new) push TypeId::of::<CommandPalettePlugin>() to plugin_type_ids
  └─ (new) check seen_plugin_type_ids for duplicate
  └─ PluginRegistrar::<CommandPalettePlugin>::new(...)
  └─ registrar.register_inventory_actions()
       └─ for each PluginActionRegistration in inventory:
            if registration.plugin == TypeId::of::<CommandPalettePlugin>() {
                (registration.register)(ptr)
            }
          (crates/keydo_core/src/plugin/mod.rs:200-204)
  └─ registration.register(ptr) →
       registrar.register_typed_action::<OpenCommandPalette, _, _>(handler)
  └─ register_typed_action_internal
       └─ self.actions.register_plugin_action::<OpenCommandPalette>(
              TypeId::of::<CommandPalettePlugin>(),
              std::any::type_name::<CommandPalettePlugin>(),
          )
          (crates/keydo_core/src/plugin/mod.rs:280, now passing owner+name)
```

The `TypeId::of::<P>()` collected by `add_plugin` is *statically equal* to the
`TypeId::of::<P>()` used inside `register_typed_action_internal`, because
both are computed from the same `P` (the generic parameter of
`PluginRegistrar<'_, P>`). No runtime drift is possible.

## Why this is "design for the ideal future state"

- The plugin-as-source-of-truth principle — that any runtime looking at a
  `RegisteredAction` should be able to find its owner without consulting a
  parallel side table — gets encoded in the type.
- The runner's index is a pure cache of `O(1)` derivation; rebuilding it from
  registry+plugins is trivial if we ever want lazy construction or plugin
  hot-reload.
- Dropping `Option` from `RunnablePlugin::handle_action` removes a "what
  could go wrong here?" branch that no longer exists post-refactor. The trait
  API now says exactly what callers can rely on: "if I call you with an
  action id, you either handle it or error".
- The `KeydoBuilder::add_plugin` uniqueness check makes the
  one-plugin-instance-per-TypeId invariant explicit at the registration site
  rather than implicit in a startup panic downstream.

## Files touched (rough diff stats expected)

| File | + | - |
|---|---|---|
| `crates/keydo_core/src/action/registry.rs` | ~30 | ~15 |
| `crates/keydo_core/src/plugin/mod.rs` | ~120 (mostly tests) | ~10 |
| `crates/keydo_core/src/action/mod.rs` | ~1 | ~1 |
| `crates/keydo_core/src/action/request.rs` | ~2 | ~2 |
| `crates/keydo_core/src/action/search.rs` | ~4 | ~4 |
| `plugins/keydo_command_palette/src/lib.rs` | ~3 | ~3 |
| `crates/keydo/src/builder.rs` | ~25 | ~5 |
| `crates/keydo/src/lib.rs` | ~5 | ~1 |
| `crates/keydo/src/server/runner.rs` | ~80 (mostly tests) | ~30 |

## Validation

- `mise run //:check` after every meaningful step.
- `cargo clippy --all-targets --all-features` after the final change.
- `cargo test -p keydo_core` for the registry and plugin unit tests.
- `cargo test -p keydo` for the runner dispatch tests.
- `cargo test -p keydo_buffer_search` for the end-to-end builder test.
- `cargo test -p keydo_command_palette` to make sure the pattern match
  update is correct.

## Implementation order

1. Update `ActionKind` variant + manual `Debug` impl + `register_plugin_action`
   signature + search.rs test sites. Run `mise run //:check`.
2. Update `plugin/mod.rs` to pass `owner`/`owner_name` and simplify
   `RunnablePlugin::handle_action`. Run `mise run //:check`.
3. Update `action/mod.rs` and `action/request.rs` pattern matches. Run
   `cargo check -p keydo_core`.
4. Update `plugins/keydo_command_palette/src/lib.rs` pattern matches. Run
   `cargo check --manifest-path plugins/keydo_command_palette/Cargo.toml`.
5. Add `plugin_type_ids` to `KeydoBuilder`, `Keydo`, and `ServerRunner::new`.
   Build the dispatch index in `ServerRunner::new`. Add startup-panic invariant.
   Update `dispatch_invocation` for direct dispatch. Run `mise run //:check`.
6. Add `KeydoBuilder::add_plugin` duplicate-type guard. Run `mise run //:check`.
7. Write the new tests. Run `cargo test -p keydo_core -p keydo`.
8. Final `cargo clippy --all-targets --all-features`.
