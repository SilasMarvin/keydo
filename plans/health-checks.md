# Plugin health checks — plan

Not scheduled. Written down because the LSP design surfaced it and `keydo_git` already needs it.

## The gap

`kdc --health` (`keydo_cli/src/health.rs`) checks configured languages against the filesystem:
is a grammar configured, is the shared library present, does it load. It is static — no daemon,
no running editor — which is right, because "is my toolchain installed" is the question you ask
when the editor *isn't* working.

It cannot check anything a plugin owns. Not an API limitation: `kdc` is built from the workspace
lockfile and plugins are linked into `keydo_user_instance`, built from the user config's. The two
never share code.

So nothing reports whether `git` is on `PATH`, and nothing would report whether a configured
language server resolves. Every plugin depending on an external binary has the same hole.

## Why this is not an argument for moving features into core

It would be, if health were the only lens. Accept "health cannot see it, so it belongs in core"
once and every feature with an external dependency gets promoted — git, formatters, debug
adapters, linters — and the plugin seam is decorative. The limitation is in the health seam.

## Shape

The user config binary *is* the editor instance (`ARCHITECTURE.md`), so it is the process that
knows which plugins exist. `kdc --health` runs its own core checks, then delegates to the user
binary for plugin checks — it already knows how to find and launch it
(`spawn_detached_keydo_server`). No daemon, no RPC.

Keep the trait small. A check returns text to print; the name comes from the plugin type, since
the registrar is already generic over `P` and can stamp `std::any::type_name::<P>()` rather than
making every plugin restate its own name.

```rust
pub trait HealthCheck: Send + Sync {
    /// Text to print under this plugin's heading. Multi-line is fine.
    fn check(&self, cx: &HealthContext) -> String;
}

// In setup:
registrar.register_health_check(LspHealth);
```

`HealthContext` carries the merged config and the runtime directories — no window, no buffers,
since this runs without an editor.

Core's existing grammar checks should move behind the same seam once it exists, so there is one
way to contribute health output rather than two.

## The cost to accept

Delegation means plugin checks are unavailable exactly when the user config fails to build — and
a broken config is a common reason to run health. So `kdc --health` must run its core checks
first and unconditionally, then attempt delegation and report `plugin checks unavailable:
<reason>` on failure. Core output is never lost; plugin output is best-effort.

It also adds a health mode to the `keydo` crate's entry point, which every user config inherits.

## Open

- Whether `HealthContext` should expose anything beyond config and runtime dirs. Wait for the
  second consumer to say.
- Whether returning `String` is enough, or the host should own formatting (status columns,
  colour) with the plugin returning structured entries. `String` first; structure when a second
  consumer proves the shape, per `plans/decorations.md`.
