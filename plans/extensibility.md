# Extensibility plan — widget extension model

Goal: a small set of **composable, orthogonal primitives** that let plugins extend
widgets — including widgets defined in *other* plugins — without core blessing each
case. "Incredibly flexible" within Rust's constraints: no monkeypatching, so we lean
on declared seams + addressability rather than an open object model.

Legend:
- `[x]` shipped
- 🟢 exists, just needs exposing/plumbing (low risk)
- 🟡 new mechanism, named, no architectural change
- 🟠 new infrastructure — a real project
- ⚪ decision still open (see Open questions)

> The function signatures in this doc are **illustrative, not settled**. They exist to
> make the shape concrete. Bikeshed them against a real motivating plugin (below), not
> in the abstract.

---

## The model

Extending a widget decomposes into **direction of control** (who initiates) crossed
with **what gets extended**. We are deliberately a "layered declared seams" system
(the VS Code / pytest school), *not* an open/advice system (Emacs / Neovim Lua) —
Rust forecloses the latter, and encapsulation is what lets core and plugins evolve
without breaking each other.

| Primitive | What it extends | Direction | Status |
|-----------|-----------------|-----------|--------|
| **Bag** (`Extensions`) | typed state at a scope (instance / buffer / window / global) | push (extender reaches in) | `[x]` instance/buffer/window shipped (WS3); global deferred |
| **Pipeline** (generalized registry) | a host-owned value, by transform | pull (host folds during its own work) | 🟠 not started |
| **Events** (`KeydoEvent`) | reactions | push (emitter) / subscribe | `[x]` shipped |
| **Handles + reach** | act on an addressed instance | push (extender acts) | 🟢 partial |
| **Capability / name lookup** | find a widget without a type dep | — | 🟠 not started, defer |
| **Commands / actions** (`ActionRegistry`) | behavior via sanctioned verbs | push | `[x]` shipped |

Key relationships (these compose; they are not competitors):
- **Bag = where state lives; Pipeline = who gets called.** Orthogonal. A pipeline
  stage that needs per-instance memory parks it in that instance's bag — the only
  coupling, and usually unused (most contributors are stateless).
- **Handle = act on an instance; Capability/name = find an instance you didn't create.**
  Addressability gives you *act* cheaply; decoupled *find* still needs a name layer
  (which is the Pipeline/registry again).

---

## Workstream 1 — Pipeline (generalize the registry, once) 🟠

The recurring shape: a host owns a value `V`, N plugins contribute, host folds them
during its own render/input. `V` is `Vec<Segment>`, `Vec<GutterCell>`, `Decorations`,
`Vec<CompletionItem>`, the resolved keymap action. Five features, one shape.

**Do not** write a bespoke append-only registry per `V` (the gutter registry is the
first; append-only breaks the moment a plugin wants to reorder/wrap/hide another's
contribution). Write the fold engine **once**:

```rust
/// Written once. Keyed (stages removable/overridable), prioritized (order explicit),
/// transform-shaped (insert/remove/reorder/wrap — not just append).
pub struct Pipeline<Ctx, V> {
    stages: Vec<Stage<Ctx, V>>, // { key: PipelineKey, priority: i32, f: Box<dyn Fn(&Ctx, V) -> V + Send + Sync> }
}
impl<Ctx, V> Pipeline<Ctx, V> {
    pub fn register(&mut self, key: PipelineKey, priority: i32, f: impl Fn(&Ctx, V) -> V + Send + Sync + 'static);
    pub fn remove(&mut self, key: &PipelineKey);
    pub fn run(&self, ctx: &Ctx, initial: V) -> V; // fold in priority order
}
```

Each extension point is then a typed instantiation + **one `run()` call site** in the
host's render/input:
- status bar → `Pipeline<StatusCtx, Vec<Segment>>`
- gutter → `Pipeline<GutterCtx, Vec<GutterCell>>` (retrofit the existing registry)
- decorations / flash overlay → `Pipeline<RenderCtx, Decorations>`
- completion → `Pipeline<CompletionCtx, Vec<Item>>`
- keymap resolution → `Pipeline<KeyCtx, Option<Action>>`

