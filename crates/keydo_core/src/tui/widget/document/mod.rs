use std::sync::Arc;

use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ropey::RopeSlice;

use crate::buffer::core::Buffer;
use crate::buffer::shared::BufferMut;
use crate::buffer::shared::BufferRef;
use crate::buffer::shared::SharedBuffer;
use crate::context::Ctx;
use crate::context::Global;
use crate::context::InWindow;
use crate::extensions::Extensible;
use crate::extensions::Extensions;
use crate::mode::ModeId;
use crate::movement::bracket::matching_bracket;
use crate::movement::last_nonblank_line;
use crate::position::Position;
use crate::position::char_idx_at_visual_offset;
use crate::position::coords_at_pos;
use crate::position::softwrapped_dimensions;
use crate::position::visual_offset_from_anchor;
use crate::position::visual_offset_from_block;
use crate::selection::Range;
use crate::selection::Selection;
use crate::syntax::Highlighter;
use crate::theme::StyleKey;
use crate::theme::Theme;
use crate::theme::ui;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::tui::widget::cursor::CursorStyle;
use crate::tui::widget::document::decoration::DecorationSink;
use crate::tui::widget::document::decoration::LoweredDecorations;
use crate::tui::widget::document::decoration::Visible;
use crate::tui::widget::document::formatter::GraphemeSource;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::gutter::ActiveGutters;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::tui::widget::document::gutter::GutterItem;
use crate::tui::widget::document::gutter::GutterLine;
use crate::tui::widget::document::gutter::GutterLines;
use crate::tui::widget::document::gutter::split_gutter_area;
use crate::tui::widget::document::highlight::SyntaxHighlighter;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;
use crate::tui::widget::document::layout::ViewLayout;
use crate::tui::widget::document::provider::DocumentView;
use crate::tui::widget::document::text_annotation::TextAnnotations;
use crate::tui::widget::document::text_renderer::GraphemeStyle;
use crate::tui::widget::document::text_renderer::TextRenderer;
use crate::tui::widget::document::visible::Shown;
use crate::tui::widget::document::visible::Viewport;
use crate::tui::widget::document::visible::VisibleText;
use crate::tui::widget::document::visible::shown_at;

pub mod builder;
pub mod decoration;
pub mod formatter;
pub mod gutter;
pub mod highlight;
pub mod layout;
pub mod provider;
pub mod refresh;
pub mod text_annotation;
pub mod text_renderer;
pub mod visible;

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
#[non_exhaustive]
pub struct LinePos {
    /// Indicates whether the given visual line
    /// is the first visual line of the given document line
    pub first_visual_line: bool,
    /// The line index of the document line that contains the given visual line
    pub doc_line: usize,
    /// The row it is drawn on, counted from the view anchor's visual line. The top of the view
    /// is `ViewPosition::vertical_offset` rows below that.
    pub visual_line: usize,
}

/// A consistent snapshot of the cursor's place in the document: both fields are
/// read from the same revision of the rope. See [`Document::cursor_location`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CursorLocation {
    /// The primary cursor's 0-based `(row, col)`.
    pub coords: Position,
    /// Index of the document's last line, skipping the empty line a trailing
    /// newline leaves behind.
    pub last_content_line: usize,
}

pub struct Document {
    pub(crate) buffer: SharedBuffer,
    selection: Selection,
    extensions: Extensions,
    layouts: Arc<GlobalLayoutRegistry>,
    /// Where the view was last settled or scrolled to. A frame draws [`Laid::view`].
    view: ViewPosition,
    /// An alignment asked for and not yet settled.
    align: Option<ViewAlign>,
    /// The cursor is at the primary range's head, not on its last character.
    cursor_between_chars: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewPosition {
    pub anchor: usize,
    pub horizontal_offset: usize,
    pub vertical_offset: usize,
}

/// Where in the viewport to place the cursor's line when realigning the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewAlign {
    Top,
    Center,
    Bottom,
}

/// A document laid out in an area: what a frame drawn now shows, which is what [`Self::paint`]
/// draws.
///
/// Holds the buffer's read lock: the caller must not write the buffer while this lives.
pub struct Laid<'d> {
    document: &'d Document,
    buffer: BufferRef<'d>,
    area: Rect,
    mode: Option<ModeId>,
    ctx: Ctx<'d, InWindow>,
    layout: ViewLayout,
    active_gutters: ActiveGutters,
    gutter_area: Rect,
    text_area: Rect,
    view: ViewPosition,
    cursor: usize,
}

