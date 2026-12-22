# Rendering: current behavior and data flow

This document describes how rendering works today with a focus on the editor. It is a walkthrough
of the live code path and the core structs that make rendering and virtual text work.

The main render path is in `crates/keydo_core/src/tui/widget/document/mod.rs` and its helpers.

## 0) Widget rendering overview (TUI)

Rendering in keydo is widget-driven, and a frame only reads. Every widget implements `Renderable`,
whose `render(&self, area, buf, ctx)` receives:
- `area: Rect`, where it is drawn;
- `buf: ratatui::buffer::Buffer`, the draw target;
- `ctx: Ctx<'_, Of<Self>>`, what it reads: the config, theme and registries, every widget in its
  window, and its own handle and, for a widget that takes keys, its mode.

Three things happen to a widget, and only the first two can change it:

1. **A handler runs**: an action, an event, input or a key claim, with `&mut self` and a
   `&mut CtxMut<'_, Of<Self>>`.
2. **It settles**: `Renderable::settle`, with `&mut self` and a `&mut CtxMut<'_, Of<Self>>`, after
   anything that touched its window (0.3). This is where state that depends on where the widget is
   drawn is saved.
3. **A frame is laid out and drawn**, with `&self` and a `Ctx<'_, Of<Self>>`.

The rule the rest of this section follows from: **nothing worked out from where a widget is drawn
is stored on the widget.** Its area, its text area, where a character is on screen, where a popup
goes: each is worked out when asked for, from the widget's state and its area (0.1), by the same
code whether a handler or the frame is asking. So a read between two frames says what the next
frame shows, unless the call's own queued writes change it, and there is no first frame to wait
for. The one exception is the widget out of its
slot for its own handler (0.1): the window is laid out without its cursor, so a float placed
against that cursor can answer otherwise than the frame.

Some state does depend on where the widget is drawn *and* on its own past: the scroll position
follows the cursor from where it last was. That state is saved by `settle` and changed by asking:

| State | Asked for with | Worked out by | Saved by |
|---|---|---|---|
| A document's view | `Document::set_view`, `align_view`, or moving the cursor | `Document::laid` | `Document::settle_view` |
| A popup's scroll | `Scroll::ask` | `Scroll::top` | `Scroll::settle` |

Asking takes no size, so anything can ask, including a closure queued for another widget. Reading
never saves: `Laid::view` and `Scroll::top` answer with what was asked for applied.

### 0.1) The contexts

`crates/keydo_core/src/context/`

Every call is handed one of two contexts, typed by who the call is for:

- `Ctx<'a, S>` is what a call reads. It is `Copy`, and every read takes `self` and returns a borrow
  of `'a`, so a read can be kept while the call queues writes. Draw calls get only this.
- `CtxMut<'a, S>` is what a call reads and queues. It derefs to `Ctx<'a, S>`.

The scope `S` is `Global` (no window: a global event's plugin handlers), `InWindow` (one window:
plugin actions, inline key bindings, window events, parts) or `Of<W>` (one widget of type `W`).
Each scope has only its own methods, so asking for what a call does not have fails to compile: a
draw cannot queue or dispatch, a render-only widget has no mode, a windowless handler has no
window, a part cannot name the widget that draws it. `ctx.in_window()` and `ctx.in_window_mut()`
narrow a widget's context to its window, for a part or a helper. In a handler or settle the widget
is out of its slot, so reading it through the narrowed context is a bug (0.5); in a draw it reads
it as it stands.

A floating widget attached to another reads that widget with `ctx.host()`, in the mode it is in
now. A windowed handler sends an action or a window event to its own window with
`ctx.dispatch_action_here` and `ctx.dispatch_event_here`.

| Call | Context |
| --- | --- |
| `render`, `Focusable::cursor`, `Floatable::place` | `Ctx<'_, Of<Self>>` |
| `settle`, `handle_input`, widget action, key claim, widget listener, attachment action and settle | `&mut CtxMut<'_, Of<W>>` |
| Plugin action, inline key binding, `Attachment::detached` | `&mut CtxMut<'_, InWindow>` |
| Plugin event handler | `&mut CtxMut<'_, E::Scope>`: `Global` or `InWindow` |
| Part draw (`Document::laid`, a picker preview), status-line segment, action params | `Ctx<'_, InWindow>` |

Effects come in three classes:

- Window ops (mounting, removing, focus, modes, `reach`, listeners, showing a buffer) are queued
  and applied in order once the unit the call belongs to ends: the action, the event's delivery to
  the window, or the settle pass. A target gone by then is logged and skipped, so a widget mounted
  in a call can be focused in the same call. Until then its handle reads as `None`.
