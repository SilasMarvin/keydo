use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ropey::RopeSlice;

use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::context::ExecutionContext;
use crate::dispatch::DispatchBus;
use crate::extensions::Extensible;
use crate::extensions::Extensions;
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
use crate::theme::Theme;
use crate::theme::ThemedStyle;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::tui::widget::CurrentWidgetContext;
use crate::tui::widget::Renderable;
use crate::tui::widget::ViewContext;
use crate::tui::widget::cursor::CursorStyle;
use crate::tui::widget::document::decoration::DecorationContext;
use crate::tui::widget::document::decoration::LoweredDecorations;
use crate::tui::widget::document::formatter::GraphemeSource;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::gutter::GutterContext;
use crate::tui::widget::document::gutter::GutterFrame;
use crate::tui::widget::document::gutter::GutterItem;
use crate::tui::widget::document::gutter::GutterLineContext;
use crate::tui::widget::document::gutter::split_gutter_area;
use crate::tui::widget::document::highlight::SyntaxHighlighter;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;
use crate::tui::widget::document::layout::LayoutContext;
use crate::tui::widget::document::layout::ViewLayout;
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
pub mod refresh;
pub mod save;
pub mod text_annotation;
pub mod text_renderer;
pub mod visible;

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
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
pub struct CursorLocation {
    /// The primary cursor's 0-based `(row, col)`.
    pub coords: Position,
    /// Index of the document's last line, skipping the empty line a trailing
    /// newline leaves behind.
    pub last_content_line: usize,
}

pub struct Document {
    pub buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
    pub state: DocumentState,
    selection: Selection,
    extensions: Extensions,
    layouts: Arc<GlobalLayoutRegistry>,
    /// Every grapheme of the text the last render showed, in text order.
    cells: Vec<Shown>,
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

#[derive(Debug, Clone, Copy)]
pub struct DocumentState {
    pub view_position: ViewPosition,
    pub last_area: Option<Rect>,
    /// Where the last render drew the primary cursor, if it was on screen.
    pub cursor_cell: Option<ratatui::layout::Position>,
    pub tab_size: u16,
    pub scrolloff: u16,
    pub align_on_next_render: Option<ViewAlign>,
}

impl Document {
    pub(super) fn new(
        buffer: Arc<RwLock<crate::buffer::core::Buffer>>,
        layouts: Arc<GlobalLayoutRegistry>,
    ) -> Self {
        Self {
            buffer,
            state: DocumentState {
                view_position: ViewPosition::default(),
                last_area: None,
                cursor_cell: None,
                tab_size: 4,
                scrolloff: 3,
                align_on_next_render: None,
            },
            selection: Selection::point(0),
            extensions: Extensions::new(),
            layouts,
            cells: Vec::new(),
        }
    }

    pub fn save_buffer(&self, dispatch: DispatchBus) {
        save::save_buffer(Arc::clone(&self.buffer), dispatch);
    }

    /// Every grapheme of the text the last render showed, in text order.
    #[cfg(test)]
    pub(crate) fn drawn(&self) -> &[Shown] {
        &self.cells
    }