impl Laid<'_> {
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// The rows kept between the cursor and the edge of the view.
    pub fn scrolloff(&self) -> usize {
        self.ctx.config().editor.scrolloff as usize
    }

    pub fn text(&self) -> RopeSlice<'_> {
        self.buffer.rope.slice(..)
    }

    /// Where every character sits: the text format, and what the layout providers put in.
    pub fn layout(&self) -> &ViewLayout {
        &self.layout
    }

    /// Where the text is drawn, clear of the gutter.
    pub fn text_area(&self) -> Rect {
        self.text_area
    }

    /// Where the view sits once it has followed the cursor and taken an alignment asked for.
    pub fn view(&self) -> ViewPosition {
        self.view
    }

    /// Every grapheme of the text in view, in text order.
    pub fn shown(&self) -> Vec<Shown> {
        let annotations = self.layout.annotations();
        self.visible(&annotations).collect()
    }

    /// The cell the grapheme starting at `char_idx` is in, if it is in view.
    pub fn cell_of(&self, char_idx: usize) -> Option<ratatui::layout::Position> {
        let annotations = self.layout.annotations();
        self.visible(&annotations)
            .take_while(|shown| shown.char_idx <= char_idx)
            .find(|shown| shown.char_idx == char_idx)
            .map(|shown| shown.cell)
    }

    /// The cell the primary cursor is in, if it is in view.
    pub fn cursor_cell(&self) -> Option<ratatui::layout::Position> {
        self.cell_of(self.cursor)
    }

    fn visible<'a>(
        &'a self,
        annotations: &'a TextAnnotations<'a>,
    ) -> impl Iterator<Item = Shown> + 'a {
        let viewport = Viewport::new(self.text_area, self.view);
        VisibleText::new(
            self.text(),
            self.layout.format(),
            annotations,
            self.view,
            self.text_area.height,
        )
        .filter_map(move |grapheme| shown_at(&grapheme, &viewport))
    }

    /// The document as its providers see it.
    fn view_of(&self) -> DocumentView<'_> {
        DocumentView::new(
            &self.buffer,
            self.document.extensions(),
            self.cursor,
            self.ctx.window_id(),
        )
    }

    /// Draws the document. Reads only.
    pub fn paint(&self, buf: &mut TuiBuffer, cursor_style: Option<CursorStyle>) {
        let render_ctx = self.ctx;
        let theme = render_ctx.runtime().theme();
        let loader = render_ctx.runtime().languages();
        let doc = self.text();
        let (text_area, view) = (self.text_area, self.view);
        let annotations = self.layout.annotations();
        let decorations = self.decorations(render_ctx);

        let syntax_highlighter = self.buffer.syntax().map(|syntax| {
            let row = doc.char_to_line(view.anchor.min(doc.len_chars()));
            let range = viewport_byte_range(doc, row, text_area.height);
            let range = range.start as u32..range.end as u32;
            syntax.highlighter(doc, loader, range)
        });

        buf.set_style(self.gutter_area, theme.get(ui::GUTTER));
        let text_renderer = TextRenderer::new(
            buf,
            theme,
            &self.ctx.config().editor,
            self.buffer.indentation(&self.ctx.config().editor),
            crate::position::Position::new(view.vertical_offset, view.horizontal_offset),
            text_area,
        );
        let gutter = GutterPaint {
            ctx: self.ctx.without_window(),
            doc: self.view_of(),
            lines: GutterLines::new(&self.buffer, self.area, self.mode),
            registry: self.ctx.gutters(),
            active: &self.active_gutters,
            area: self.gutter_area,
            top_row: view.vertical_offset,
            cursorline: self.shows_cursorline().then(|| theme.get(ui::GUTTER_SELECTED)),
        };
        self.document.render_text(
            text_renderer,
            doc,
            &self.layout,
            &annotations,
            &decorations,
            theme,
            syntax_highlighter,
            &gutter,
            view,
            cursor_style,
        );
    }

    fn decorations(&self, render_ctx: Ctx<'_, InWindow>) -> LoweredDecorations {
        let lines = visible_doc_lines(self.text(), self.view, self.text_area.height);
        let visible = Visible::new(lines, self.mode);
        LoweredDecorations::collect(
            render_ctx.decorations(),
            render_ctx.without_window(),
            self.view_of(),
            &visible,
            self.cursor_marks(render_ctx.runtime().theme()),
        )
    }

    /// A document that takes no keys, such as a preview, has no cursor to show the line of.
    fn shows_cursorline(&self) -> bool {
        self.mode.is_some() && self.ctx.config().editor.cursorline
    }

    /// What the host itself marks: the cursor's line, beneath every provider's highlights, and the
    /// bracket matching the one the cursor is on, above them.
    fn cursor_marks(&self, theme: &Theme) -> DecorationSink {
        let mut sink = DecorationSink::default();
        if self.shows_cursorline() {
            let line = self.text().char_to_line(self.cursor.min(self.text().len_chars()));
            let style = Style { bg: theme.get(ui::CURSORLINE).bg, ..Style::new() };
            sink.line_highlight(line, style, i32::MIN);
        }
        if self.mode.is_some()
            && let Some(at) = matching_bracket(self.text(), self.buffer.syntax(), self.cursor)
        {
            sink.range_highlight(at..at + 1, theme.get(ui::CURSOR_MATCH), i32::MAX);
        }
        sink
    }
}

/// The gutter beside the rows a paint draws.
struct GutterPaint<'a> {
    ctx: Ctx<'a, Global>,
    doc: DocumentView<'a>,
    lines: GutterLines,
    registry: &'a GlobalGutterRegistry,
    active: &'a ActiveGutters,
    area: Rect,
    /// The first row in view, counted as the text's rows are.
    top_row: usize,
    /// What marks the rows of the cursor's line, when it is marked.
    cursorline: Option<Style>,
}

/// The document lines the viewport can show: a superset, since soft wrap and virtual lines fit
/// fewer.
fn visible_doc_lines(doc: RopeSlice, view: ViewPosition, height: u16) -> std::ops::Range<usize> {
    let len_lines = doc.len_lines();
    let first = doc.char_to_line(view.anchor.min(doc.len_chars()));
    // The view can start `vertical_offset` rows into the anchor line's rows, all of which count
    // against the height.
    let last = (first + view.vertical_offset + height as usize).min(len_lines);
    first..last
}

impl Document {
    pub fn buffer(&self) -> &SharedBuffer {
        &self.buffer
    }

    pub(super) fn new(buffer: SharedBuffer, layouts: Arc<GlobalLayoutRegistry>) -> Self {
        Self {
            buffer,
            selection: Selection::point(0),
            extensions: Extensions::new(),
            layouts,
            view: ViewPosition::default(),
            align: None,
            cursor_between_chars: false,
        }
    }