- Buffer-store writes (`insert_buffer`, `remove_buffer`, `retarget_buffers`) and both extension
  bags land at once.
- Config, the active root and mode are as the call began. A call lays each window out once, the
  first time it asks `placed()`, `cursor()` or `area_of` a float, and answers every later such read
  from that layout; tiled areas are worked out directly. A `Ctx` kept across a queued write still
  reads the window as it stood.

An event declares its scope: `type Scope = Global` is dispatched with `dispatch_event` to every
window's widgets and once to plugins with no window; `type Scope = InWindow` is dispatched with
`dispatch_event_in(window, payload)` to that window only, and dropped if it has closed.

The runner makes contexts through `CtxFactory` (feature `runner`), and tests through
`test::runtime::Stage` (feature `test-support`). The features keep a plugin from making a context
when it is checked on its own, which `mise run //:check` does for every plugin. They do not hold in
the assembled editor: Cargo turns a feature on for every crate in a build, and `keydo` turns on
`runner`. A plugin that declares either feature outside its dev-dependencies is a review failure.

### 0.2) Where a widget is: its area

A widget's area is the rectangle it is drawn in, a `Rect`.

- `render` and `Focusable::cursor` are handed it as `area`.
- A handler or settle gets its own widget's from `ctx.area()`, whether the widget is docked, main
  or floating, as the window stood when the call began. A float's is placed against the floats
  beneath it only, before its call. `None` means it is drawn nowhere.
- Any windowed context answers `ctx.area_of(id)` for any widget in its window, `ctx.main_area()`
  for the main widget, and `ctx.placed()` for every widget placed and where. Each answers with
  what has been placed by the time it is asked: in a handler or `render`, the whole window; while a
  float is placed, the docked and main widgets and the floats placed before it (0.4); in
  `Focusable::cursor`, the docked and main widgets, or every float when the focused widget floats.
- Only the window holds widgets. What a widget draws inside itself is a part of it, with no area
  of its own. The widget works out where the part goes and passes that in when it draws or
  settles the part. A document is a part (`Document::laid`, `Document::settle_view`), and so are
  an input line (`InputLine::render`, `cursor`) and a picker's preview (`PreviewWidget::render`
  and `settle`). No part implements `Renderable`.

A document is also laid out for a mode, which picks its gutters and decorations: the mode of the
widget it is drawn in, or `None` for one that takes no keys, such as a picker's preview. A widget
that takes keys reads its own with `ctx.mode()`. `Document::laid(area, mode, ctx)` takes the area,
the mode and a `Ctx<'_, InWindow>`, so no layout depends on which widget has focus.

### 0.3) Laying a window out and drawing it

`crates/keydo_core/src/window/window.rs`

- `Window::layout` works out where everything goes: docked widgets by priority, the main widget in
  what is left, then floating widgets by z-index (0.4), and the focused widget's cursor.
- `Window::paint` draws that layout, in that order.
- `Window::draw` does both and keeps the layout as what is on screen. That is the only thing a
  frame writes, and only the mouse reads it: a click is aimed at what was on screen, whatever the
  window has become since (`Window::widget_at`).

The runner settles every widget in a window after an action, input or a global event in it, a
config change, an edit from another window, or any event a widget took or a handler wrote into the
window for (`settle_widgets` in `crates/keydo/src/server/runner.rs`). Settling repeats while it
queues anything, at most `SETTLE_PASSES` times, then the runner draws. The main widget settles
first, then docked widgets by priority, then floats in placement order, each widget's attachments
right after it. `DispatchBus::redraw` only draws. A frame
therefore shows exactly what the last settle left, and drawing it twice, or not at all, changes
nothing. Because a draw holds no widget out of its slot, a widget's `render` can read every widget
in the window, itself included.

### 0.4) Floating widgets

Each is drawn on a blank of its own, filled with `ui.popup`.

`Floatable::place(&self, ctx) -> Option<Rect>` says where a floating widget goes: one rectangle, or
`None` to hide it. Floats are placed in z order, each with a `Ctx` made inside the layout pass:
`ctx.placed()` lists the docked and main widgets and the floats placed before it, `ctx.area_of`
answers from the same list, `ctx.main_area()` is the main widget's area, and `ctx.cursor()` is the
cursor of the focused widget when it does not float, found the first time a float asks. A hidden
widget is not blanked, drawn, hit by the mouse, or reported to the floats above it.

Floats are placed and drawn by z-index, except that one attached to another float goes just above
its host, so a float always knows where its host went. Floats settle in the same order.

That rectangle is all `place` hands on. `render` is given it as `area`, a handler reads it from
`ctx.area()`, and whatever else a draw needs it works out from the widget's state and that area, as
`place` did. The toasts work out how tall each one is in both (`ToastWidget::heights`).