What this buys: full transform power everywhere for free; one home for
ordering/priority/tracing ("who contributed what"); removal/override by key.

What it does **not** generalize away (the irreducible per-feature parts): the
`(Ctx, V)` type definitions, and the host call site — each widget must invoke its
pipeline at the right moment in its own render. The engine is generic; the wiring is not.

Tradeoff accepted: a transform over the whole collection means a misbehaving stage
*can* clobber others (no intra-pipeline encapsulation — the classic filter cost).
Mitigate with keyed priority + tracing, not by retreating to append-only.

Tasks:
- [ ] 🟠 `Pipeline<Ctx, V>` engine + `PipelineKey` + registration ergonomics ⚪ stage shape
- [ ] 🟡 First instantiation: **status segments** (motivator below) — proves the shape
- [ ] 🟡 Retrofit `GlobalGutterRegistry` onto `Pipeline` — proves it subsumes the existing registry
- [ ] 🟠 Decoration/overlay pipeline — unblocks Flash + `gw goto_word` (see flash blocker 1)

---

## Workstream 2 — Addressability (handles + reach) 🟢

We already have ~70%: stable `WidgetId`; id-keyed storage (`docked_widgets`,
`floating_widgets`, `main_widget`); typed `RenderHandle<T>` / `FocusHandle<T>`;
downcast-by-handle lookups (`get_focus_entry_mut`, `DockedEntry::as_any_mut`); and we
*already* do handle→`&mut T` dispatch — but only through the event door
(`on::<E>().target_render(handle).call(..)`).

**Constraint that shapes the API:** plugin code runs against `StagedWindowOps`, not
`&mut Window`. Reach is therefore *deferred mutation* (queue a closure at an address),
**not** a synchronous borrow. No `with_*` method can return a value from the widget.

Tasks:
- [ ] 🟢 Gap 1 — imperative reach: `with_render`/`with_focus` as a deferred
      `WindowCommand::WithWidget { id, f: Box<dyn FnOnce(&mut dyn Renderable) + Send> }`.
      Reuses the downcast dispatch we already have behind the event door.

  ```rust
  fn with_render<T: Renderable>(&mut self, handle: RenderHandle<T>, f: impl FnOnce(&mut T) + Send + 'static);
  fn with_focus<T: Focusable>(&mut self, handle: FocusHandle<T>, f: impl FnOnce(&mut T) + Send + 'static);
  ```
