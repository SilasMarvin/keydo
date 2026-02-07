---
id: 0001
title: "Plugin-Driven Widget Mode Transitions"
status: accepted
date: 2026-02-07
reviewers: []
---

# Summary

Add first-class mode transition APIs to `WindowOps` so plugin and widget event handlers can push,
replace, and pop widget modes through the same supported execution surface used for focus and
widget lifecycle operations.

This RFC introduces:
- mode transition commands in staged window operations
- runtime mode-to-widget compatibility checks for `ModeId` transitions
- explicit failure behavior for invalid transitions

# Context / Problem

Today, plugin code can mutate window structure and focus via `ExecutionContext::window_ops()`, but
it cannot change a focusable widget's mode.

Current state in core:
- `Window::push_mode<M>()` exists, but it is generic and not exposed through `WindowOps`.
- `WindowOps` has no `push_mode`, `set_mode`, or `pop_mode` methods.
- staged operations (`StagedWindowOps` + `WindowCommand`) have no mode command variants.

This creates a hard extension seam break:
- plugin developers cannot implement mode-switch flows (for example normal/insert/visual style
  behavior) without unsupported internal access.
- mode changes cannot participate in the same staged command path as other event-driven window
  updates.

# Goals

- Provide an explicit, supported API for plugin-driven mode transitions.
- Keep mode safety guarantees: a mode can only be applied to compatible widget types.
- Support both immediate and staged execution paths with equivalent semantics.
- Make mode transition failures explicit and debuggable.

# Non-Goals

- Redesigning keymap resolution, action dispatch, or mode registration syntax.
- Introducing per-plugin mode namespaces or dynamic unloading.
- Changing existing mode IDs or existing built-in mode behavior.

# Proposed Design

Add mode transition operations to `WindowOps`:
- `push_mode<W: Focusable>(&mut self, handle: FocusHandle<W>, mode: ModeId) -> Result<(), WindowError>`
- `set_mode<W: Focusable>(&mut self, handle: FocusHandle<W>, mode: ModeId) -> Result<(), WindowError>`
- `pop_mode<W: Focusable>(&mut self, handle: FocusHandle<W>) -> Result<Option<ModeId>, WindowError>`

Behavior:
- `push_mode` pushes a new top mode onto the widget `ModeStack`.
- `set_mode` replaces stack head and clears history (`ModeStack::set` semantics).
- `pop_mode` restores previous mode if available; returns `Ok(None)` when at base mode.

Validation model:
- Extend mode registry metadata to include owning widget `TypeId`.
- Validate requested `ModeId` against target `FocusHandle<W>` widget type at runtime.
- Return typed `WindowError` variants for:
  - missing widget for mode transition
  - wrong widget type for handle
  - mode id missing registration
  - mode registered for a different widget type

Staged ops:
- Add `WindowCommand` variants for mode transitions.
- Update `StagedWindowOps` to mutate snapshot mode state when staging transitions.
- Ensure staged snapshot tracks `focused_widget.mode` and `focusable_modes` consistently.

Immediate ops:
- `ImmediateWindowOps` delegates to `Window` mode transition methods with identical validation.

`Window` surface:
- Keep current generic helper(s) where useful for internal compile-time-safe paths.
- Add runtime `ModeId`-based transition methods used by `WindowOps`.

# Invariants

- A mode transition never applies a mode to an incompatible widget type.
- Missing or invalid mode IDs never silently succeed.
- Immediate and staged mode transitions produce the same visible mode state after command
  application.
- `WindowSnapshot` mode state remains internally consistent for all focusable widgets after staged
  transitions.
- `pop_mode` never removes the final base mode from a widget.

# Development Principles Alignment

- [x] I reviewed the development principles and verified this RFC aligns with them.
- Reference: `docs/development-principles.md`
- Principle 1 (future state): Mode transitions become a first-class operation in the core window execution model instead of ad-hoc internal access.
- Principle 2 (clean design over compatibility debt): We add explicit APIs and command variants now instead of preserving a missing plugin seam.
- Principle 3 (generic and composable extension points): The same `WindowOps` primitives are available to all plugins/widgets without special-case mode mutation paths.
- Principle 4 (developer experience): Plugin authors get predictable mode transition APIs with explicit error contracts.
- Principle 5 (explicit constraints and evolution paths): Mode compatibility and failure behavior are specified as invariants and enforced in one validation path.

# Alternatives Considered

## Alternative 1

Keep mode transitions internal to `Window` only and avoid exposing them via `WindowOps`.

### Pros

- No immediate API surface expansion.
- Minimal short-term implementation work.

### Cons

- Does not solve plugin capability gap.
- Encourages unsupported workarounds and inconsistent runtime behavior.

## Alternative 2

Expose only a generic typed API (`push_mode<M: Mode>(handle: FocusHandle<M::Widget>)`) and do not
add runtime `ModeId` operations.

### Pros

- Strong compile-time widget/mode compatibility where call sites know `M`.
- Reuses existing generic `Window::push_mode<M>()` pattern.

### Cons

- Insufficient for dynamic/plugin-driven mode selection where the mode is discovered at runtime.
- Forces plugin authors into type-driven branching and reduces composability for registries and
  command palettes that reason over `ModeId`.

# Migration / Rollout Plan

- Add new `WindowOps` methods and `WindowCommand` variants.
- Implement runtime validation in core `Window` mode transition helpers.
- Update staged snapshot mutation logic for mode transitions.
- Migrate internal call sites to use `WindowOps` mode APIs where relevant.
- Add at least one plugin integration path that uses the new API in-tree (or test harness
  equivalent) before treating capability as complete.

# Testing Plan

NA -- simple change not requiring testing.

# Risks & Failure Modes

- Risk: stale staged snapshot updates produce wrong mode in subsequent staged operations.
  - Mitigation: centralized snapshot mutation helpers and focused staged-mode tests.
- Risk: runtime validation logic drifts between immediate and staged paths.
  - Mitigation: route both paths through shared `Window` validation functions where possible.
- Risk: plugins can trigger frequent transitions and create noisy failure logs.
  - Mitigation: return typed errors and keep error logging at call boundaries with context.

# Open Questions

None.

# Decision Log

- 2026-02-07: RFC created and submitted for review.
- 2026-02-07: Decision `ACCEPT`. ADR: `docs/adrs/0001-plugin-widget-mode-transitions-adr.md`.
  Implementation is authorized to proceed.