A widget that draws in two places is two widgets. The completion list and the documentation beside
it are `CompletionPanel` and `CompletionDocs`. The list is attached to the editor with
`attach_floating_focus`, so it comes down when the editor leaves its mode, and the attach returns
its `ActiveHandle`. The documentation is attached to the list with `attach_floating_render_only(list,
docs, z, Lifetime::UntilDetached)`, so it comes down with the list. A render-only float takes no
keys, so it may be attached to a float that is itself attached if it lives `UntilDetached`; one
that takes keys may not, since its bindings would have nothing to lie over.

For popups beside the text, `keydo_core::tui::popup` places a rectangle against a cell within
bounds, clear of the rectangles it is told to avoid (`popup::beside`, `top_right`, `bottom_left`),
frames it (`PopupFrame`), scrolls it (`Scroll`), and draws a framed panel of markdown
(`MarkdownPanel`). A float passes `ctx.main_area()` as the bounds and the floats beneath it,
`ctx.placed().filter(|p| p.floating).map(|p| p.area)`, as what to avoid, which keeps completion
off the signature popup.

### 0.5) Reading other widgets from a handler: the detach invariant

A handler and a settle run through `&mut self`, while their context reads a live `&Window`. Those
two borrows would alias, so for the duration the widget is **detached**: lifted out of its store
slot, leaving `None` behind. The `&Window` therefore cannot reach it, and the two borrows are
disjoint. A draw detaches nothing.

`crates/keydo_core/src/window/detach.rs`

What a widget author can rely on, in a handler:

- Every *other* widget in the window is readable: `ctx.read(handle)`, `ctx.read_all::<W>()` by type,
  `ctx.read_main::<W>()` for the window's primary surface.
- Reading **yourself** with `read` or `read_main` is a bug, asserted in debug builds and `None` in
  release: you already hold your own `&mut`. `read_all` skips you. Floats placed during your call
  read you as absent.
- Identity reads (`focused_widget`, `main_widget`) and areas (`ctx.area()`, `area_of`) stay
  correct when they name the detached widget: the detach record keeps who it is, where it was
  placed and how it is docked.

Guarantees, and where they are enforced:

- **Exactly one widget is detached at a time.** `Window::with_detached` is the only way to detach;
  it hands its closure a `&Window`, so no `&mut Window` exists inside a detach to start a second
  one with. `take_widget` asserts it anyway.
- **Identity reads resolve through `Window::active_widget_optional`**, which consults the detach
  record before the store.
- The `Option` on the store slots exists only to make the hole representable. It is
  `pub(super)`; everything outside `window/` reads through a context.

Failure behavior: a handle to a removed widget reads as `None`; a restore that does not match the
detach record logs an error and leaves the record in place.

### 0.6) What is guaranteed, and what is not

Guaranteed, and by what:

- **A frame changes no widget, and a draw call has no writes.** `render`, `place`, `cursor`,
  `GutterRenderer::on_line`, `Window::layout` and `Window::paint` take `&self`, and `Ctx` has no
  queue, dispatch or extension write.
- **A read agrees with the frame after it.** The frame and every reader call the same functions:
  `Document::laid` for text, `Window::layout` for the window.
- **A mode set on a widget belongs to its type.** `set_mode::<M>` and `push_mode::<M>` take a
  `Handle<M::Widget>`.
- **Where a view ends up does not depend on which frames were drawn**, only on the handlers that
  ran, since only `settle` saves it and `settle` runs after each of them.
- **A timer's event is handled once it is due, or never.** `dispatch_event_after` and
  `dispatch_event_in_after` return a `Timer`; one cancelled or dropped before the runner comes to
  handle its event never delivers. Tests fire timers with `Stage::fire_timers`.

Not enforced by a type, so held by convention:

- A `Laid` holds its buffer's read lock until it is dropped. Borrowck stops `&mut Document` while
  one lives, not a write through another handle to the same buffer.
- `BufferReads::get` returns the buffer behind its lock, so a draw call could still write a
  buffer's text, and a widget that keeps a `DispatchBus` clone can dispatch from one. Don't.
- `place` and `render` should not read a clock or poll a worker for anything that changes the
  layout. Deliver it as an event and change state in the handler. The LSP loading widget is the
  exception: it reads its servers' progress in `place` and again in `render`.
- A narrowed context (`in_window`) made in a handler or settle must not read the widget it came
  from.

Failure behavior: a document nobody settles is still laid out and drawn correctly, every frame,
from the view it last saved.

