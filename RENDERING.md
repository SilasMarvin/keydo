# Rendering: current behavior and data flow

This document describes how rendering works today with a focus on the editor. It is a walkthrough
of the live code path and the core structs that make rendering and virtual text work.

The main render path is in `crates/keydo_core/src/tui/widget/document/mod.rs` and its helpers.

## 0) Widget rendering overview (TUI)

Rendering in keydo is widget-driven. Every widget implements `Renderable` and receives:
- `area: Rect` (the allocated region),
- `buf: ratatui::buffer::Buffer` (the draw target),
- `ctx: RenderContext` (config/theme/runtime access).

At runtime the UI layer composes widgets and calls their `render` methods. The editor path is:
`Editor::render` -> `Document::render_with_config` -> `Document::render_text`. The document widget
is therefore the main renderer for buffer content, but the same `Renderable` contract is used by
other widgets (input line, status line, etc.).

This matters because the document rendering code is *just another widget*; it doesn’t own the
overall terminal frame and should never rely on global coordinates or side effects outside the
`buf` and `area` it was given.

## 1) High-level render pipeline (editor)

**Entry points**
- `Editor::render` delegates to `Document::render_with_config`.
  - `crates/keydo_core/src/tui/widget/editor/editor.rs`
- `Document::render_with_config` is the primary editor render entry.
  - `crates/keydo_core/src/tui/widget/document/mod.rs`

**Core flow**
1. Read buffer + config + theme + syntax loader.
2. Build a `TextFormat` from config (`TextFormat::from_config`).
3. Build default `TextAnnotations` (no virtual text unless the caller adds any).
4. Compute view state (scrolloff, anchor, offsets) with `updated_view_position`.
5. Create a `TextRenderer` bound to the ratatui buffer and viewport.
6. `Document::render_text` iterates formatted graphemes and draws them.

Key structs involved:
- `Document` (editor state + view position)
- `DocumentFormatter` (stream of `FormattedGrapheme`)
- `TextRenderer` (draws graphemes into the TUI buffer)
- `TextAnnotations` (virtual text: overlays, inline annotations, line annotations)
- `DecorationManager` (post-process decorations anchored to document positions)
- `SyntaxHighlighter` (maps highlight events to a current style)

## 2) Document view position and scrolling

`DocumentState::view_position` controls the visible origin of the viewport:
- `anchor`: a char index that is the logical origin for visual computations.
- `horizontal_offset` and `vertical_offset`: column/row offsets into the formatted view.

The view is updated in `updated_view_position` using `visual_offset_from_anchor` and
`char_idx_at_visual_offset` from `crates/keydo_core/src/position.rs`.

Important notes:
- All visual positioning is computed by iterating `DocumentFormatter`, not by scanning raw text.
- Soft wrap and virtual text lines affect visual row/column calculations.
- If soft wrap is enabled, horizontal scrolling is forced to 0.
- The anchor is adjusted to keep the cursor within scrolloff bounds.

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
  - `VirtualText { highlight }`: inline virtual text not present in the rope.

Virtual graphemes are those with `GraphemeSource::VirtualText`. They have:
- `doc_chars() == 0` so they do not advance document character positions.
- Optional `Highlight` applied directly by the formatter (since syntax highlight is
  computed from document text and cannot color non-document text).

### 3.1 Grapheme processing and EOF behavior

`DocumentFormatter::advance_grapheme` yields graphemes in this order:
1. Inline annotations (virtual graphemes) before the document grapheme at `char_pos`.
2. A document grapheme from the rope, possibly replaced by an overlay.
3. A synthetic EOF grapheme (`GraphemeSource::Document { codepoints: 0 }`) once per stream.

The EOF grapheme is required for cursor positioning and to ensure the document has a
selectable end position even if the last line is empty.

### 3.2 Overlays (replace a single grapheme)

Overlays replace the *rendered grapheme* but keep the *document char positions*.
The overlay must be exactly one grapheme and must align to a grapheme boundary.

Structs:
- `Overlay` in `text_annotation.rs`

Behavior details:
- The displayed text is replaced, but `GraphemeSource` remains `Document`.
- `doc_chars()` is still the original document grapheme length.
- This means overlays affect rendering only; selection and cursor movement remain
  anchored to the original text positions.

### 3.3 Inline annotations (virtual inline text)

Inline annotations are inserted as *virtual graphemes* before a specific document
grapheme. They are created by `InlineAnnotation` and returned by
`TextAnnotations::next_inline_annotation_at`.

Inline annotation graphemes:
- Have `GraphemeSource::VirtualText`.
- Do not advance `char_idx`.
- Can have a highlight value baked in (used later to style them).

### 3.4 Soft wrap integration

Soft wrapping is implemented inside `DocumentFormatter` using a word buffer.
The key behaviors are:
- Wrapping happens on word boundaries (`Grapheme::is_word_boundary`).
- Wrapping can inject a wrap indicator string, which is itself virtual text.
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
but do not produce graphemes themselves. The content of those virtual lines is
rendered separately by decorations (next section).

## 5) Decorations: drawing on top of text and filling virtual lines

Decorations are the primary extension point for drawing additional content
anchored to text.

