# Decoration & annotation seam — plan

Goal: let a plugin draw onto a specific buffer's rendered view — paint labels/signs onto
glyph cells, restyle ranges of existing text — recomputed correctly every frame as the
viewport scrolls. The forcing function is **Flash** (label-jump): on a keypress, overlay
short labels on visible tokens, dim the rest, type a label to jump.

Guiding principle: **keydo is a library; expose primitives, not facades.** But a primitive
earns a public surface only when a real consumer proves the surface is right. Build the
seams that have a consumer now; leave the rest internal until one shows up. No speculative
plumbing.

> Superseded in part: what takes room on screen (inline text, virtual lines) now comes from
> `LayoutProvider` (`document/layout.rs`), so render and every movement measure the same text.
> `DecorationProvider` keeps only what paints. See RENDERING.md sections 5 and 5.1.
>
> Flash shipped as `plugins/keydo_flash`. Its labels are `DecorationSink::overlay` items, one
> grapheme drawn in place of another, and not the `Decoration` trait and `CellOverlays` adapter
> sketched below. Nothing dims the rest of the text.

---

## The three extension points (and why we expose two)

The buffer text render has exactly three places where something other than the core text
renderer can affect output. They are **not interchangeable** — they decompose by power:

| Primitive | Power | Restyle real text? | Reflow? | Status |
|-----------|-------|--------------------|---------|--------|
| `Decoration` trait (walk-time, `&mut TextRenderer`) | paint into cells + virtual lines | no — painted *before* the glyph | no | exists, internal (`text_decorations.rs:20`) |
| `overlay_style` slot (per-glyph `Style`) | restyle existing glyphs | **yes** | no | exists, selection-only (`mod.rs:420`) |
| `TextAnnotations` (inline / overlay / line) | insert virtual text | n/a | **yes** | exists, internal (`text_annotation.rs:300`) |

There is no fourth. Every decoration is some mix of **paint** (1), **restyle** (2), and
**reflow** (3). Restyle has since gained a second, narrower form: `scope_highlight`, which names a
range's theme scope for the syntax highlighting to draw (RENDERING.md section 5).

**Decision: expose paint + restyle now; do NOT expose reflow yet.**

- **Paint (`Decoration`)** — clean, owns-its-data trait, already runs every frame. Exposable
  correctly today, real consumer (Flash labels). Expose the *raw* trait, not a dumbed-down
  wrapper — capping its power defeats the point.
- **Restyle (`overlay_style`)** — already has a reference consumer in-tree: selection. We
  generalize an existing mechanism rather than invent one. Real consumer (Flash dim).
- **Reflow (`TextAnnotations`)** — a real primitive too, but exposing it *correctly* needs the
  borrowed-slice / frame-arena design, and there is **no consumer** to validate that API's
  ergonomics (no inlay-hints plugin). Shipping it now is speculative surface shaped by
  guesswork — exactly the junk we refuse to carry. Stays internal until inlay-hints or
  side-by-side diff forces its shape. The machinery is already there; wrap it when something
  needs it.

---

## Why no transformation pipeline

The broader extensibility plan (`plans/extensibility.md`, WS1) proposes a generic
`Pipeline<Ctx, V>` fold, listing `Pipeline<RenderCtx, Decorations>` as an instantiation. We
**do not** use it for decorations:

- Decorations are **additive and spatially composed**. The composition rule ("draw in order;
  higher patches over lower at a cell") is already implemented at the consumption sites:
  `style.patch(overlay_style)` (`text_renderer.rs:167`) and the `TextAnnotations` layer
  precedence (`text_annotation.rs:368`). A fold would re-implement merge logic that already
  exists.
- The fold's headline power — a stage rewriting another stage's collection — is a non-need
  here (nobody reorders another plugin's labels) and a clobber hazard. Keep the Pipeline
  ambition for **status segments**, where reorder/wrap is plausible. Decorations are the
  wrong motivator for it.

---

## Registration lifecycle: static set, dynamic state

Providers register once at plugin `setup()`. The set is frozen at build into
`Arc<[Box<dyn DecorationProvider>]>` — **lock-free at render** (no `RwLock` needed once the
set never mutates).

Activation is *state*, not *set membership*. Flash is a permanently-installed provider that
is dormant until armed; arming flips interior-mutable state the provider reads, gated per
frame by `enabled()`. We do **not** insert/remove providers at runtime — that buys only
lifecycle bugs (leak/double-insert/identity/ordering drift) and forces a lock on the render
path forever. Reserve a dynamic insert/remove registry for if/when runtime plugin loading
exists; it would need removal handles + explicit priority regardless, so nothing here is
wasted.

---

## What we build

### 1. `DecorationProvider` registry

Threaded Builder → Runner → `RenderContext`, mirroring the gutter plumbing
(`GlobalGutterRegistry`), but frozen lock-free after build.

```rust
pub struct DecorationContext<'a> {
    pub buffer: &'a Buffer,                  // → rope, .language.syntax (tokens), .extensions()
    pub visible_char_range: Range<usize>,    // host computes once via viewport_byte_range (mod.rs:226)
    pub view_position: ViewPosition,
    pub text_area: Rect,
    pub theme: &'a Theme,
    pub mode: ModeId,
}

pub trait DecorationProvider: Send + Sync {
    fn enabled(&self, _ctx: &DecorationContext<'_>) -> bool { true }
    fn decorate(&self, ctx: &DecorationContext<'_>, sink: &mut DecorationSink<'_>);
}

impl DecorationSink<'_> {
    pub fn add(&mut self, decoration: impl Decoration + 'static);          // the raw primitive
    pub fn style(&mut self, range: Range<usize>, style: Style, priority: i32); // restyle channel
}
```

Registration: `registrar.register_decoration_provider(...)` at setup.

### 2. Expose the `Decoration` trait as the public primitive

It already exists in `text_decorations.rs`; make it public/part of the plugin surface. A
plugin gets `&mut TextRenderer` at each grapheme's real laid-out position and can draw
anything (cells + virtual lines). This is the maximal-power surface. Boxes own their data,
so the lifetime is clean — no arena, no borrowed slices, no `unsafe` exposure (the
`RawBox`/`NonNull` internals stay internal).

### 3. One adapter built on the primitive: `CellOverlays`

A `Vec<(char_idx, grapheme, Style)>` that handles the monotonic-cursor protocol
(`reset_pos` / `decorate_grapheme` returning the next anchor) and the cell math internally.
Exists because that protocol is fiddly and ~90% of plugins just want "draw these glyphs at
these positions." Consumer: Flash labels. Power users skip it and `impl Decoration`.

### 4. Generalize `overlay_style`

From selection-only to a priority-merged set of `(Range, Style)` contributions, with
**selection refactored into the first built-in contributor**. This is the one invasive edit
(hot grapheme loop, `mod.rs:294-301` / `:420-425`) — but it's a net improvement:
de-specializes selection from a hardcoded case into an instance of the general mechanism.
Priority lives **only** on this channel, where overlap is semantically real (selection vs.
dim vs. search).

Flash's entire render contribution:

```rust
fn decorate(&self, ctx, sink) {
    let Some(s) = self.state.read().as_ref() else { return };
    sink.style(ctx.visible_char_range.clone(), self.dim, 0);
    sink.add(CellOverlays::new(s.labels.clone()));   // one box owns the whole set
}
```

---

## What we explicitly do NOT build

- **No `TextAnnotations` / virtual-text public API** — deferred until a reflow consumer exists.
- **No generic `Pipeline<Ctx, V>`** — composition already happens per-cell; a fold duplicates it.
- **No dynamic register/unregister** — static set; activation is state.
- **No decoration-level priority field** — decorations compose by registration order (last
  paint wins on a shared cell). Add ordering only when a consumer needs it.

---

## State scoping (per buffer / per view)

The registry is global; per-buffer scoping happens because `decorate` only acts on
`ctx.buffer` and reads that buffer's state. Provider state lives wherever its lifetime
belongs:

- **Buffer-scoped** (diagnostics, marks, git signs) → the `Buffer` extension bag (shared
  across splits — correct).
- **View-transient** (Flash's armed labels) → the provider's own interior-mutable state, or
  the `Document` bag if each split should label independently.

---

## Open items to verify while building

1. `draw_decoration_grapheme` (`text_renderer.rs:112`) subtracts `offset.row` but **not**
   `offset.col` — the adapter must do horizontal-scroll math itself. Confirm that's
   intentional, not a latent bug, before depending on it.
2. `visible_char_range` from `viewport_byte_range` needs `ceil_char_boundary` handling (as
   the highlighter does at `mod.rs:613`) to avoid an off-by-one at a multibyte boundary.
3. `Document::visible_byte_range()` / `syntax_node_at_cursor()` were discussed but never
   built (Flash needs them to find visible tokens). Build them as part of this; keeps
   viewport math in one place.

---

## Build order

1. `DecorationProvider` + `DecorationContext` + `DecorationSink` types.
2. Registry + Builder/Runner/RenderContext threading (frozen `Arc<[…]>`).
3. Generalize `overlay_style` (selection → first contributor) — the hot-loop edit.
4. `CellOverlays` adapter on the `Decoration` trait.
5. Stub Flash provider to prove the seam end to end (labels + dim), against compiling code.
6. Then the real Flash plugin (tokens via the now-exposed syntax tree, viewport helpers).