What it costs: laying a document out walks every layout provider. The editor does that once per
settle, and a frame once for the paint, once for the cursor and once for each popup placed against
a character. A float's own call places the floats up to it first, finding the cursor only if one
asks. `ctx.placed()`, `ctx.cursor()` or `ctx.area_of` a float in a handler lays the whole window
out with its cursor, once per call.

How this evolves: split windows replace the dock arithmetic in `Window::docked_areas` with a layout
tree, and nothing above `Window::layout` changes. A new scope is one sealed impl in
`context/mod.rs`.

## 1) High-level render pipeline (editor)

**Entry points**
- `Editor::render` lays its document out in its area and paints it:
  `self.document.laid(area, Some(mode), ctx.in_window()).paint(buf, Some(cursor_style))`.
  - `crates/keydo_core/src/tui/widget/editor/editor.rs`
- `Document::laid` and `Laid::paint` are the editor's layout and paint.
  - `crates/keydo_core/src/tui/widget/document/mod.rs`

**Core flow**

`Document::laid(area, mode, ctx) -> Laid`:
1. Read-lock the buffer.
2. Ask the gutters how wide they are, which fixes the text area.
3. `ViewLayout::collect` runs the layout providers and lowers them into a `ViewLayout`: the
   `TextFormat` plus every piece of inline text and every block of virtual lines (section 5).
   `ViewLayout::annotations` turns it into the `TextAnnotations` the formatter walks.
4. Work out the view (scrolloff, anchor, offsets) with `resolved_view` (section 2).

`Laid::paint(buf, cursor_style)`:
5. Collect decorations for the visible lines, which the view fixes (section 5.1).
6. Create a `TextRenderer` bound to the ratatui buffer and viewport.
7. `Document::render_text` iterates `VisibleText`, the formatted graphemes of the rows in view, and
   draws them and the gutter beside them.

`Editor::cursor` lays the document out the same way and asks for the cursor's cell
(`Laid::cursor_cell`), so the terminal cursor is where the paint puts the character under it.

Key structs involved:
- `Document` (selection + the saved view)
- `Laid` (the document laid out in an area: what a frame shows)
- `DocumentFormatter` (stream of `FormattedGrapheme`)
- `VisibleText` (the part of that stream a view shows) and `Viewport` (position to cell)
- `TextRenderer` (draws graphemes into the TUI buffer)
- `TextAnnotations` (virtual text: inline annotations, line annotations)
- `ViewLayout` (the text format plus everything layout providers put into the text)
- `GlobalLayoutRegistry` (plugin-registered inline text and virtual lines)
- `GlobalDecorationRegistry` (plugin-registered painting anchored to buffer positions)
- `SyntaxHighlighter` (maps highlight events to a current style)

## 2) Document view position and scrolling

A `ViewPosition` is the visible origin of the viewport:
- `anchor`: a char index that is the logical origin for visual computations.
- `horizontal_offset` and `vertical_offset`: column/row offsets into the formatted view.

A `Document` saves one, and an alignment asked for and not yet settled. Both are private.
`resolved_view` gives the position a frame uses: the saved one moved by the alignment, then
scrolled by `updated_view_position` until the cursor is inside the scrolloff bounds, using
`visual_offset_from_anchor` and `char_idx_at_visual_offset` from
`crates/keydo_core/src/position.rs`. It changes nothing. `Document::laid` calls it for every reader;
`Document::settle_view` saves what it returns and spends the alignment.

Important notes:
- All visual positioning is computed by iterating `DocumentFormatter`, not by scanning raw text.
- Soft wrap and virtual text lines affect visual row/column calculations.
- If soft wrap is enabled, horizontal scrolling is forced to 0.
- The anchor is adjusted to keep the cursor within scrolloff bounds.
- Resolving a resolved view gives it back unchanged, so settling twice saves the same view.
- A text area with no rows or no columns leaves the view, and an alignment asked for, as they are.
- The view follows the cursor by the least it has to from where it was saved. That is why it has to
  be saved after every handler: two moves settled once can end somewhere else than the same two
  moves settled after each.

### 2.1 Asking what a frame shows

`Document::laid(area, mode, ctx)` is what an action reads the screen through:

- `Laid::shown()`: every grapheme of the text in view, as `Shown { char_idx, cell, width }` in
  text order.
- `Laid::cell_of(char_idx)` and `Laid::cursor_cell()`: where one character is, if it is in view.
- `Laid::view()`, `text_area()`, `layout()`, `text()`, `buffer()`: the view, the area clear of the
  gutter, the layout to measure a motion against, and the text they are all of.

It holds the buffer's read lock, so the cells and the text are of one revision; the caller must
not write the buffer while it lives. The lock is taken recursively, so another read of the same
buffer, a gutter laying it out again say, does not wait on a queued writer.