- Trait: `Decoration` in `text_decorations.rs`
- Manager: `DecorationManager`

Decorations can:
- Hook per-visual-line (`decorate_line`) before text is drawn.
- Hook per-grapheme (`decorate_grapheme`) before each grapheme is drawn.
- Render into reserved virtual lines (`render_virt_lines`) after the line is drawn.

Important details:
- Decorations are driven by *char_idx* anchors, just like line annotations.
- The manager keeps the next anchor per decoration and advances it as the formatter
  yields graphemes (similar to `TextAnnotations` behavior).
- `render_virt_lines` is called after each visual line and gets a `virt_off` offset
  to avoid collisions between multiple decorations.

In the current editor, the `DecorationManager` is instantiated but no decorations are
registered. The only built-in decoration effect is indentation guides drawn directly
in `Document::render_text` via `TextRenderer::draw_indent_guides`.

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
- Each `on_line` receives `RenderContext`, `GutterContext` (rope slice, view state, areas),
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

### 6.2 Virtual text highlight

Virtual graphemes (`GraphemeSource::VirtualText`) are not part of the document,
so they cannot be highlighted by the syntax highlighter.

Instead:
- Inline annotations carry an optional `Highlight`.
- Wrap indicators can carry a `Highlight` from `TextFormat`.
- When a grapheme is virtual, `Document::render_text` applies that highlight directly
  on top of `ui.text` to create a `GraphemeStyle` for rendering.

### 6.3 Overlay highlights (currently unused)

`TextAnnotations::collect_overlay_highlights` produces an `OverlayHighlights` value,
but the current rendering path does not use it. `GraphemeStyle::overlay_style` is
always `Style::default()` in `Document::render_text`.

If overlay-specific highlighting is added in the future, it should be applied by
setting `overlay_style` before `TextRenderer::draw_grapheme`.

## 8) TextRenderer: final drawing into the TUI buffer

`TextRenderer` is responsible for translating a `Grapheme` + style into the terminal
buffer (`ratatui::buffer::Buffer`).

Key methods:
- `draw_grapheme`: draws document and virtual graphemes.
- `draw_decoration_grapheme`: drawing helpers for decorations.
- `draw_indent_guides`: overlay indentation guides after a line is rendered.

Whitespace and virtual text behavior:
- Whitespace rendering depends on `EditorConfig::whitespace`.
- For *virtual* graphemes, whitespace is rendered as plain spaces to avoid showing
  visible whitespace markers on synthetic content.
- Tabs are expanded based on visual column and tab width. Virtual tabs use a plain
  space expansion (`virtual_tab`).

Clipping behavior:
- `TextRenderer` enforces viewport row/col bounds and handles partial clipping
  when a grapheme begins off-screen but extends into view.

## 9) Positioning and visual offsets

The positioning code lives in `crates/keydo_core/src/position.rs`. All conversions
between char indices and visual coordinates are built on top of `DocumentFormatter`.

Key APIs:
- `visual_offset_from_block` and `visual_offset_from_anchor`: compute visual positions
  using the formatter and honoring soft wrap + annotations.
- `char_idx_at_visual_offset`: convert visual row/col back into a document char index,
  while respecting virtual lines and virtual graphemes.

Virtual lines are accounted for explicitly:
- If a target visual row falls inside a virtual line, `char_idx_at_visual_offset`
  returns the last real char index before that virtual line and a remaining
  `virtual_lines` offset.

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

1. `Editor::render` -> `Document::render_with_config`.
2. `TextFormat` + `TextAnnotations` are prepared.
3. View position is updated using `visual_offset_from_anchor` and scrolloff.
4. A `TextRenderer` is constructed for the viewport.
5. `Document::render_text` creates:
   - `DocumentFormatter` starting at the previous block checkpoint.
   - `SyntaxHighlighter` for the visible range.
   - `DecorationManager` (currently empty).
6. For each `FormattedGrapheme`:
   - Skip rows above the block offset.
   - Apply per-line decoration hooks when line changes.
   - Advance syntax highlight state.
   - Choose styles (syntax style or virtual highlight).
   - Call `decorate_grapheme` hooks.
   - Draw the grapheme via `TextRenderer::draw_grapheme`.
7. After finishing a line, draw indent guides and allow decorations to fill
   reserved virtual lines.

## 11) Notes and constraints to keep in mind

- `TextAnnotations` requires layers to be sorted by `char_idx`.
- Overlays must be single grapheme and aligned to grapheme boundaries.
- Inline annotations are inserted before the document grapheme at the same `char_idx`.
- Virtual text lines are layout-only; their content is drawn by decorations.
- Overlay highlighting is currently not wired into rendering.

## 12) Where to look next

If you need to modify or extend rendering behavior, the most relevant files are:
- `crates/keydo_core/src/tui/widget/document/mod.rs`
- `crates/keydo_core/src/tui/widget/document/formatter.rs`
- `crates/keydo_core/src/tui/widget/document/text_annotation.rs`
- `crates/keydo_core/src/tui/widget/document/text_decorations.rs`
- `crates/keydo_core/src/tui/widget/document/text_renderer.rs`
- `crates/keydo_core/src/position.rs`
- `crates/keydo_core/src/graphemes.rs`