    /// This document as a frame drawn now in `area` shows it, for a widget in `mode` (`None` for
    /// one that takes no keys). Saves nothing.
    pub fn laid<'d>(
        &'d self,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'d, InWindow>,
    ) -> Laid<'d> {
        // Recursive, so a gutter or decoration that lays this buffer out again does not wait on
        // a queued writer.
        let buffer = self.buffer.read_recursive();
        let doc = buffer.rope.slice(..);
        let cursor = self.cursor_char(doc);
        let view = DocumentView::new(&buffer, self.extensions(), cursor, ctx.window_id());
        let lines = GutterLines::new(&buffer, area, mode);
        let active_gutters = ctx.gutters().active(ctx.without_window(), view, &lines);
        let (gutter_area, text_area) = split_gutter_area(area, active_gutters.total_width());
        let editor = &ctx.config().editor;
        let format = TextFormat::for_buffer(&buffer, editor, text_area.width);
        let layout = ViewLayout::collect(&self.layouts, ctx.without_window(), view, format);
        let scrolloff = editor.scrolloff as usize;
        let view = resolved_view(self.view, self.align, cursor, doc, text_area, &layout, scrolloff);
        Laid {
            document: self,
            buffer,
            area,
            mode,
            ctx,
            layout,
            active_gutters,
            gutter_area,
            text_area,
            view,
            cursor,
        }
    }

    /// Saves where the view sits now, spending an alignment asked for. The view follows the
    /// cursor from where it was last saved, so this has to follow every handler.
    pub fn settle_view(&mut self, area: Rect, mode: Option<ModeId>, ctx: Ctx<'_, InWindow>) {
        let laid = self.laid(area, mode, ctx);
        // An area with no room leaves the view, and an alignment asked for, waiting for one.
        if laid.text_area.is_empty() {
            return;
        }
        let view = laid.view;
        drop(laid);
        self.view = view;
        self.align = None;
    }

    /// Scrolls the view to `view`, in place of any alignment asked for.
    pub fn set_view(&mut self, view: ViewPosition) {
        self.view = view;
        self.align = None;
    }

    /// Asks for the cursor's line to be put at `align` in the view.
    pub fn align_view(&mut self, align: ViewAlign) {
        self.align = Some(align);
    }

    /// Where the view was last settled or scrolled to.
    #[cfg(test)]
    pub(crate) fn saved_view(&self) -> ViewPosition {
        self.view
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
    }

    /// Borrow the selection and the buffer write lock simultaneously without
    /// triggering a borrow conflict. The selection reference borrows `self`
    /// mutably but holds no contention while the buffer is locked because the
    /// two targets are disjoint fields.
    pub fn buffer_and_selection_mut(&mut self) -> (BufferMut<'_>, &mut Selection) {
        let buffer = self.buffer.write();
        let selection = &mut self.selection;
        (buffer, selection)
    }

    /// Moves the selection and view anchor through another view's edit, clamped to its input first.
    pub(crate) fn follow(&mut self, changes: &ChangeSet) {
        let len = changes.len();
        self.selection = std::mem::take(&mut self.selection).clamp_to(len).map(changes);
        let anchor = self.view.anchor.min(len);
        self.view.anchor = changes.map_pos(anchor, Assoc::Before);
    }

    /// Clamp every range's anchor and head to the buffer's char count and
    /// re-establish the selection's grapheme-aligned, non-overlapping
    /// invariant.
    pub fn clamp_selection(&mut self) {
        let guard = self.buffer.read();
        let max = guard.rope.len_chars();
        let slice = guard.rope.slice(..);
        self.selection = std::mem::take(&mut self.selection).clamp_to(max).ensure_invariants(slice);
    }

    /// Where the primary cursor sits in the document, and how much document
    /// there is to sit in.
    pub fn cursor_location(&self) -> CursorLocation {
        let guard = self.buffer.read();
        let slice = guard.rope.slice(..);
        CursorLocation {
            coords: coords_at_pos(slice, self.cursor_char(slice)),
            last_content_line: last_nonblank_line(slice),
        }
    }

    /// Where the primary cursor is drawn, and what the view follows.
    pub(super) fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        let primary = self.selection.primary();
        if self.cursor_between_chars { primary.head } else { primary.cursor(doc) }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_text(
        &self,
        mut text_renderer: TextRenderer,
        doc: RopeSlice,
        layout: &ViewLayout,
        annotations: &TextAnnotations,
        decorations: &LoweredDecorations,
        theme: &Theme,
        syntax_highlighter: Option<Highlighter<'_>>,
        gutter: &GutterPaint<'_>,
        view: ViewPosition,
        cursor_style: Option<CursorStyle>,
    ) {
        let viewport = text_renderer.view();
        let cursor_char = self.cursor_char(doc);
        let cursor_doc_line = doc.char_to_line(cursor_char.min(doc.len_chars()));
        let mut selection_cursor = SelectionCursor::new(self.selection.line_ranges(doc).collect());

        let selection_style = theme.get(ui::SELECTION);
        let selection_secondary_cursor_style = theme.get(ui::CURSOR_SECONDARY);
        let primary_selection_style = theme.get(ui::SELECTION_PRIMARY);
        let primary_idx = self.selection.primary_index();
        let mut selection_style_cursor = SelectionStyleCursor::new(
            self.selection
                .ranges()
                .iter()
                .enumerate()
                .map(|(i, range)| (*range, i == primary_idx))
                .collect(),
            self.cursor_between_chars,
        );
        let mut range_style_cursor = decorations.range_styles();
        let mut scope_style_cursor = decorations.scope_highlights();
        let mut overlay_cursor = decorations.overlays();

        let mut visible =
            VisibleText::new(doc, layout.format(), annotations, view, viewport.area.height);
        let cursor_in_range = cursor_char >= visible.block_start();
        let mut syntax_highlighter =
            SyntaxHighlighter::new(syntax_highlighter, doc, theme, text_renderer.text_style);

        let mut last_line_pos =
            LinePos { first_visual_line: false, doc_line: usize::MAX, visual_line: usize::MAX };
        let mut is_in_indent_area = true;
        let mut last_line_indent_level = 0;
        let mut cursor_found = false;
        let mut pending_has_cursor = false;
        // Inline text is drawn a grapheme at a time, each run in one style.
        let mut resolved: Option<(StyleKey, Style)> = None;

        for grapheme in visible.by_ref() {
            // apply decorations before rendering a new line
            if grapheme.visual_pos.row != last_line_pos.visual_line {
                // we initiate doc_line with usize::MAX because no file
                // can reach that size (memory allocations are limited to isize::MAX)
                // initially there is no "previous" line (so doc_line is set to usize::MAX)
                // in that case we don't need to draw indent guides/virtual text
                if last_line_pos.doc_line != usize::MAX {
                    render_gutter_line(
                        &mut text_renderer,
                        gutter,
                        &mut selection_cursor,
                        pending_has_cursor,
                        last_line_pos.doc_line,
                        last_line_pos.visual_line,
                        false,
                        last_line_pos.first_visual_line,
                        cursor_doc_line,
                    );
                    // draw indent guides for the last line
                    text_renderer
                        .draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
                    is_in_indent_area = true;
                    // Only draw virtual lines once the doc line has ended (its final visual
                    // row) — a soft-wrap continuation keeps the same doc_line, and drawing
                    // there would collide with the line's own wrapped text.
                    if grapheme.line_idx != last_line_pos.doc_line {
                        layout.draw_virtual_lines(&mut text_renderer, last_line_pos, theme);
                    }
                }
                if last_line_pos.doc_line != usize::MAX {
                    render_virtual_gutter_rows(
                        &mut text_renderer,
                        gutter,
                        &mut selection_cursor,
                        last_line_pos.doc_line,
                        last_line_pos.visual_line + 1..grapheme.visual_pos.row,
                        cursor_doc_line,
                    );
                }
                last_line_pos = LinePos {
                    first_visual_line: grapheme.line_idx != last_line_pos.doc_line,
                    doc_line: grapheme.line_idx,
                    visual_line: grapheme.visual_pos.row,
                };
                pending_has_cursor = false;
                // Lay the line-highlight background before the line's glyphs draw so the
                // text patches its fg on top. Repeats per visual row for wrapped lines.
                if let Some(bg) = decorations.line_background(grapheme.line_idx) {
                    text_renderer.fill_line_background(grapheme.visual_pos.row, bg);
                }
            }

            if cursor_in_range
                && !cursor_found
                && grapheme.char_idx + grapheme.doc_chars() > cursor_char
            {
                pending_has_cursor = true;
                cursor_found = true;
            }

            while grapheme.char_idx >= syntax_highlighter.pos {
                syntax_highlighter.advance();
            }

            let mut overlay = None;
            let grapheme_style =
                if let GraphemeSource::VirtualText { style: virtual_style } = grapheme.source {
                    let mut style = text_renderer.text_style;
                    if let Some(virtual_style) = virtual_style {
                        let patch = match resolved {
                            Some((named, patch)) if named == virtual_style => patch,
                            _ => theme.get(virtual_style),
                        };
                        resolved = Some((virtual_style, patch));
                        style = style.patch(patch);
                    }
                    GraphemeStyle { syntax_style: style, overlay_style: Style::default() }
                } else {
                    let selection = selection_style_cursor.style_for(grapheme.char_idx, doc);
                    let selection_overlay = match selection {
                        // The terminal draws a bare cursor, which covers no character.
                        Some((true, true)) if self.cursor_between_chars => Style::default(),
                        Some((false, true)) if self.cursor_between_chars => primary_selection_style,
                        Some((_, true)) => match cursor_style {
                            Some(CursorStyle::Bar) => Style::default(),
                            Some(CursorStyle::Block) => primary_selection_style,
                            Some(CursorStyle::Underline) => primary_selection_style,
                            None => Style::default(),
                        },
                        Some((true, false)) => selection_secondary_cursor_style,
                        Some((_, false)) => selection_style,
                        None => Style::default(),
                    };
                    overlay = overlay_cursor.overlay_for(
                        grapheme.char_idx,
                        grapheme.doc_chars(),
                        grapheme.width(),
                    );
                    match overlay {
                        // It is not the text, so it takes none of the text's highlights.
                        Some(overlay) => GraphemeStyle {
                            syntax_style: text_renderer.text_style,
                            overlay_style: overlay.style.patch(selection_overlay),
                        },
                        // Decorations sit under the selection: a selected diagnostic keeps its
                        // underline.
                        None => GraphemeStyle {
                            syntax_style: scope_style_cursor.style_for(
                                grapheme.char_idx,
                                syntax_highlighter.innermost,
                                syntax_highlighter.style,
                                text_renderer.text_style,
                                theme,
                            ),
                            overlay_style: range_style_cursor
                                .style_for(grapheme.char_idx)
                                .map_or(selection_overlay, |decoration| {
                                    decoration.patch(selection_overlay)
                                }),
                        },
                    }
                };

            let is_virtual = grapheme.is_virtual();
            match overlay {
                Some(overlay) => text_renderer.draw_overlay_grapheme(
                    &overlay.grapheme,
                    grapheme.width(),
                    grapheme_style,
                    &mut last_line_indent_level,
                    &mut is_in_indent_area,
                    grapheme.visual_pos,
                ),
                None => {
                    text_renderer.draw_grapheme(
                        grapheme.raw,
                        grapheme_style,
                        is_virtual,
                        &mut last_line_indent_level,
                        &mut is_in_indent_area,
                        grapheme.visual_pos,
                    );
                }
            }
        }

        if last_line_pos.doc_line != usize::MAX {
            render_gutter_line(
                &mut text_renderer,
                gutter,
                &mut selection_cursor,
                pending_has_cursor,
                last_line_pos.doc_line,
                last_line_pos.visual_line,
                false,
                last_line_pos.first_visual_line,
                cursor_doc_line,
            );
            // The rows between the last line drawn and the viewport's end, or the last line's
            // own virtual lines when the text ends first.
            let virtual_end = visible.rows_end().unwrap_or_else(|| {
                last_line_pos.visual_line + 1 + layout.virtual_rows_after(last_line_pos.doc_line)
            });
            render_virtual_gutter_rows(
                &mut text_renderer,
                gutter,
                &mut selection_cursor,
                last_line_pos.doc_line,
                last_line_pos.visual_line + 1..virtual_end,
                cursor_doc_line,
            );
        }
        text_renderer.draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
        layout.draw_virtual_lines(&mut text_renderer, last_line_pos, theme);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_gutter_line(
    text_renderer: &mut TextRenderer<'_>,
    gutter: &GutterPaint<'_>,
    selection_cursor: &mut SelectionCursor,
    has_cursor: bool,
    doc_line: usize,
    visual_row: usize,
    is_virtual: bool,
    is_first_visual_line: bool,
    cursor_doc_line: usize,
) {
    let gutter_area = gutter.area;
    let row_in_view = match visual_row.checked_sub(gutter.top_row) {
        Some(row) => row,
        None => return,
    };
    if gutter_area.width == 0 {
        return;
    }
    if row_in_view >= gutter_area.height as usize {
        return;
    }
    if let Some(style) = gutter.cursorline.filter(|_| !is_virtual && doc_line == cursor_doc_line) {
        let row = Rect { y: gutter_area.y + row_in_view as u16, height: 1, ..gutter_area };
        text_renderer.set_style_abs(row, style);
    }
    let is_selected = selection_cursor.is_selected(doc_line);
    let is_soft_wrapped = !is_virtual && !is_first_visual_line;
    let line = GutterLine {
        doc_line,
        visual_line: row_in_view as u16,
        is_virtual,
        is_soft_wrapped,
        is_first_visual_line,
        has_cursor,
        is_selected,
        cursor_doc_line,
    };

    let mut items: Vec<GutterItem> = Vec::new();
    gutter.registry.for_each(gutter.active, |renderer| {
        renderer.on_line(gutter.ctx, gutter.doc, &gutter.lines, &line, &mut items);
    });
    if items.is_empty() {
        return;
    }
    items.sort_by_key(|item| item.order);

    let mut x = gutter_area.x;
    let y = gutter_area.y + line.visual_line;
    let mut remaining = gutter_area.width;
    for item in items {
        if remaining == 0 {
            break;
        }
        let span_width = item.span.width() as u16;
        let max_width = remaining.min(span_width);
        let pos = text_renderer.draw_span_abs(x, y, &item.span, max_width);
        let used = pos.0.saturating_sub(x);
        remaining = remaining.saturating_sub(used);
        x = pos.0;
    }
}

/// The gutter beside a run of virtual rows after `doc_line`, clipped to the viewport.
#[allow(clippy::too_many_arguments)]
fn render_virtual_gutter_rows(
    text_renderer: &mut TextRenderer<'_>,
    gutter: &GutterPaint<'_>,
    selection_cursor: &mut SelectionCursor,
    doc_line: usize,
    rows: std::ops::Range<usize>,
    cursor_doc_line: usize,
) {
    let first_in_view = gutter.top_row;
    let end_in_view = first_in_view + gutter.area.height as usize;
    for row in rows.start.max(first_in_view)..rows.end.min(end_in_view) {
        render_gutter_line(
            text_renderer,
            gutter,
            selection_cursor,
            false,
            doc_line,
            row,
            true,
            false,
            cursor_doc_line,
        );
    }
}

struct SelectionCursor {
    ranges: Vec<(usize, usize)>,
    idx: usize,
}

impl SelectionCursor {
    fn new(ranges: Vec<(usize, usize)>) -> Self {
        Self { ranges, idx: 0 }
    }

    fn is_selected(&mut self, doc_line: usize) -> bool {
        while let Some((_, end)) = self.ranges.get(self.idx) {
            if doc_line < *end {
                break;
            }
            self.idx += 1;
        }
        self.ranges.get(self.idx).is_some_and(|(start, end)| doc_line >= *start && doc_line < *end)
    }
}

/// Advances through a selection's normalized (sorted, non-overlapping) char ranges to style
/// selected graphemes. Like [`SelectionCursor`] but over character positions rather than lines
struct SelectionStyleCursor {
    ranges: Vec<(Range, bool)>,
    idx: usize,
    cursor_between_chars: bool,
}

impl SelectionStyleCursor {
    fn new(ranges: Vec<(Range, bool)>, cursor_between_chars: bool) -> Self {
        Self { ranges, idx: 0, cursor_between_chars }
    }

    /// Returns `Some(is_cursor, is_primary)` if `char_idx` falls within a selection range. A cursor
    /// between characters marks the one after it only when its range is empty. Assumes `char_idx`
    /// is non-decreasing across calls (as graphemes are rendered front to back).
    fn style_for(&mut self, char_idx: usize, text: RopeSlice) -> Option<(bool, bool)> {
        while let Some(&(range, _)) = self.ranges.get(self.idx) {
            if char_idx < range.to() || range.contains(char_idx) {
                break;
            }
            self.idx += 1;
        }
        self.ranges.get(self.idx).and_then(|&(range, is_primary)| {
            let is_cursor = if self.cursor_between_chars {
                range.is_empty()
            } else {
                range.cursor(text) == char_idx
            };
            range.contains(char_idx).then_some((is_cursor, is_primary))
        })
    }
}

fn viewport_byte_range(text: RopeSlice<'_>, row: usize, height: u16) -> std::ops::Range<usize> {
    let last_line = text.len_lines().saturating_sub(1);
    let last_visible_line = (row + height as usize).saturating_sub(1).min(last_line);
    let start = text.line_to_byte(row.min(last_line));
    let end = text.line_to_byte(last_visible_line + 1);
    start..end
}

/// View anchor that puts the cursor's visual line at the requested viewport
/// position. Top/Bottom keep the cursor `scrolloff` lines inside the viewport
/// so [`updated_view_position`] doesn't immediately re-anchor, and the view
/// never scrolls past the end of the document.
fn anchor_for_aligned_cursor(
    doc: RopeSlice<'_>,
    cursor: usize,
    area_height: u16,
    align: ViewAlign,
    scrolloff: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> (usize, usize) {
    let height = area_height as usize;
    let v_off = match align {
        ViewAlign::Top => scrolloff.min(height.saturating_sub(1) / 2),
        ViewAlign::Center => height / 2,
        ViewAlign::Bottom => height.saturating_sub(1).saturating_sub(scrolloff.min(height / 2)),
    } as isize;
    let (aligned_anchor, aligned_voff) =
        char_idx_at_visual_offset(doc, cursor, -v_off, 0, text_fmt, annotations);
    let aligned_top_row =
        visual_offset_from_block(doc, 0, aligned_anchor, text_fmt, annotations).0.row
            + aligned_voff;
    let (total_rows, _) = softwrapped_dimensions(doc, text_fmt, annotations);
    let max_top_row = total_rows.saturating_sub(height);
    if aligned_top_row > max_top_row {
        // Rows counted from char 0 start at its own row, which inline text before it pushes down.
        let first_text_row = visual_offset_from_block(doc, 0, 0, text_fmt, annotations).0.row;
        let row = max_top_row as isize - first_text_row as isize;
        char_idx_at_visual_offset(doc, 0, row, 0, text_fmt, annotations)
    } else {
        (aligned_anchor, aligned_voff)
    }
}

/// Where the view sits once it follows the cursor: `view` moved by a pending alignment, then
/// scrolled until the cursor is inside the scrolloff bounds. A `text_area` with no room leaves
/// it where it is.
///
/// Resolving a resolved view gives it back unchanged, so settling twice saves the same view.
fn resolved_view(
    mut view: ViewPosition,
    align: Option<ViewAlign>,
    cursor: usize,
    doc: RopeSlice<'_>,
    text_area: Rect,
    layout: &ViewLayout,
    scrolloff: usize,
) -> ViewPosition {
    if text_area.is_empty() {
        return view;
    }
    let text_fmt = layout.format();
    let annotations = layout.annotations();
    if let Some(align) = align {
        (view.anchor, view.vertical_offset) = anchor_for_aligned_cursor(
            doc,
            cursor,
            text_area.height,
            align,
            scrolloff,
            text_fmt,
            &annotations,
        );
    }
    updated_view_position(view, cursor, doc, text_area, text_fmt, &annotations, scrolloff)
}

fn updated_view_position(
    mut view_pos: ViewPosition,
    cursor: usize,
    doc: RopeSlice<'_>,
    area: Rect,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
    scrolloff: usize,
) -> ViewPosition {
    view_pos.anchor = view_pos.anchor.min(doc.len_chars());
    let vertical_viewport_end = view_pos.vertical_offset + area.height as usize;
    let (scrolloff_top, scrolloff_bottom) = (
        scrolloff.min(area.height.saturating_sub(1) as usize / 2),
        scrolloff.min(area.height as usize / 2),
    );
    let (scrolloff_left, scrolloff_right) = (
        scrolloff.min(area.width.saturating_sub(1) as usize / 2),
        scrolloff.min(area.width as usize / 2),
    );

    let off = visual_offset_from_anchor(
        doc,
        view_pos.anchor,
        cursor,
        text_fmt,
        annotations,
        vertical_viewport_end,
    );

    let (new_anchor, at_top) = match off {
        Ok((visual_pos, _)) if visual_pos.row < scrolloff_top + view_pos.vertical_offset => {
            (true, true)
        }
        Ok((visual_pos, _)) if visual_pos.row + scrolloff_bottom >= vertical_viewport_end => {
            (true, false)
        }
        Ok((_, _)) => (false, false),
        Err(crate::position::VisualOffsetError::PosBeforeAnchorRow) => (true, true),
        Err(crate::position::VisualOffsetError::PosAfterMaxRow) => (true, false),
    };

    if new_anchor {
        let v_off = if at_top {
            scrolloff_top as isize
        } else {
            area.height as isize - scrolloff_bottom as isize - 1
        };
        (view_pos.anchor, view_pos.vertical_offset) =
            char_idx_at_visual_offset(doc, cursor, -v_off, 0, text_fmt, annotations);
    }

    if text_fmt.soft_wrap {
        view_pos.horizontal_offset = 0;
    } else {
        let col = off
            .unwrap_or_else(|_| {
                visual_offset_from_block(doc, view_pos.anchor, cursor, text_fmt, annotations)
            })
            .0
            .col;
        let last_col = view_pos.horizontal_offset + area.width.saturating_sub(1) as usize;
        if col > last_col.saturating_sub(scrolloff_right) {
            view_pos.horizontal_offset += col - last_col.saturating_sub(scrolloff_right);
        } else if col < view_pos.horizontal_offset + scrolloff_left {
            view_pos.horizontal_offset = col.saturating_sub(scrolloff_left);
        }
    }

    view_pos
}

impl Extensible for Document {
    fn extensions(&self) -> &Extensions {
        &self.extensions
    }

    fn extensions_mut(&mut self) -> &mut Extensions {
        &mut self.extensions
    }
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use ropey::Rope;
    use smallvec::smallvec;

    use super::*;
    use crate::buffer::core::Buffer;
    use crate::config::EditorConfig;
    use crate::tui::widget::document::text_annotation::InlineAnnotation;

    /// Anchor + vertical offset for a height-10 viewport, scrolloff 2,
    /// no soft wrap.
    fn aligned(doc: &Rope, cursor_line: usize, align: ViewAlign) -> (usize, usize) {
        let slice = doc.slice(..);
        anchor_for_aligned_cursor(
            slice,
            slice.line_to_char(cursor_line),
            10,
            align,
            2,
            &TextFormat::default(),
            &TextAnnotations::default(),
        )
    }

    #[test]
    fn test_anchor_for_aligned_cursor() {
        let doc: Rope = (0..30).map(|i| format!("line {i}\n")).collect::<String>().into();
        let line = |i: usize| doc.slice(..).line_to_char(i);

        // Top/Bottom keep the cursor scrolloff rows inside the viewport;
        // Center puts it on row height / 2.
        assert_eq!(aligned(&doc, 15, ViewAlign::Top), (line(13), 0));
        assert_eq!(aligned(&doc, 15, ViewAlign::Center), (line(10), 0));
        assert_eq!(aligned(&doc, 15, ViewAlign::Bottom), (line(8), 0));

        // Near the start of the document the anchor saturates at line 0.
        assert_eq!(aligned(&doc, 3, ViewAlign::Center), (0, 0));

        // Near the end the anchor clamps so the view never scrolls past the
        // last line: max top row = 31 rows - 10 = 21.
        assert_eq!(aligned(&doc, 29, ViewAlign::Top), (line(21), 0));
    }

    #[test]
    fn aligning_clamps_below_rows_of_inline_text_before_the_first_character() {
        // 12 columns of inline text before char 0, in an 11-wide view: line 0's own row is row 1,
        // so the document is one row taller than its lines.
        let doc: Rope = (0..30).map(|i| format!("line {i}\n")).collect::<String>().into();
        let slice = doc.slice(..);
        let inline = [InlineAnnotation { char_idx: 0, text: "@".repeat(12).into(), style: None }];
        let mut annotations = TextAnnotations::default();
        annotations.add_inline_annotations(&inline);
        let format = TextFormat { soft_wrap: true, viewport_width: 11, ..TextFormat::default() };

        let (anchor, offset) = anchor_for_aligned_cursor(
            slice,
            slice.line_to_char(29),
            10,
            ViewAlign::Top,
            2,
            &format,
            &annotations,
        );

        // 32 rows in all, so the last view starts on row 22, one below line 21's own row.
        let top_row =
            visual_offset_from_block(slice, 0, anchor, &format, &annotations).0.row + offset;
        assert_eq!(top_row, 22);
        assert_eq!(anchor, slice.line_to_char(21));
    }

    #[test]
    fn test_anchor_for_aligned_cursor_short_doc() {
        // A document shorter than the viewport never scrolls.
        let doc = Rope::from("one\ntwo\nthree\n");
        assert_eq!(aligned(&doc, 2, ViewAlign::Center), (0, 0));
        assert_eq!(aligned(&doc, 2, ViewAlign::Bottom), (0, 0));
    }

    fn doc_with_buffer(text: &str, selection: Selection) -> Document {
        let buffer = Buffer::builder()
            .from_rope("clamp-test", Rope::from_str(text))
            .build()
            .expect("memory buffer build");
        let buffer = SharedBuffer::new(buffer);
        let mut doc = Document::new(buffer, Arc::default());
        doc.selection = selection;
        doc
    }

    const AREA: Rect = Rect::new(0, 0, 20, 10);

    /// Runs `read` with the view of a window on the default config.
    fn viewing<R>(read: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
        crate::test::runtime::viewing(EditorConfig::default(), read)
    }

    #[test]
    fn a_document_nobody_settles_is_laid_out_the_same_every_time() {
        let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
        let mut doc = doc_with_buffer(&text, Selection::point(0));
        doc.selection = Selection::point(doc.buffer.read().rope.line_to_char(50));
        doc.align_view(ViewAlign::Center);
        let cells: Vec<_> =
            viewing(|view| (0..2).map(|_| doc.laid(AREA, None, view).cursor_cell()).collect());

        assert_eq!(cells, [Some((0, 5).into()); 2], "centred, both times");
        assert_eq!(doc.saved_view(), ViewPosition::default(), "and nothing was saved");
    }

    #[test]
    fn settling_saves_the_view_and_spends_the_alignment() {
        let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
        let mut doc = doc_with_buffer(&text, Selection::point(0));
        doc.selection = Selection::point(doc.buffer.read().rope.line_to_char(50));
        doc.align_view(ViewAlign::Center);
        let laid_out = viewing(|view| doc.laid(AREA, None, view).view());

        viewing(|view| doc.settle_view(AREA, None, view));

        assert_eq!(doc.saved_view(), laid_out);
        assert_eq!(doc.align, None);
        let again = viewing(|view| doc.laid(AREA, None, view).view());
        assert_eq!(again, laid_out, "a settled view is laid out where it is");
    }

    #[test]
    fn two_moves_settled_once_can_end_elsewhere_than_settled_after_each() {
        let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
        let view_after = |settle_between: bool| {
            let mut doc = doc_with_buffer(&text, Selection::point(0));
            let buffer = doc.buffer.clone();
            let line = |line| Selection::point(buffer.read().rope.line_to_char(line));
            doc.selection = line(60);
            if settle_between {
                viewing(|view| doc.settle_view(AREA, None, view));
            }
            doc.selection = line(56);
            viewing(|view| doc.settle_view(AREA, None, view));
            doc.saved_view()
        };

        // Line 56 is in the view line 60 scrolled to, and below the one the document opened at.
        assert_ne!(view_after(true), view_after(false));
    }

    #[test]
    fn an_area_with_no_room_leaves_the_view_and_the_alignment_waiting() {
        let mut doc = doc_with_buffer("one\ntwo\n", Selection::point(4));
        doc.align_view(ViewAlign::Center);

        viewing(|view| doc.settle_view(Rect::new(0, 0, 20, 0), None, view));

        assert_eq!(doc.align, Some(ViewAlign::Center));
        assert_eq!(doc.saved_view(), ViewPosition::default());
    }

    #[test]
    fn clamp_selection_shrinks_selection_past_doc_end() {
        let mut doc = doc_with_buffer("hello", Selection::point(50));
        doc.clamp_selection();
        assert_eq!(doc.selection.primary().head, 5);
        assert_eq!(doc.selection.primary().anchor, 5);
    }

    #[test]
    fn clamp_selection_no_op_when_in_bounds() {
        let mut doc = doc_with_buffer(
            "hello world",
            Selection::new(smallvec![crate::selection::Range::new(2, 4)], 0),
        );
        doc.clamp_selection();
        assert_eq!(doc.selection.primary().head, 4);
        assert_eq!(doc.selection.primary().anchor, 2);
    }

    #[test]
    fn clamp_selection_reflects_subsequent_buffer_shrink() {
        // Simulate a refresh: shrink the buffer in place, then clamp.
        let mut doc = doc_with_buffer("hello world", Selection::point(11));
        doc.clamp_selection();
        assert_eq!(doc.selection.primary().head, 11);

        {
            let mut guard = doc.buffer.write();
            guard.rope = Rope::from_str("hi");
        }
        doc.clamp_selection();
        assert_eq!(doc.selection.primary().head, 2);
        assert_eq!(doc.selection.primary().anchor, 2);
    }

    #[test]
    fn a_selection_past_the_end_after_a_reload_is_clamped_then_followed() {
        let mut doc = doc_with_buffer("hello world", Selection::point(10));
        doc.view.anchor = 10;
        let reloaded = Rope::from_str("hi\n");
        doc.buffer.write().rope = reloaded.clone();
        let insert = crate::transaction::Transaction::change(
            &reloaded,
            [(0, 0, Some("x".into()))].into_iter(),
        );

        doc.follow(insert.changes());

        assert_eq!(doc.selection.primary(), Range::point(4));
        assert_eq!(doc.view.anchor, 4);
    }

    #[test]
    fn clamp_selection_handles_multi_range_selection() {
        let ranges = smallvec![
            crate::selection::Range::new(0, 2),
            crate::selection::Range::new(8, 12),
            crate::selection::Range::new(50, 60),
        ];
        let sel = Selection::new(ranges, 0);
        let mut doc = doc_with_buffer("hello", sel);
        doc.clamp_selection();
        let clamped: Vec<_> = doc.selection.ranges().to_vec();
        // Duplicate zero-width ranges at the clamped end collapse into one.
        assert_eq!(clamped.len(), 2);
        assert_eq!(clamped[0], crate::selection::Range::new(0, 2));
        assert_eq!(clamped[1].head, 5);
        assert_eq!(clamped[1].anchor, 5);
    }

    #[test]
    fn clamp_selection_preserves_adjacent_ranges() {
        // Non-zero-width ranges that share an edge do not overlap per
        // `Range`'s contract and must be preserved by the clamp+normalize
        // pipeline.
        let ranges = smallvec![
            crate::selection::Range::new(0, 1),
            crate::selection::Range::new(2, 3),
            crate::selection::Range::new(3, 4),
        ];
        let sel = Selection::new(ranges, 0);
        let mut doc = doc_with_buffer("hello", sel);
        doc.clamp_selection();
        let clamped: Vec<_> = doc.selection.ranges().to_vec();
        assert_eq!(clamped.len(), 3);
        assert_eq!(clamped[0], crate::selection::Range::new(0, 1));
        assert_eq!(clamped[1], crate::selection::Range::new(2, 3));
        assert_eq!(clamped[2], crate::selection::Range::new(3, 4));
    }

    #[test]
    fn clamp_selection_realigns_mid_grapheme_cursor() {
        // A cursor clamped to a position inside a multi-codepoint grapheme
        // must snap to the grapheme boundary via `ensure_invariants`.
        // 'é' here is 'e' + U+0301 (combining acute), two chars / one grapheme.
        let mut doc = doc_with_buffer("e\u{0301}!", Selection::point(1));
        doc.clamp_selection();
        let head = doc.selection.primary().head;
        assert!(head == 0 || head == 2, "expected grapheme boundary, got {head}");
    }

    #[test]
    fn cursor_location_reports_coords_and_the_last_content_line() {
        // Char 6 is the `o` of `two`; the trailing newline leaves a fourth,
        // empty line that is not content.
        let location = doc_with_buffer("one\ntwo\nthree\n", Selection::point(6)).cursor_location();
        assert_eq!(location.coords, Position::new(1, 2));
        assert_eq!(location.last_content_line, 2);

        // A single-line document is its own last line.
        let single = doc_with_buffer("one", Selection::point(0)).cursor_location();
        assert_eq!(single.last_content_line, 0);
    }
}