`shown` and `cell_of` walk `VisibleText` with `shown_at` (`document/visible.rs`), the walk
`render_text` paints from.

What a `Shown` is at the edges of the view:
- A wide grapheme whose first column is the view's last is listed and not painted.
- A grapheme cut by the view's left edge is not listed, though its remaining columns are styled.
- The end of the text is listed, as a grapheme of no chars.

A selection the asking action itself left out of bounds is not clamped until the widget is
settled, after the action.

## 3) Formatted graphemes (document -> render stream)

`DocumentFormatter` is the bridge between document text and on-screen positions.
It starts at the beginning of a document line. A long, soft-wrapped line may require
walking many offscreen graphemes before the first visible row.

`crates/keydo_core/src/tui/widget/document/formatter.rs`

Key structs:
- `FormattedGrapheme`
  - `raw: Grapheme` (actual glyph or synthetic glyph)
  - `source: GraphemeSource` (document vs virtual)
  - `visual_pos: Position` (row/col in the formatted layout)
  - `line_idx`: document line index at the start of the grapheme
  - `char_idx`: document char index at the start of the grapheme

- `GraphemeSource`
  - `Document { codepoints }`: backing text in the rope (codepoints count).
  - `VirtualText { style }`: inline virtual text not present in the rope, carrying an optional
    `StyleKey` resolved when it is drawn.

Virtual graphemes are those with `GraphemeSource::VirtualText`. They have:
- `doc_chars() == 0` so they do not advance document character positions.
- An optional `StyleKey` carried by the formatter (since syntax highlight is
  computed from document text and cannot color non-document text).

### 3.1 Grapheme processing and EOF behavior

`DocumentFormatter::advance_grapheme` yields graphemes in this order:
1. Inline annotations (virtual graphemes) before the document grapheme at `char_pos`.
2. A document grapheme from the rope.
3. A synthetic EOF grapheme (`GraphemeSource::Document { codepoints: 0 }`) once per stream.

The EOF grapheme is required for cursor positioning and to ensure the document has a
selectable end position even if the last line is empty.

### 3.2 Inline annotations (virtual inline text)

Inline annotations are inserted as *virtual graphemes* before a specific document
grapheme. They are created by `InlineAnnotation` and returned by
`TextAnnotations::next_inline_annotation_at`.

Inline annotation graphemes:
- Have `GraphemeSource::VirtualText`.
- Do not advance `char_idx`.
- Can carry a `StyleKey`, resolved against the theme when drawn.

### 3.3 Soft wrap integration

Soft wrapping is implemented inside `DocumentFormatter` using a word buffer.
The key behaviors are:
- Wrapping happens on word boundaries (`Grapheme::is_word_boundary`).
- Wrapping can inject a wrap indicator string, which is itself virtual text and takes the plain
  virtual-text style.
- Indentation carry-over is limited by `max_indent_retain`.
- The formatter injects wrap indicator graphemes with `GraphemeSource::VirtualText`.

This means the wrap indicator is a virtual grapheme; it has no document position.

## 4) Virtual text lines (line annotations)

Line annotations insert extra *visual lines* that are not part of the document.
These are used for things like diffs, diagnostics, or other inline blocks.

Relevant types:
- `LineAnnotation` trait (`text_annotation.rs`)
- `TextAnnotations::virtual_lines_at`

Key behavior:
- Line annotations are consulted at the end of each visual line.
- `DocumentFormatter` calls `virtual_lines_at` on newline boundaries and on soft-wrapped
  boundaries to account for extra lines.
- Each `LineAnnotation::insert_virtual_lines` returns a `Position` whose `row` is
  the number of lines reserved. These rows are added to the visual cursor row.

In other words: line annotations affect layout by reserving vertical space,
but do not produce graphemes themselves. The content of those rows is drawn by
`ViewLayout::draw_virtual_lines` (next section), which reads the same blocks the reservation
counts, so reserving N rows and drawing N rows is one owner's decision rather than two that have
to agree.

## 5) Layout: inline text and virtual lines

Anything that takes room on the screen comes from a layout provider. Plugins register one once and
it is called synchronously whenever a document is laid out (`Document::laid`) — for every frame,
every settle, and every handler that has to know where a character sits — so a provider has to be
cheap and to answer the same way for the same state.

`crates/keydo_core/src/tui/widget/document/layout.rs`

- Trait: `LayoutProvider`, with `enabled` as a cheap early-out and `layout` doing the work.
- Registry: `GlobalLayoutRegistry`, held as an `Arc` by every `Document` (handed over through
  `DocumentBuilder`) and by `RuntimeEnv`. Plugins register with `PluginRegistrar::register_layout`.

