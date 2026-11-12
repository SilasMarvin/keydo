# Rendering: current behavior and data flow

This document describes how rendering works today with a focus on the editor. It is a walkthrough
of the live code path and the core structs that make rendering and virtual text work.

The main render path is in `crates/keydo_core/src/tui/widget/document/mod.rs` and its helpers.

## 0) Widget rendering overview (TUI)

Rendering in keydo is widget-driven. Every widget implements `Renderable` and receives:
- `area: Rect` (the allocated region),
- `buf: ratatui::buffer::Buffer` (the draw target),
- `ctx: ViewContext` (config/theme/runtime access, plus live reads of the *other* widgets in
  the window — see 0.1),
- `current_widget_context: CurrentWidgetContext` (this widget's own id, type, and mode).

The last two are a pair: a widget cannot look itself up through `ctx`, so its own identity is
handed to it directly. Section 0.1 explains why.

At runtime the UI layer composes widgets and calls their `render` methods. The editor path is:
`Editor::render` -> `Document::render_with_context` -> `Document::render_text`. The document widget
is therefore the main renderer for buffer content, but the same `Renderable` contract is used by
other widgets (input line, status line, etc.).

This matters because the document rendering code is *just another widget*; it doesn’t own the
overall terminal frame and should never rely on global coordinates or side effects outside the
`buf` and `area` it was given.

### 0.1) Reading other widgets: the detach invariant

A widget renders through `&mut self`, but `ViewContext::window()` hands it a `WindowView` backed
by a live `&Window`. Those two borrows would alias, so for the duration of its own `render` (or its
own event/input handler) the widget is **detached**: lifted out of its store slot, leaving `None`
behind. The `&Window` therefore cannot reach it, and the two borrows are disjoint.

`crates/keydo_core/src/window/detach.rs`

What a widget author can rely on:

- Every *other* widget in the window is readable: `read_focus` / `read_render` by handle,
  `iter_focus` / `iter_render` by type, `main_ref` for the window's primary surface.
- Reading **yourself** returns `None` — you already hold your own `&mut`. This is not an error and
  is logged only at debug level. Your own id/type/mode arrive via `CurrentWidgetContext`.
- Identity reads (`focused_widget`, `main_widget`) stay correct even when they name the widget that
  is currently detached. Nothing downstream carries a "who is detached" token.

Guarantees, and where they are enforced:

- **Exactly one widget is detached at a time.** `Window::with_detached` is the only way to detach;
  `take_widget` / `restore_widget` are private to `detach.rs` so the pair cannot be split across
  call sites. This is enforced by the borrow checker: `with_detached` hands its closure a `&Window`,
  so no `&mut Window` exists inside a detach to start a second one with. `take_widget` asserts it
  anyway, since a second detach would leave a slot no read can resolve.
- **Identity reads resolve through `Window::active_widget_optional`**, which consults the detach
  record before the store. A read that goes straight to the store misses the detached widget and
  answers with the wrong one. Store-direct reads are safe when they take `&mut Window`, which a
  detach excludes; `Window::compute_cursor` takes `&self` and is safe only by running after the
  render pass.
- The `Option` on the store slots (`docked_widgets`, `floating_widgets`, `main_widget`) exists only
  to make the hole representable. It is `pub(super)`; everything outside `window/` goes through
  `WindowView`.

Failure behavior: a handle to a removed widget reads as `None` (quiet, ordinary lifecycle); a handle
whose widget changed type logs an error and reads as `None`; a restore that does not match the
detach record logs an error and leaves the record in place.

### 0.2) Render order, and what it means for cross-widget reads

`Window::render` draws in this order: docked widgets (by priority), then the main widget, then
floating widgets (by z-index).

`crates/keydo_core/src/window/window.rs`

A docked widget therefore renders **before** the main widget. That matters when a docked widget
reads the editor:

- **Cursor and selection state is current**, having been updated by the action that ran before this
  frame. A selection past the end of a shrunken buffer is clamped by `Document::settle`, which runs
  before the frame, not by render.
- **Viewport state is one frame stale.** `DocumentState::view_position` and `last_area` are stored
  by `Document::render_with_context` (section 2), which has not run yet when a docked widget
  renders.

This is why the status line's percentage tracks the cursor rather than the scroll offset. The view
position the frame will use is a pure function of the document's state (`resolved_view`, section 2),
so what is missing for a viewport indicator is only the text area, which arrives with the draw.

A floating widget is placed and rendered in one detach: `Floatable::place` runs first, told the
cursor, its host and where the floats below it drew, and returns a `FloatPlacement`; the window then
blanks the placement's parts and renders the widget into its area straight after, so layout kept in
`place` is current in `render`. A hidden placement is not blanked, rendered, hit by the mouse, or
reported to the floats above it.

For popups beside the text, `keydo_core::tui::popup` places a float against a cell
(`FloatSpace::beside`, within `FloatSpace::main`, clear of the docked widgets), frames it
(`PopupFrame`), scrolls it (`Scroll`), and draws a framed panel of markdown (`MarkdownPanel`), laid
out by `keydo_core::tui::markdown::Prose` with code highlighted by `FenceHighlighter`.

## 1) High-level render pipeline (editor)

**Entry points**
- `Editor::render` delegates to `Document::render_with_context`.
  - `crates/keydo_core/src/tui/widget/editor/editor.rs`
- `Document::render_with_context` is the primary editor render entry.
  - `crates/keydo_core/src/tui/widget/document/mod.rs`

**Core flow**
1. Read buffer + config + theme + syntax loader.
2. Compute the gutter width, which fixes the text width.
3. `Document::layout_at` runs the layout providers and lowers them into a `ViewLayout`: the
   `TextFormat` plus every piece of inline text and every block of virtual lines (section 5).
   `ViewLayout::annotations` turns it into the `TextAnnotations` the formatter walks.
4. Compute view state (scrolloff, anchor, offsets) with `resolved_view`, and store it.
5. Collect decorations for the visible lines, which the new view position fixes (section 5.1).
6. Create a `TextRenderer` bound to the ratatui buffer and viewport.
7. `Document::render_text` iterates `VisibleText`, the formatted graphemes of the rows in view,
   draws them, and lists each grapheme of the text with the cell it is shown in. Render stores the
   cursor's as `DocumentState::cursor_cell`. `Editor::cursor` reads that cell, so the terminal
   cursor is never a second calculation.

Key structs involved:
- `Document` (editor state + view position)
- `DocumentFormatter` (stream of `FormattedGrapheme`)
- `VisibleText` (the part of that stream a view shows) and `Viewport` (position to cell)
- `TextRenderer` (draws graphemes into the TUI buffer)
- `TextAnnotations` (virtual text: inline annotations, line annotations)
- `ViewLayout` (the text format plus everything layout providers put into the text)
- `GlobalLayoutRegistry` (plugin-registered inline text and virtual lines)
- `GlobalDecorationRegistry` (plugin-registered painting anchored to buffer positions)
- `SyntaxHighlighter` (maps highlight events to a current style)

## 2) Document view position and scrolling

`DocumentState::view_position` controls the visible origin of the viewport:
- `anchor`: a char index that is the logical origin for visual computations.
- `horizontal_offset` and `vertical_offset`: column/row offsets into the formatted view.

`resolved_view` gives the position a frame uses: the stored one moved by a pending
`align_on_next_render`, then scrolled by `updated_view_position` until the cursor is inside the
scrolloff bounds, using `visual_offset_from_anchor` and `char_idx_at_visual_offset` from
`crates/keydo_core/src/position.rs`. It takes the state by reference and changes nothing. Render
stores what it returns and clears the pending alignment.

Important notes:
- All visual positioning is computed by iterating `DocumentFormatter`, not by scanning raw text.
- Soft wrap and virtual text lines affect visual row/column calculations.
- If soft wrap is enabled, horizontal scrolling is forced to 0.
- The anchor is adjusted to keep the cursor within scrolloff bounds.
- Resolving a resolved view gives it back unchanged, so a second frame with no change between
  draws the same rows.
- A text area with no rows or no columns leaves the view, and a pending alignment, as they are.

### 2.1 Asking what the next frame shows

`Document::with_shown(config, |buffer, shown| ..)` hands an action every grapheme of the text the
next frame shows, as `Shown { char_idx, cell, width }` in text order, with the buffer read-locked
so the cells and the text are of one revision.

It is the frame's own code run early: `resolved_view` for the view position, then `VisibleText`
and `shown_at` (`document/visible.rs`), which `render_text` also walks and lists its cells with.
`Document::cell_of` reads the list the last frame made, for what is placed after that frame's
text: the cursor, a popup beside a character.

What a `Shown` is at the edges of the view:
- A wide grapheme whose first column is the view's last is listed and not painted.
- A grapheme cut by the view's left edge is not listed, though its remaining columns are styled.
- The end of the text is listed, as a grapheme of no chars.

What the query cannot know, because only the draw has it:
- The text area. The query uses the last frame's, as `Document::with_layout` does. A terminal
  resize, or anything that changes the gutter's width (an edit that adds a digit to the line
  numbers, a mode a gutter's width depends on), handled in the same batch of input makes the
  answer describe a frame of the old size.
- The config the frame reads, where it differs from the snapshot the action was given.
- Layout state that changes before the frame, such as inlay hints arriving.

A selection the asking action itself left out of bounds is not clamped until the widget is
settled, after the action.

In each case every `char_idx` is still a grapheme of the text or its end, so what a caller
anchors to chars is drawn in the right place.

## 3) Formatted graphemes (document -> render stream)

`DocumentFormatter` is the bridge between document text and on-screen positions.
It yields a stream of `FormattedGrapheme`:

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
    `ThemedStyle` resolved when it is drawn.

Virtual graphemes are those with `GraphemeSource::VirtualText`. They have:
- `doc_chars() == 0` so they do not advance document character positions.
- An optional `ThemedStyle` carried by the formatter (since syntax highlight is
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
- Can carry a `ThemedStyle`, resolved against the theme when drawn.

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
it is called synchronously — every frame, and again for every movement that has to know where a
character sits (`Document::with_layout`), so a provider has to be cheap and to answer the same way
for the same state.

`crates/keydo_core/src/tui/widget/document/layout.rs`

- Trait: `LayoutProvider`, with `enabled` as a cheap early-out and `layout` doing the work.
- Registry: `GlobalLayoutRegistry`, held as an `Arc` by every `Document` (handed over through
  `DocumentBuilder`) and by `RuntimeEnv`. Plugins register with `PluginRegistrar::register_layout`.

A provider reads a `LayoutContext` — rope, primary cursor, marks, resolved language and syntax
tree, and the per-view and per-buffer `Extensions` bags — and pushes into a `LayoutSink`:

- `inline_text(char_idx, text, style)` — text drawn before a character, pushing the rest of the
  line along.
- `virtual_lines(anchor_doc_line, lines)` — rows drawn after a document line.

Important details:
- **No theme, mode or viewport.** A layout changes only when stored state or the cursor does, so
  the same layout serves render and every movement. A line that follows the cursor therefore moves
  under its new line on the next frame, as in Helix.
- **Positions are buffer coordinates** (doc line / char index), never visual ones. Plugins never
  see `TextAnnotations` or `LineAnnotation`; outside `document/`, `TextAnnotations` cannot even be
  built, so nothing can lay text out without the providers.
- **Providers only add, and they stack.** Blocks anchored at one line follow each other in the
  order the providers ran, which is the order plugins registered. Inline text at one character is
  ordered by where it was anchored, then by emission.
- **Lowering is the host's half.** `ViewLayout::lower` drops what cannot be drawn (positions past
  the end), moves inline text back to a grapheme boundary, replaces line endings inside it with
  spaces, and merges blocks that share an anchor. The last line has no line ending, so its block is
  never reserved by the walk, only drawn after the final row.
- **Styles are `ThemedStyle`s**, resolved when drawn: a theme scope patched over a fallback, or a
  function of the theme.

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
  context via `ViewContext::decorations()`. Plugins register with
  `PluginRegistrar::register_decoration`.

A provider reads `DecorationContext` — rope and its mutation epoch, selection, mode, resolved
language and syntax tree, the visible doc-line range, theme, editor config, and the per-view and
per-buffer `Extensions` bags — and pushes declarative items into a `DecorationSink`:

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
- **Positions are buffer coordinates** (doc line), never visual ones.
- **Providers only add.** None reads another's output. Line highlights *patch* low→high, so a diff
  background composes under syntax foreground instead of erasing it.
- **Decorations are collected after the view position is final** (`Document::frame_decorations`,
  called from `render_with_context` once `updated_view_position` has run), so the lines a provider
  is told are visible are the lines being drawn. Collecting them earlier painted the previous
  viewport's lines on the first frame after a jump.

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
- `Document::render_with_context` computes total gutter width for the active buffer and
  reduces the text viewport accordingly.
- For each visual line (including virtual lines inserted by annotations), the document
  renderer calls each gutter renderer’s `on_line` callback if `enabled` is true.
- Each `on_line` receives `ViewContext`, `GutterContext` (rope slice, view state, areas),
  and `GutterLineContext` (doc/visual line, virtual/soft-wrap flags, selection/cursor info).
- Renderers push `GutterItem` values (ordered `Span<'static>`), which are sorted and
  rendered left-to-right into the gutter area.

## 7) Styling and highlights

### 6.1 Syntax highlighting

`Document::render_text` wraps a `tree_house` highlighter in `SyntaxHighlighter`.
The highlighter produces a stream of `HighlightEvent` and highlight spans.

Key flow:
- `SyntaxHighlighter::update_pos` converts the next event byte offset to a char index.
- During render, while `grapheme.char_idx >= highlighter.pos`, we advance the highlighter.
- The current style is computed by patching `Theme::highlight` values on top of
  `ui.text` (the base text style).

### 6.2 Virtual text style

Virtual graphemes (`GraphemeSource::VirtualText`) are not part of the document,
so they cannot be highlighted by the syntax highlighter.

Instead:
- Inline annotations carry an optional `ThemedStyle`.
- Wrap indicators carry none and take `ui.text`.
- When a grapheme is virtual, `Document::render_text` resolves that style against the theme and
  patches it on top of `ui.text`. A run of graphemes in one style is resolved once.

### 6.3 Selection and decoration styles

A grapheme of the text is painted in layers, each patched over the one before, in this order:

1. `ui.text`.
2. The syntax highlight.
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

## 9) Grapheme model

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

1. `Editor::render` -> `Document::render_with_context`.
2. The gutter width is computed, then `Document::layout_at` runs the layout providers and lowers
   them into a `ViewLayout`; its reservation is added to `TextAnnotations` as a line annotation.
3. `resolved_view` gives the view position, from a pending alignment, `visual_offset_from_anchor`
   and scrolloff. Render stores it.
4. `Document::frame_decorations` runs the decoration providers for the lines now visible, and a
   `TextRenderer` is constructed for the viewport.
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
   - List a grapheme of the text with the cell it is shown in (`shown_at`).
7. After the loop, render the final line's gutter, draw its indent guides, fill in gutter rows for
   the virtual rows below it, and draw its virtual lines. Only the rows of a block that are in view
   are drawn.

## 11) Notes and constraints to keep in mind

- `TextAnnotations` requires layers to be sorted by `char_idx`, and can only be built inside
  `document/` (and in tests).
- Inline annotations are inserted before the document grapheme at the same `char_idx`.
- Virtual text lines are layout-only; their content is drawn by `ViewLayout::draw_virtual_lines`.
- The cursor has to stay on screen, on a row with text. A block of virtual lines taller than the
  view less both scrolloff margins therefore has rows that cannot be brought into view; `TODO.md`
  14 records it.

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