- [ ] 🟡 Gap 2 — discovery (handles to widgets you didn't create):
  ```rust
  fn find_render<T: Renderable>(&self) -> Option<RenderHandle<T>>;   // scan id maps for type_id match
  fn find_all_render<T: Renderable>(&self) -> Vec<RenderHandle<T>>;
  fn docked(&self) -> impl Iterator<Item = WidgetRef>;              // WidgetRef = { id, type_id }, untyped
  fn focused(&self) -> Option<WidgetRef>;
  ```
  Note: `find_render::<T>` requires depending on the crate that defines `T` — same
  "`TypeId` is the contract" coupling as the bag. Fine within a dep.
- [ ] 🟠 Gap 3 — capability/name lookup for *decoupled* cross-plugin find. **Defer**:
      don't build speculatively; this is the Pipeline/registry conversation and should
      be driven by a concrete plugin (the git-segment case).

---

## Workstream 3 — State scopes (fix the bag's granularity) 🟡

The bag is a *mechanism* (typed, type-keyed side storage). It shipped attached to one
scope — the widget instance — but plugin state has **four** natural lifetimes, and
forcing everything through per-widget storage is what pigeonholes us. Per-widget is not
*wrong* (it's right for view-local state like `ExpandHistory`); it's *incomplete and
slightly misplaced*. Precedent: Neovim `b:`/`w:`/`t:`/`g:`, Emacs buffer-local/frame/global.

| Scope | Owner | State that belongs here | Today |
|-------|-------|-------------------------|-------|
| **Instance / view** | a widget (`Renderable`) | `ExpandHistory` (tracks a selection → per view), Flash transient matches, a picker's matcher | `[x]` shipped |
| **Buffer / document** | `Buffer` (`buffer/core.rs:61`, shared `Arc<RwLock>`) | marks, diagnostics, folds, git signs, per-buffer options | ❌ **missing — the important one** |
| **Window** | `Window` | jumplist (vim: per-window), window-local options, layout state | ❌ missing |
| **Global / app** | editor / a registry | registers, kill ring, global marks, LSP client state | ❌ missing |

Current state is backwards from the demand: **two per-view bags (`Editor` *and*
`Document`, both per view) and zero per-buffer bag.** The split happened by accident of
"every `Renderable` gets one," not by lifetime. The killer case against per-widget-only
is shared buffers: a split view on one file is two widgets over one `Buffer`; marks and
diagnostics must live on the `Buffer` or they duplicate/desync.

**Principle: co-locate a bag on each owner with a distinct lifetime — do not centralize.**
A central `(Scope, TypeId)` store reintroduces borrow-splitting (`&mut owner` vs
`&mut its_state`) and manual cleanup. Co-located, the bag's lifetime ties to its owner
(drops when the buffer/window drops — free GC), borrows are natural (you already hold
`&mut Buffer` / `&mut Window`), and it composes with addressability for free: each
owner is already addressable (`BufferStore` by `BufferId`, the window directly), so
per-scope state is reachable with no new handle machinery.

Discipline: add scopes the motivators demand, not four empty bags.

Done (this branch, `widget-extensions`):
- [x] 🟡 **`Extensions` + `Extensible` moved to `crate::extensions`** (top-level), out of
      `tui::widget`, since the bag is a cross-cutting scope mechanism, not a widget concept.
      `tui::widget` keeps a re-export so existing `tui::widget::Extensions` paths still work.
- [x] 🟡 **Bag moved off `Renderable`** onto an `Extensible` trait (chose the trait over a
      derive macro — only ~3 owners carry a bag, so the macro wasn't worth a proc-macro
      crate; revisit if the owner count grows). Removed the field + 2 methods from all
      leaf/plugin widgets that never used it (input line, splash, status bar, toast,
      command palette, picker, file preview, test widgets).
- [x] 🟢 **Collapsed `Editor` + `Document` to one per-view bag** — dropped `Editor`'s,
      kept `Document`'s, migrated `ExpandHistory` (now `editor.document.extensions_mut()`).
- [x] 🟡 **`Buffer` (`buffer/core.rs`) now `impl Extensible`** — the per-buffer scope
      (marks, diagnostics, folds, git signs). Reachable via `BufferStore` / the buffer lock.
- [x] 🟡 **`Window` now `impl Extensible`** — the per-window scope (jumplist, window-local).

Remaining:
- [ ] ⚪ **Global scope** — defer until a plugin needs it (registers / kill ring).
      Decide owner then (editor struct vs a dedicated global store).
- [ ] Wire a real plugin through each new scope to validate ergonomics (jumplist →
      `Window`; marks/diagnostics → `Buffer`). The scopes exist; nothing consumes
      `Buffer`/`Window` yet.

---

## Motivating plugins (work these through as we build)

Each is a forcing function. Build the primitive against the plugin, not the abstraction.
The table maps each to the primitives it actually needs — note none of the flagship
plugins are gated on the bag (the part already shipped).

| Plugin | Bag | Pipeline | Events | Handles/reach | Render seam |
|--------|-----|----------|--------|---------------|-------------|
| **Status segment** (git branch, LSP status, cursor pos) | — | ✅ the motivator | maybe | maybe | — |
| **Jumplist** (`Ctrl-o`/`Ctrl-i`) | ✅ position stack (**window** scope, WS3) | — | ✅ "jumped far" | ✅ its own action | — |
| **Flash** (label jump) | transient | ✅ decorations | — | — | ✅ the blocker |
| **Gutter sign** (git diff, breakpoints) | — | ✅ retrofit | — | — | column |

### Primary motivator: status segment

The cleanest instance of "a plugin extends another plugin's widget." Today
`StatusBarWidget::render` (`plugins/keydo_status_bar/src/lib.rs`) is fully hardcoded —
left = `mode | buffer`, right = pending keys + `srv:/win:` debug. No other plugin can
contribute. The bag does **not** solve this: stuffing a `GitSegment` into the status
bar's bag does nothing, because only the status bar runs during its own render, and it
never iterates the bag. This is host-driven (pull) → it needs the Pipeline.

Target end state (decoupled, via a shared `StatusLine` contract crate — not the
status bar's concrete type):

```rust
for r in ctx.window().find_by_capability::<StatusLine>() {
    ctx.window().with_render_ref(r, |bar| bar.status_pipeline().register(
        key!("git.branch"), 50, |cx, mut segs| { segs.push(branch_segment(cx)); segs }
    ));
}
```

Working through this settles: the Pipeline stage shape (⚪), the status `(Ctx, V)`
types, and whether discovery needs the capability layer yet or can ride a type dep.

### Flash (label jump)

Already planned (see memory `flash-plugin-plan`): blocker 2 (expose syntax tree) DONE;
blocker 1 (decoration/overlay render seam) NOT STARTED — that seam *is* the decoration
Pipeline in Workstream 1. Flash needs: viewport geometry (`Document::visible_byte_range`
+ glyph positions, half-built), the decoration pipeline (to blit labels onto glyph
cells), and `KeyClaim` (shipped). The bag is irrelevant to it.

### Jumplist

Mostly buildable on shipped primitives — events (subscribe to a "cursor jumped far"
event to push entries) + its own `Ctrl-o`/`Ctrl-i` actions. The one new piece: its
position stack is **per-window** (vim semantics), so it wants the `Window` bag from
Workstream 3, not the editor bag. Good validation that the scopes are real — and a
reason to do the `Window`-scope task as part of this warm-up.

---

## Open questions (⚪ — decide with a real plugin in front of you)

1. **Pipeline stage shape.** Pure `Fn(&Ctx, V) -> V` (max power) vs. a named
   `trait Provider { fn contribute(&self, &Ctx) -> Contribution }` (safer, self-describing,
   but drifts back toward append). Leaning keyed transforms. Decide on status segments.
2. **Priority model.** Integer priority vs. before/after-by-key ordering (systemd/VS Code
   style). Integer is simpler; relational survives third-party insertions better.
3. **Pipeline granularity.** Transform the whole collection `V` (full power, can clobber)
   vs. per-item contribution (encapsulated, weaker). The tradeoff is openness vs. safety.
4. **Discovery coupling.** Is type-dep discovery (`find_render::<T>`) enough for the cases
   we care about, or do we need capability/name lookup now? Defer until a real decoupled
   cross-plugin case forces it.
5. **Bag stage shape for moving off `Renderable`** — `Extensible` marker trait vs.
   derive/attribute macro. Tracked as a task in Workstream 3, not parked here; this entry
   is just the open sub-decision (which mechanism).

---

## Suggested order

1. **Bag cleanup (WS3, cheap)** — collapse `Editor`+`Document` to one per-view bag and
   move the bag off `Renderable`. Small, isolated, stops the boilerplate spreading before
   we add more widgets. Do first.
2. **Jumplist** — warm-up; adds the **`Window`** bag (WS3) + a "jumped" event, validates
   scoped-bag + events end to end with no new seams.
3. **Status segment** — build `Pipeline` against it; settles stage shape + reach Gap 1.
4. **Gutter retrofit** — prove `Pipeline` subsumes the existing registry.
5. **`Buffer` bag (WS3)** — when the first buffer-scoped plugin lands (marks / diagnostics
   / git signs); likely alongside the gutter work.
6. **Reach Gap 2** (discovery) — once a second consumer wants it.
7. **Decoration pipeline → Flash** — the hard render seam, reusing the settled Pipeline.