All three provider kinds are handed a `Ctx<'_, Global>` with no window of its own (config,
theme, global state) and a `DocumentView` (buffer id, rope, mutation epoch, primary cursor,
marks, and the per-view and per-buffer `Extensions` bags). The caller holds the buffer's read
lock, so a provider never locks its own buffer. A layout provider also gets the `TextFormat` the
host lays the text out with, and pushes into a `LayoutSink`:

- `inline_text(char_idx, text, style)` — text drawn before a character, pushing the rest of the
  line along.
- `virtual_lines(anchor_doc_line, lines, priority)` — rows drawn after a document line.

Important details:
- Layout must give the same answer for the same document, format and configuration.
  The host supplies the available width through `TextFormat`. It supplies no mode
  or visible line range to the layout provider.
- **Positions are buffer coordinates** (doc line / char index), never visual ones. Plugins never
  see `TextAnnotations` or `LineAnnotation`; outside `document/`, `TextAnnotations` cannot even be
  built, so nothing can lay text out without the providers.
- Blocks at one anchor stack by ascending priority, then by emission order.
  Inline text at a shared character position follows emission order.
- **Lowering is the host's half.** `ViewLayout::lower` drops what cannot be drawn (positions past
  the end), moves inline text back to a grapheme boundary, replaces line endings inside it with
  spaces, and merges blocks that share an anchor. The last line has no line ending, so its block is
  never reserved by the walk, only drawn after the final row.
- **Styles are `StyleKey`s**, resolved when drawn: what the theme sets for the key, or the key's
  own fallback.

A row can line up with the document's columns (`RowAlign::Text`, what a row standing in for text
wants) or stay at the view's left edge however far the text is scrolled (`RowAlign::View`, what a
row *about* the text wants). `keydo_git` registers `RemovedLinesLayout` for the removed lines of a
diff hunk, and `keydo_lsp` registers `DiagnosticLineLayout` for the message under the cursor.

## 5.1) Decorations: painting over what layout produced

Decorations paint; they never move text. Plugins register a provider once and it is called
synchronously every frame — the same pull-registry shape as gutters (section 6).

`crates/keydo_core/src/tui/widget/document/decoration.rs`

- Trait: `DecorationProvider`, with `enabled` as a cheap early-out and `decorate` doing
  the work.
- Registry: `GlobalDecorationRegistry`, threaded as an `Arc` and reached from a render
  context via `Ctx::decorations()`. Plugins register with
  `PluginRegistrar::register_decoration`.

A provider gets the `Ctx<'_, Global>` and `DocumentView` every provider gets, and `Visible`
(the doc lines in view and the mode the document is drawn in), and pushes declarative items into
a `DecorationSink`:

- `line_highlight(doc_line, style, priority)` — a full-width background over one
  document line.
- `range_highlight(range, style, priority)` — a style patched onto the text's own over a char
  range, such as a diagnostic's squiggle. Overlapping ranges merge low→high, so a foreground here
  replaces the syntax colour beneath it.
- `scope_highlight(range, scope, merge, priority)` — names what a char range is as a theme scope
  (`ScopeId`), drawn in place of the syntax highlight there. `ScopeMerge::Refine` gives way where
  the innermost grammar capture is that scope or one beneath it; `Replace` always draws it. A scope
  the theme does not style leaves the syntax highlight. The highest priority alone wins an overlap,
  ranked only against other scope highlights; range highlights still patch on top.
- `overlay(char_idx, grapheme, style, priority)` — one grapheme drawn in place of the text's
  grapheme at `char_idx`, such as a key of a jump label. The text and its layout are untouched:
  the overlay is drawn in the columns the grapheme it stands in for takes, any left over blanked,
  and is not drawn at all where it is wider. Its style goes over `ui.text`, so the syntax and
  range highlights of the text beneath do not show through; the selection still patches on top.
  The highest priority at a grapheme wins, then the one emitted last.

Important details:
- Positions use document lines or character indices.
- **Providers only add.** None reads another's output. Line highlights *patch* low→high, so a diff
  background composes under syntax foreground instead of erasing it.
- **Decorations are collected for the view being painted** (`Laid::decorations`, which reads the
  view `Document::laid` worked out), so the lines a provider is told are visible are the lines
  being drawn.

The host adds two marks of its own, for a document drawn in a mode (`Laid::cursor_marks`): the
cursor's line in `ui.cursorline`, beneath every provider's line highlights, and the bracket
matching the one under the cursor in `ui.cursor.match`, above every range highlight.

