---
id: 0001
title: "Plugin-Driven Widget Mode Transitions"
status: accepted
date: 2026-02-07
rfc: "../rfcs/0001-plugin-widget-mode-transitions.md"
deciders:
  - "silasmarvin"
---

# Decision

Accept RFC 0001 and add first-class plugin-facing widget mode transition primitives to the window
operations surface, with shared runtime mode/widget compatibility validation across immediate and
staged paths.

# Why (Rationale)

- Plugin developers currently cannot update widget modes through supported APIs, which blocks
  expected editor behaviors.
- Mode transitions belong in the same core operation surface as focus and widget lifecycle updates.
- Runtime `ModeId` transitions are required for plugin-driven and discovery-based workflows.
- Compatibility checks must be centralized to prevent invalid mode/widget pairings.
- Immediate and staged execution paths need equivalent semantics to avoid behavior drift.
- Explicit error outcomes improve debuggability and plugin developer experience.
- This is a generic extension seam, not a one-off plugin affordance, aligning with long-term
  architecture goals.

# Alternatives Considered

- Keep mode transitions internal to `Window` only: rejected because it preserves the plugin
  capability gap.
- Expose only typed generic transitions: rejected because it is insufficient for runtime
  `ModeId`-driven plugin flows.
- See RFC alternatives analysis:
  `../rfcs/0001-plugin-widget-mode-transitions.md#alternatives-considered`

# Consequences

- `WindowOps`, staged commands, and window internals will gain mode transition APIs and validation
  paths.
- Plugins can implement mode-switch behavior without unsupported internal access.
- Additional tests are required for staged snapshot consistency and mode validation failures.

# Follow-ups

- Implement the accepted RFC in core window/mode APIs and staged command handling.
- Add focused unit/integration tests for push/set/pop transitions and validation failures.
- Validate at least one in-tree plugin path that exercises runtime mode transitions.
