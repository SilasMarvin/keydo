# Context / Action / Event Renaming Plan

## Goals
- Eliminate ambiguous `Context` names and separate runtime scopes from metadata.
- Unify handler marker names across plugin, widget, and action paths.
- Align action payload/argument terminology and target scoping.
- Leave room for staged vs immediate window operations without leaking impl details.

## Current Findings
- Runtime contexts: `EventContext`, `PluginExecutionContext`, `WidgetInputContext`, `WidgetRenderContext`, `KeybindExecutionContext`.
- Metadata previously misnamed as context: `WidgetActionContext` (now `WidgetActionBinding`) is (mode, widget_type) binding metadata.
- Handler marker drift:
  - Plugins: `Stateless`, `Stateful`, `StatelessWithContext`, `StatefulWithContext`.
  - Plugin actions: `StatelessAction`, `StatefulAction`, `StatelessActionWithContext`, `StatefulActionWithContext`.
  - Widgets: `EventHandlerWithContext`, `EventHandlerWithoutContext`.
- Action surface mixes “Args” and “Payload” (`ActionArgsTrait`, `ActionPayloadParser`) and uses `Target` with helper traits `WidgetTargetOf`, `WidgetActionIn`.
- Indirect action requests are modeled as events: `InvokeAction`, `InvokeActionByName`, `InvokeCommandLine`.

## Proposed Renames (breaking; do together)
1) Contexts
   - `WidgetActionContext` → `WidgetActionBinding` (metadata).
   - `WidgetEventContext` → `WidgetInputContext`.
   - `WidgetRenderContext` stays (clear).
   - `PluginContext` → `PluginExecutionContext`.
   - `KeybindContext` → `KeybindExecutionContext`.
   - Consider `EventContext` → `EventQueue` (if we want non-runtime “context” reserved).

2) Handler Markers (unify adjectives + suffix `Ctx` for context-aware)
   - Plugins (events): `Stateless`, `Stateful`, `StatelessCtx`, `StatefulCtx`.
   - Plugin actions: `StatelessAction`, `StatefulAction`, `StatelessActionCtx`, `StatefulActionCtx`.
   - Widget listeners: `StatelessWidget`, `StatefulWidget`, `StatelessWidgetCtx`, `StatefulWidgetCtx`.

3) Actions API
   - Rename `ActionArgsTrait` → `ActionParams` and `ActionArgsHelp` → `ActionParamsHelp`.
   - Rename `Payload` associated type → `Params` across `KeydoAction`.
   - Rename `ActionPayloadParser` → `ActionParamsParser`.
   - Collapse `Target` + `WidgetTargetOf`/`WidgetActionIn` into `Scope` enum:
     - `ActionScope::Plugin`
     - `ActionScope::Widget { widget: TypeId }`
   - Provide helper types: `PluginScope`, `WidgetScope<W>`.

4) Command vs Event
   - Replace `InvokeAction`, `InvokeActionByName`, `InvokeCommandLine` with `ActionRequest::{ById, ByName, ByCommandLine}` enum.
   - Keep these off the general event bus or clearly prefix as `ActionRequested*` to avoid confusion with real domain events.

5) Window access surface
   - Standardize `window()` on contexts to return either `ImmediateWindowOps` or `StagedWindowOps` via a `WindowAccess` trait:
     - `type WindowOps<'a>; fn window(&'a mut self) -> WindowOps<'a>;`
   - Make fields private; expose intentional methods instead of mixed `pub`/`pub(crate)`.

## Migration Steps (suggested order)
1. Rename metadata type: `WidgetActionContext` → `WidgetActionBinding`; adjust registries and snafu errors.
2. Rename runtime contexts and update constructors/exports.
3. Normalize handler marker names; update impl blocks + binder types.
4. Actions API pass: `Payload`→`Params`, args helpers, parser aliases.
5. Replace invoke events with `ActionRequest` enum and route in server.
6. Expose `WindowAccess` trait and update contexts to use it.
7. Run `cargo fmt`, `cargo clippy --all-targets --all-features`, and targeted `cargo test -p keydo_core`.

## Naming Guidelines (going forward)
- Use `*Context` only for runtime execution scopes passed to handlers; metadata uses `*Binding` or `*Spec`.
- Prefer `Params` for user-supplied action inputs; reserve `Payload` for transported data blobs.
- Handler marker names: `Stateless`/`Stateful` plus optional `Ctx` suffix to mean “receives context”.
- Suffix runtime contexts with role: `PluginExecutionContext`, `WidgetInputContext`, `KeybindExecutionContext`, `RenderContext`.
- Keep targets/scope explicit with nouns (`PluginScope`, `WidgetScope<T>`) instead of markers like `PluginTarget`.
- Avoid verbs in type names; use nouns for data/metadata, adjectives for marker types, verbs for methods.
- Keep fields non-public unless part of the API contract; expose capabilities via methods/traits.