Indentation guides are not decorations; they are drawn directly in
`Document::render_text` via `TextRenderer::draw_indent_guides`. The `keydo_git` plugin
registers `DiffDecorationProvider` for the added and modified line tints of its inline diff,
`keydo_lsp` registers `DiagnosticDecorationProvider` for diagnostic squiggles and
`TokenDecoration` for semantic tokens, and `keydo_flash` draws its jump labels as overlays.

## 6) Gutters: plugin-rendered margins

Gutters are global renderers that draw into a fixed-width area to the left of the
document text. They are driven by the document renderer and are not part of the window
layout system.

Key points:
- Plugins register gutter renderers via `PluginRegistrar::register_gutter(renderer)`.
- A renderer reads only: `enabled`, `width` and `on_line` all take `&self`. Its width is asked
  whenever a document is laid out, by a handler as well as by a frame, since it decides where
  the text is.
- `Document::laid` asks the gutters enabled for the buffer how wide they are
  (`GlobalGutterRegistry::active`) and takes that off the text area.
- For each visual line (including virtual lines inserted by annotations), the paint calls each
  active renderer’s `on_line`.
- `enabled`, `width` and `on_line` receive the `Ctx<'_, Global>` and `DocumentView` every
  provider gets, and `GutterLines` (the document's area, line count, line-number offset, the mode
  it is drawn in). `on_line` also gets a `GutterLine` (doc/visual line, virtual/soft-wrap flags,
  selection/cursor info).
- The gutter is filled with `ui.gutter`, and beside the cursor's line with `ui.gutter.selected`
  over it, before any item is drawn.
- Renderers push `GutterItem` values (ordered `Span<'static>`), which are sorted and
  rendered left-to-right into the gutter area.

## 7) Styling and highlights

### 7.1 Syntax highlighting

`Document::render_text` wraps a `tree_house` highlighter in `SyntaxHighlighter`.
The highlighter produces a stream of `HighlightEvent` and highlight spans.

Key flow:
- `SyntaxHighlighter::update_pos` converts the next event byte offset to a char index.
- During render, while `grapheme.char_idx >= highlighter.pos`, we advance the highlighter.
- The current style is computed by patching `Theme::highlight` values on top of
  `ui.text` (the base text style).

### 7.2 Virtual text style

Virtual graphemes (`GraphemeSource::VirtualText`) are not part of the document,
so they cannot be highlighted by the syntax highlighter.

Instead:
- Inline annotations carry an optional `StyleKey`.
- Wrap indicators carry none and take `ui::TEXT`.
- When a grapheme is virtual, `Document::render_text` resolves that style against the theme and
  patches it on top of `ui::TEXT`. A run of graphemes in one style is resolved once.

### 7.3 Selection and decoration styles

A grapheme of the text is painted in layers, each patched over the one before, in this order:

1. `ui.text`.
2. The syntax highlight, with any applicable scope highlight from a decoration provider.
3. Decoration range highlights.
4. A decoration overlay (section 5.1), which replaces layers 2 and 3: the glyph and the style of
   the text it stands in for are not drawn.
5. The selection.

The selection is last, so nothing a decoration draws hides it. `GraphemeStyle::syntax_style`
carries layers 1 and 2 and `GraphemeStyle::overlay_style` the rest (`Document::render_text`).

## 8) TextRenderer: final drawing into the TUI buffer

`TextRenderer` is responsible for translating a `Grapheme` + style into the terminal
buffer (`ratatui::buffer::Buffer`).

Key methods:
- `cell_at`: the cell a position in the laid-out text is drawn in, through `Viewport::cell_at`.
- `draw_grapheme`: draws document and virtual graphemes.
- `draw_decoration_grapheme`: draws one grapheme of a virtual line at a position in the text.
- `draw_indent_guides`: overlay indentation guides after a line is rendered.

Whitespace and virtual text behavior:
- Whitespace rendering depends on `EditorConfig::whitespace`.
- For *virtual* graphemes, whitespace is rendered as plain spaces to avoid showing
  visible whitespace markers on synthetic content.
- Tabs are expanded based on visual column and tab width. Virtual tabs use a plain
  space expansion (`virtual_tab`).

Clipping behavior:
- `TextRenderer` enforces viewport row/col bounds and handles partial clipping
  when a document grapheme begins off-screen but extends into view.
- `cell_at` answers where a position in the text is drawn, or `None` when it is out of view. It is
  how render records the cursor's cell.
- A grapheme of a virtual line is drawn only when all of it is in view, so a wide glyph never
  crosses the viewport's right edge into a neighbouring widget.

## 9) Positioning and visual offsets

The positioning code lives in `crates/keydo_core/src/position.rs`. All conversions
between char indices and visual coordinates are built on top of `DocumentFormatter`.