    /// Where the last render drew the grapheme starting at `char_idx`, if it was on screen.
    pub fn cell_of(&self, char_idx: usize) -> Option<ratatui::layout::Position> {
        let at = self.cells.binary_search_by_key(&char_idx, |shown| shown.char_idx).ok()?;
        Some(self.cells[at].cell)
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
    pub fn buffer_and_selection_mut(
        &mut self,
    ) -> (parking_lot::RwLockWriteGuard<'_, crate::buffer::core::Buffer>, &mut Selection) {
        let buffer = self.buffer.write();
        let selection = &mut self.selection;
        (buffer, selection)
    }

    /// Moves the selection and view anchor through another view's edit, clamped to its input first.
    pub(crate) fn follow(&mut self, changes: &ChangeSet) {
        let len = changes.len();
        self.selection = std::mem::take(&mut self.selection).clamp_to(len).map(changes);
        let anchor = self.state.view_position.anchor.min(len);
        self.state.view_position.anchor = changes.map_pos(anchor, Assoc::Before);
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

    /// Runs `f` over this document's text laid out as it stands, at the text width it was last
    /// drawn at. `None` before the first render.
    ///
    /// An edit handled in the same batch of input as the move, with no frame between, can change
    /// the gutter's width; the move then measures at the old width.
    pub fn with_layout<R>(
        &self,
        config: &EditorConfig,
        f: impl FnOnce(RopeSlice, &ViewLayout) -> R,
    ) -> Option<R> {
        let area = self.state.last_area?;
        let buffer = self.buffer.read();
        let layout = self.layout_at(&buffer, config, area.width);
        Some(f(buffer.rope.slice(..), &layout))
    }

    /// Runs `f` over this document's buffer and every grapheme of its text the next frame shows,
    /// in text order, if that frame is drawn at the size of the last one. `None` before the first
    /// render.
    ///
    /// The buffer is read-locked for `f`: the caller must hold no guard on it, and `f` must not
    /// take one.
    pub fn with_shown<R>(
        &self,
        config: &EditorConfig,
        f: impl FnOnce(&Buffer, &[Shown]) -> R,
    ) -> Option<R> {
        let area = self.state.last_area?;
        let buffer = self.buffer.read();
        let doc = buffer.rope.slice(..);
        let layout = self.layout_at(&buffer, config, area.width);
        let cursor = self.cursor_char(doc);
        let view =
            resolved_view(&self.state, cursor, doc, area, &layout, config.scrolloff as usize)
                .unwrap_or(self.state.view_position);
        let viewport = Viewport::new(area, view);
        let annotations = layout.annotations();
        let shown: Vec<Shown> =
            VisibleText::new(doc, layout.format(), &annotations, view, area.height)
                .filter_map(|grapheme| shown_at(&grapheme, &viewport))
                .collect();
        Some(f(&buffer, &shown))
    }

    fn layout_at(&self, buffer: &Buffer, config: &EditorConfig, width: u16) -> ViewLayout {
        let language = buffer.language.as_ref();
        let format = TextFormat::for_buffer(buffer, config, width);
        let cx = LayoutContext {
            buffer_id: buffer.id,
            text: buffer.rope.slice(..),
            language: language.map(|state| &state.language),
            syntax: language.and_then(|state| state.syntax.as_ref()),
            marks: &buffer.marks,
            buffer_ext: buffer.extensions(),
            view_ext: self.extensions(),
            cursor: self.cursor_char(buffer.rope.slice(..)),
            format: &format,
            config,
        };
        ViewLayout::collect(&self.layouts, &cx, format.clone())
    }

    fn frame_decorations(
        &self,
        render_ctx: &ViewContext,
        buffer: &Buffer,
        height: u16,
    ) -> LoweredDecorations {
        let doc = buffer.rope.slice(..);
        let language = buffer.language.as_ref();
        let cx = DecorationContext {
            buffer_id: buffer.id,
            text: doc,
            epoch: buffer.history.mutation_epoch(),
            language: language.map(|state| &state.language),
            syntax: language.and_then(|state| state.syntax.as_ref()),
            selection: &self.selection,
            marks: &buffer.marks,
            visible_doc_lines: self.visible_doc_lines(doc, height),
            mode: render_ctx.window().focused_widget().mode,
            view_ext: self.extensions(),
            buffer_ext: buffer.extensions(),
            theme: render_ctx.runtime().theme(),
            config: &render_ctx.config().editor,
        };
        LoweredDecorations::collect(render_ctx.decorations(), &cx)
    }

    /// The document lines the viewport can show — a superset, since soft wrap and virtual lines
    /// fit fewer.
    fn visible_doc_lines(&self, doc: RopeSlice, height: u16) -> std::ops::Range<usize> {
        let view_pos = self.state.view_position;
        let len_lines = doc.len_lines();
        let first = doc.char_to_line(view_pos.anchor.min(doc.len_chars()));
        // The view can start `vertical_offset` rows into the anchor line's rows, all of which
        // count against the height.
        let last = (first + view_pos.vertical_offset + height as usize).min(len_lines);
        first..last
    }

    pub fn render_with_context(
        &mut self,
        area: Rect,
        buf: &mut TuiBuffer,
        render_ctx: &ViewContext,
        cursor_style: Option<CursorStyle>,
    ) {
        let mut cells = std::mem::take(&mut self.cells);
        cells.clear();
        let config = render_ctx.config();
        let theme = render_ctx.runtime().theme();
        let loader = render_ctx.runtime().syntax_loader();
        let buffer_guard = self.buffer.read();
        let rope = &buffer_guard.rope;

        let scrolloff = config.editor.scrolloff as usize;

        let doc = rope.slice(..);
        let buffer_id = buffer_guard.id;
        let line_number_offset = buffer_guard.line_number_offset();
        let width_ctx = GutterContext {
            buffer_id,
            rope: doc,
            marks: &buffer_guard.marks,
            buffer_ext: buffer_guard.extensions(),
            view_ext: self.extensions(),
            area,
            text_area: area,
            view_position: self.state.view_position,
            doc_line_count: doc.len_lines(),
            line_number_offset,
            mode: render_ctx.window().focused_widget().mode,
        };
        let mut gutter_frame = render_ctx.gutters().begin_frame(render_ctx, &width_ctx);
        let gutter_width =
            if area.width > 0 { gutter_frame.total_width().min(area.width) } else { 0 };
        let (_gutter_area, text_area) = split_gutter_area(area, gutter_width);
        let layout = self.layout_at(&buffer_guard, &config.editor, text_area.width);
        let annotations = layout.annotations();

        self.state.last_area = Some(text_area);
        self.state.tab_size = config.editor.indent_width.max(1);
        self.state.scrolloff = config.editor.scrolloff;

        let cursor = self.cursor_char(doc);

        if let Some(view) = resolved_view(&self.state, cursor, doc, text_area, &layout, scrolloff) {
            self.state.view_position = view;
            self.state.align_on_next_render = None;
        }
        let view_pos = self.state.view_position;
        let decorations = self.frame_decorations(render_ctx, &buffer_guard, text_area.height);

        let syntax_highlighter =
            buffer_guard.language.as_ref().and_then(|state| state.syntax.as_ref()).map(|syntax| {
                let row = doc.char_to_line(view_pos.anchor.min(doc.len_chars()));
                let range = viewport_byte_range(doc, row, text_area.height);
                let range = range.start as u32..range.end as u32;
                syntax.highlighter(doc, loader, range)
            });

        let text_renderer = TextRenderer::new(
            buf,
            theme,
            &config.editor,
            crate::position::Position::new(view_pos.vertical_offset, view_pos.horizontal_offset),
            text_area,
        );
        let gutter_ctx = GutterContext {
            buffer_id,
            rope: doc,
            marks: &buffer_guard.marks,
            buffer_ext: buffer_guard.extensions(),
            view_ext: self.extensions(),
            area,
            text_area,
            view_position: self.state.view_position,
            doc_line_count: doc.len_lines(),
            line_number_offset,
            mode: render_ctx.window().focused_widget().mode,
        };
        self.render_text(
            text_renderer,
            doc,
            &layout,
            &annotations,
            &decorations,
            theme,
            syntax_highlighter,
            render_ctx,
            gutter_ctx,
            gutter_width,
            cursor_style,
            &mut gutter_frame,
            &mut cells,
        );
        debug_assert!(cells.is_sorted_by_key(|shown| shown.char_idx), "drawn in text order");
        self.cells = cells;
        self.state.cursor_cell = self.cell_of(cursor);
    }

    fn cursor_char(&self, doc: RopeSlice<'_>) -> usize {
        self.selection.primary().cursor(doc)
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
        render_ctx: &ViewContext,
        gutter_ctx: GutterContext<'_>,
        gutter_width: u16,
        cursor_style: Option<CursorStyle>,
        gutter_frame: &mut GutterFrame<'_>,
        cells: &mut Vec<Shown>,
    ) {
        let viewport = text_renderer.view();
        let (gutter_area, _text_area) = split_gutter_area(gutter_ctx.area, gutter_width);
        let cursor_char = self.cursor_char(doc);
        let cursor_doc_line = doc.char_to_line(cursor_char.min(doc.len_chars()));
        let mut selection_cursor = SelectionCursor::new(self.selection.line_ranges(doc).collect());

        // Selection background styling. `ui.selection.primary` falls back to `ui.selection`.
        let selection_style = theme.try_get("ui.selection");
        let selection_secondary_cursor_style = theme.try_get("ui.cursor.secondary");
        let primary_selection_style = theme.try_get("ui.selection.primary").or(selection_style);
        let primary_idx = self.selection.primary_index();
        let mut selection_style_cursor = SelectionStyleCursor::new(
            self.selection
                .ranges()
                .iter()
                .enumerate()
                .map(|(i, range)| (*range, i == primary_idx))
                .collect(),
        );
        let mut range_style_cursor = decorations.range_styles();
        let mut scope_style_cursor = decorations.scope_highlights();
        let mut overlay_cursor = decorations.overlays();

        let mut visible = VisibleText::new(
            doc,
            layout.format(),
            annotations,
            self.state.view_position,
            viewport.area.height,
        );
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
        let mut resolved: Option<(ThemedStyle, Style)> = None;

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
                        render_ctx,
                        &gutter_ctx,
                        &mut selection_cursor,
                        pending_has_cursor,
                        gutter_area,
                        last_line_pos.doc_line,
                        last_line_pos.visual_line,
                        false,
                        last_line_pos.first_visual_line,
                        cursor_doc_line,
                        gutter_frame,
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
                        render_ctx,
                        &gutter_ctx,
                        &mut selection_cursor,
                        gutter_area,
                        last_line_pos.doc_line,
                        last_line_pos.visual_line + 1..grapheme.visual_pos.row,
                        cursor_doc_line,
                        gutter_frame,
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
            let grapheme_style = if let GraphemeSource::VirtualText { style: virtual_style } =
                grapheme.source
            {
                let mut style = text_renderer.text_style;
                if let Some(virtual_style) = virtual_style {
                    let patch = match resolved {
                        Some((named, patch)) if named == virtual_style => patch,
                        _ => virtual_style.resolve(theme),
                    };
                    resolved = Some((virtual_style, patch));
                    style = style.patch(patch);
                }
                GraphemeStyle { syntax_style: style, overlay_style: Style::default() }
            } else {
                let selection = selection_style_cursor.style_for(grapheme.char_idx, doc);
                let selection_overlay = match selection {
                    Some((_, true)) => match cursor_style {
                        Some(CursorStyle::Bar) => Style::default(),
                        Some(CursorStyle::Block) => primary_selection_style.unwrap_or_default(),
                        Some(CursorStyle::Underline) => primary_selection_style.unwrap_or_default(),
                        None => Style::default(),
                    },
                    Some((true, false)) => selection_secondary_cursor_style.unwrap_or_default(),
                    Some((_, false)) => selection_style.unwrap_or_default(),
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
            cells.extend(shown_at(&grapheme, &viewport));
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
                render_ctx,
                &gutter_ctx,
                &mut selection_cursor,
                pending_has_cursor,
                gutter_area,
                last_line_pos.doc_line,
                last_line_pos.visual_line,
                false,
                last_line_pos.first_visual_line,
                cursor_doc_line,
                gutter_frame,
            );
            // The rows between the last line drawn and the viewport's end, or the last line's
            // own virtual lines when the text ends first.
            let virtual_end = visible.rows_end().unwrap_or_else(|| {
                last_line_pos.visual_line + 1 + layout.virtual_rows_after(last_line_pos.doc_line)
            });
            render_virtual_gutter_rows(
                &mut text_renderer,
                render_ctx,
                &gutter_ctx,
                &mut selection_cursor,
                gutter_area,
                last_line_pos.doc_line,
                last_line_pos.visual_line + 1..virtual_end,
                cursor_doc_line,
                gutter_frame,
            );
        }
        text_renderer.draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
        layout.draw_virtual_lines(&mut text_renderer, last_line_pos, theme);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_gutter_line(
    text_renderer: &mut TextRenderer<'_>,
    render_ctx: &ViewContext,
    gutter_ctx: &GutterContext<'_>,
    selection_cursor: &mut SelectionCursor,
    has_cursor: bool,
    gutter_area: Rect,
    doc_line: usize,
    visual_row: usize,
    is_virtual: bool,
    is_first_visual_line: bool,
    cursor_doc_line: usize,
    gutter_frame: &mut GutterFrame<'_>,
) {
    let row_in_view = match visual_row.checked_sub(gutter_ctx.view_position.vertical_offset) {
        Some(row) => row,
        None => return,
    };
    if gutter_area.width == 0 {
        return;
    }
    if row_in_view >= gutter_area.height as usize {
        return;
    }
    let is_selected = selection_cursor.is_selected(doc_line);
    let is_soft_wrapped = !is_virtual && !is_first_visual_line;
    let line_ctx = GutterLineContext {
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
    gutter_frame.for_each_active_mut(|renderer| {
        renderer.on_line(render_ctx, gutter_ctx, &line_ctx, &mut items);
    });
    if items.is_empty() {
        return;
    }
    items.sort_by_key(|item| item.order);

    let mut x = gutter_area.x;
    let y = gutter_area.y + line_ctx.visual_line;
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
    render_ctx: &ViewContext,
    gutter_ctx: &GutterContext<'_>,
    selection_cursor: &mut SelectionCursor,
    gutter_area: Rect,
    doc_line: usize,
    rows: std::ops::Range<usize>,
    cursor_doc_line: usize,
    gutter_frame: &mut GutterFrame<'_>,
) {
    let first_in_view = gutter_ctx.view_position.vertical_offset;
    let end_in_view = first_in_view + gutter_area.height as usize;
    for row in rows.start.max(first_in_view)..rows.end.min(end_in_view) {
        render_gutter_line(
            text_renderer,
            render_ctx,
            gutter_ctx,
            selection_cursor,
            false,
            gutter_area,
            doc_line,
            row,
            true,
            false,
            cursor_doc_line,
            gutter_frame,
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
}

impl SelectionStyleCursor {
    fn new(ranges: Vec<(Range, bool)>) -> Self {
        Self { ranges, idx: 0 }
    }

    /// Returns `Some(is_cursor, is_primary)` if `char_idx` falls within a selection range. Assumes
    /// `char_idx` is non-decreasing across calls (as graphemes are rendered front to back).
    fn style_for(&mut self, char_idx: usize, text: RopeSlice) -> Option<(bool, bool)> {
        while let Some(&(range, _)) = self.ranges.get(self.idx) {
            if char_idx < range.to() || range.contains(char_idx) {
                break;
            }
            self.idx += 1;
        }
        self.ranges.get(self.idx).and_then(|&(range, is_primary)| {
            (range.contains(char_idx)).then_some((range.cursor(text) == char_idx, is_primary))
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

/// Where the view sits once it follows the cursor: `state`'s position moved by a pending
/// alignment, then scrolled until the cursor is inside the scrolloff bounds. `None` for a
/// `text_area` with no room, which leaves the view where it is.
///
/// Resolving a resolved view gives it back unchanged, so the frame and a query before it agree.
fn resolved_view(
    state: &DocumentState,
    cursor: usize,
    doc: RopeSlice<'_>,
    text_area: Rect,
    layout: &ViewLayout,
    scrolloff: usize,
) -> Option<ViewPosition> {
    if text_area.is_empty() {
        return None;
    }
    let text_fmt = layout.format();
    let annotations = layout.annotations();
    let mut view = state.view_position;
    if let Some(align) = state.align_on_next_render {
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
    Some(updated_view_position(view, cursor, doc, text_area, text_fmt, &annotations, scrolloff))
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

impl Renderable for Document {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut TuiBuffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        self.render_with_context(area, buf, ctx, None);
    }

    fn settle(
        &mut self,
        _ctx: &mut dyn ExecutionContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        self.clamp_selection();
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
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

    use parking_lot::RwLock;
    use ropey::Rope;
    use smallvec::smallvec;

    use super::*;
    use crate::buffer::core::Buffer;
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
        let buffer = Arc::new(RwLock::new(buffer));
        let mut doc = Document::new(buffer, Arc::default());
        doc.selection = selection;
        doc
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
        doc.state.view_position.anchor = 10;
        let reloaded = Rope::from_str("hi\n");
        doc.buffer.write().rope = reloaded.clone();
        let insert = crate::transaction::Transaction::change(
            &reloaded,
            [(0, 0, Some("x".into()))].into_iter(),
        );

        doc.follow(insert.changes());

        assert_eq!(doc.selection.primary(), Range::point(4));
        assert_eq!(doc.state.view_position.anchor, 4);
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