Key APIs:
- `visual_offset_from_block` and `visual_offset_from_anchor`: compute visual positions
  using the formatter and honoring soft wrap + annotations.
- `char_idx_at_visual_offset`: convert visual row/col back into a document char index,
  while respecting virtual lines and virtual graphemes.
- `char_idx_on_text_row`: the same, but `Err(TextRowsAround)` when the row holds no document text,
  naming the nearest rows above and below that do, from one walk.
- `char_idx_at_visual_text_offset`: `char_idx_on_text_row` with a direction to settle those rows,
  which is what a movement over virtual rows uses.

Virtual lines are accounted for explicitly:
- If a target visual row falls inside a virtual line, `char_idx_at_visual_offset`
  returns the last real char index before that virtual line and a remaining
  `virtual_lines` offset.
- A line can open with rows of inline text alone. Those rows belong to the walk of the line before
  them, which is where the nearest text above them is.

### 9.1 Grapheme model

Graphemes are defined in `crates/keydo_core/src/graphemes.rs` and are used by
`DocumentFormatter` and `TextRenderer`.

Important details:
- `Grapheme::Tab` carries width derived from visual column and configured tab width.
- `Grapheme::Newline` is treated as width 1 for layout so it is selectable.
- Width uses `unicode_width` with a best-effort approximation for complex graphemes.

### Virtual graphemes vs document graphemes

- Document grapheme: comes from the rope, advances `char_idx` by its codepoint count.
- Virtual grapheme: inserted by annotations or wrap indicators, advances `char_idx` by 0.

This distinction is critical for cursor movement, selection behavior, and visual
positions computed from `DocumentFormatter`.

## 10) Rendering sequence summary (step-by-step)

1. `Editor::render` -> `Document::laid` -> `Laid::paint`.
2. The gutter width is computed, then `ViewLayout::collect` runs the layout providers and lowers
   them into a `ViewLayout`; its reservation is added to `TextAnnotations` as a line annotation.
3. `resolved_view` gives the view position, from the saved one, an alignment asked for,
   `visual_offset_from_anchor` and scrolloff. Nothing stores it: the last settle already did.
4. `Laid::decorations` runs the decoration providers for the lines in view, and a `TextRenderer`
   is constructed for the viewport.
5. `Document::render_text` creates:
   - `VisibleText`: a `DocumentFormatter` starting at the previous block checkpoint, which skips
     the rows above the anchor's and stops at the end of the viewport.
   - `SyntaxHighlighter` for the visible range.
6. For each `FormattedGrapheme` it yields:
   - On a new visual line: render the previous line's gutter, draw its indent guides, then a
     gutter row for each virtual row between the two lines, and — only once its doc line has
     actually ended, so soft-wrap continuations don't collide — draw its virtual lines.
   - On a new doc line: fill the line background from `LoweredDecorations::line_background`
     first, so the glyphs patch their foreground on top.
   - Advance syntax highlight state.
   - Choose styles (syntax style or virtual highlight).
   - Draw the grapheme via `TextRenderer::draw_grapheme`, or the decoration overlay standing in
     for it via `TextRenderer::draw_overlay_grapheme`.
7. After the loop, render the final line's gutter, draw its indent guides, fill in gutter rows for
   the virtual rows below it, and draw its virtual lines. Only the rows of a block that are in view
   are drawn.

## 11) Notes and constraints to keep in mind

- `TextAnnotations` requires layers to be sorted by `char_idx`, and can only be built inside
  `document/` (and in tests).
- Inline annotations are inserted before the document grapheme at the same `char_idx`.
- Virtual text lines are layout-only; their content is drawn by `ViewLayout::draw_virtual_lines`.
- The cursor has to stay on screen, on a row with text. A block of virtual lines taller than the
  view less both scrolloff margins can have rows that cannot be brought into view.

## 12) Where to look next

If you need to modify or extend rendering behavior, the most relevant files are:
- `crates/keydo_core/src/window/window.rs` (render order, widget store)
- `crates/keydo_core/src/window/detach.rs` (the detach invariant, cross-widget reads)
- `crates/keydo_core/src/tui/widget/document/mod.rs`
- `crates/keydo_core/src/tui/widget/document/formatter.rs`
- `crates/keydo_core/src/tui/widget/document/text_annotation.rs`
- `crates/keydo_core/src/tui/widget/document/layout.rs`
- `crates/keydo_core/src/tui/widget/document/decoration.rs`
- `crates/keydo_core/src/tui/widget/document/text_renderer.rs`
- `crates/keydo_core/src/position.rs`
- `crates/keydo_core/src/graphemes.rs`
