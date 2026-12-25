//! What movement plugins share on the editor widget.
//!
//! [`Editor::transform_selection`] and [`Editor::transform_selection_by_row`] apply a plugin's own
//! motions. The rest is here because more than one plugin uses it as it is, or because it needs the
//! layout, indentation or language that core has.
//!
//! Names follow [`crate::movement`], plus `align_*`/`scroll_*` for operations that move the
//! viewport instead of the cursor.

use ratatui::layout::Rect;
use ropey::RopeSlice;

use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::context::Ctx;
use crate::context::InWindow;
use crate::mode::ModeId;
use crate::movement;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::movement::vertical::move_vertically;
use crate::movement::vertical::move_vertically_visual;
use crate::position::char_idx_at_visual_offset;
use crate::position::char_idx_at_visual_text_offset;
use crate::position::char_idx_on_text_row;
use crate::position::softwrapped_dimensions;
use crate::position::visual_offset_from_block;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Change;
use crate::transaction::Transaction;
use crate::tui::widget::document::Laid;
use crate::tui::widget::document::ViewAlign;
use crate::tui::widget::document::ViewPosition;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::movement::PreparedEdit;

/// [`move_vertically`] or [`move_vertically_visual`].
type VerticalMotion = fn(
    RopeSlice<'_>,
    Range,
    Direction,
    usize,
    Movement,
    &TextFormat,
    &mut TextAnnotations<'_>,
) -> Range;

impl Editor {
    /// Replace every range of the selection with what `transform` makes of it, given the buffer it
    /// is in. This is how a motion that needs nothing but the text or its syntax tree is applied.
    ///
    /// The buffer is locked for reading while `transform` runs, so it must not lock it itself.
    /// Ranges that come to overlap are merged.
    pub fn transform_selection(&mut self, mut transform: impl FnMut(&Buffer, Range) -> Range) {
        let selection = {
            let buffer = self.document.buffer.read();
            self.document.selection().clone().transform(|range| transform(&buffer, range))
        };
        self.set_selection(selection);
    }

    /// [`Self::transform_selection`] for a motion by row, which also needs how the text is drawn in
    /// `area` in `mode`: its format, and what else is drawn among it.
    pub fn transform_selection_by_row(
        &mut self,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
        mut transform: impl FnMut(RopeSlice<'_>, Range, &TextFormat, &mut TextAnnotations<'_>) -> Range,
    ) {
        let selection = {
            let laid = self.document.laid(area, mode, ctx);
            let (text, format) = (laid.text(), laid.layout().format());
            let mut annotations = laid.layout().annotations();
            let selection = self.document.selection().clone();
            selection.transform(|range| transform(text, range, format, &mut annotations))
        };
        self.set_selection(selection);
    }

    #[allow(clippy::too_many_arguments)]
    fn move_line(
        &mut self,
        count: u16,
        dir: Direction,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
        motion: VerticalMotion,
    ) {
        self.transform_selection_by_row(area, mode, ctx, |text, range, format, annotations| {
            motion(text, range, dir, count.into(), behaviour, format, annotations)
        });
    }

    /// Move the cursor up by logical lines.
    pub fn move_line_up(
        &mut self,
        count: u16,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        self.move_line(count, Direction::Backward, behaviour, area, mode, ctx, move_vertically);
    }

    /// Move the cursor down by logical lines.
    pub fn move_line_down(
        &mut self,
        count: u16,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        self.move_line(count, Direction::Forward, behaviour, area, mode, ctx, move_vertically);
    }

    /// Move the cursor up by visual rows.
    pub fn move_visual_line_up(
        &mut self,
        count: u16,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        self.move_line(
            count,
            Direction::Backward,
            behaviour,
            area,
            mode,
            ctx,
            move_vertically_visual,
        );
    }

    /// Move the cursor down by visual rows.
    pub fn move_visual_line_down(
        &mut self,
        count: u16,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        self.move_line(
            count,
            Direction::Forward,
            behaviour,
            area,
            mode,
            ctx,
            move_vertically_visual,
        );
    }

    pub fn goto_line(&mut self, line: usize, behaviour: Movement) {
        self.transform_selection(|buffer, range| {
            movement::goto_line(buffer.rope.slice(..), range, line, behaviour)
        });
    }

    /// Move the cursor up by half the rows its area shows.
    pub fn move_half_page_up(
        &mut self,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        let lines = (area.height / 2).max(1);
        self.move_line(lines, Direction::Backward, behaviour, area, mode, ctx, move_vertically);
    }

    /// Move the cursor down by half the rows its area shows.
    pub fn move_half_page_down(
        &mut self,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        let lines = (area.height / 2).max(1);
        self.move_line(lines, Direction::Forward, behaviour, area, mode, ctx, move_vertically);
    }

    /// Move the cursor up by the rows its area shows.
    pub fn move_page_up(
        &mut self,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        let lines = area.height.max(1);
        self.move_line(lines, Direction::Backward, behaviour, area, mode, ctx, move_vertically);
    }

    /// Move the cursor down by the rows its area shows.
    pub fn move_page_down(
        &mut self,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        let lines = area.height.max(1);
        self.move_line(lines, Direction::Forward, behaviour, area, mode, ctx, move_vertically);
    }

    /// Move the cursor to the top, center, or bottom of the viewport
    /// (respecting scrolloff) without scrolling the view.
    pub fn goto_window(
        &mut self,
        align: ViewAlign,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        let selection =
            self.selection_in_window(&self.document.laid(area, mode, ctx), align, behaviour);
        if let Some(selection) = selection {
            self.set_selection(selection);
        }
    }

    /// The selection with its cursor at `align` in the view `laid` shows, if there is text there.
    fn selection_in_window(
        &self,
        laid: &Laid<'_>,
        align: ViewAlign,
        behaviour: Movement,
    ) -> Option<Selection> {
        let height = laid.text_area().height as usize;
        if height == 0 {
            return None;
        }
        let scrolloff = laid.scrolloff();
        let scrolloff = scrolloff.min(height.saturating_sub(1) / 2);
        let view_pos = laid.view();
        let (slice, layout) = (laid.text(), laid.layout());
        let text_fmt = layout.format();
        let annotations = layout.annotations();

        // Like helix, Center and Bottom align against the last viewport row
        // that has content, so a document shorter than the viewport targets
        // the middle/end of the text rather than empty rows.
        let top_row =
            visual_offset_from_block(slice, 0, view_pos.anchor, text_fmt, &annotations).0.row
                + view_pos.vertical_offset;
        let (total_rows, _) = softwrapped_dimensions(slice, text_fmt, &annotations);
        let last_visual_line =
            (height - 1).min(total_rows.saturating_sub(1).saturating_sub(top_row));

        let visual_line = match align {
            ViewAlign::Top => scrolloff,
            ViewAlign::Center => last_visual_line / 2,
            ViewAlign::Bottom => last_visual_line.saturating_sub(scrolloff),
        };
        // Both margins together can be taller than what the view shows of the document, at
        // its end or in a window of a few rows. The top margin wins then, so the cursor stays
        // where the view already is rather than moving and scrolling it back.
        let lowest = scrolloff.min(last_visual_line);
        let highest = last_visual_line.saturating_sub(scrolloff).max(lowest);
        let visual_line = visual_line.clamp(lowest, highest);
        let in_view = |row: usize| (view_pos.vertical_offset + row) as isize;
        let target = in_view(visual_line);
        let allowed = in_view(lowest)..=in_view(highest);

        let pos =
            match char_idx_on_text_row(slice, view_pos.anchor, target, 0, text_fmt, &annotations) {
                Ok(pos) => pos,
                // Rows of virtual lines hold no text. The nearest row that does and that the view
                // can show without scrolling takes their place; with none, there is nowhere to go.
                Err(rows) => {
                    let row = [rows.above, rows.below]
                        .into_iter()
                        .filter(|row| allowed.contains(row))
                        .min_by_key(|row| row.abs_diff(target))?;
                    char_idx_at_visual_offset(
                        slice,
                        view_pos.anchor,
                        row,
                        0,
                        text_fmt,
                        &annotations,
                    )
                    .0
                }
            };
        Some(
            self.document
                .selection()
                .clone()
                .transform(|range| range.put_cursor(slice, pos, behaviour == Movement::Extend)),
        )
    }

    /// Asks for the cursor's line to be put at `align` in the view.
    pub fn align_view(&mut self, align: ViewAlign) {
        self.document.align_view(align);
    }

    /// Horizontally center the viewport on the cursor. No-op when soft wrap
    /// is enabled (there is no horizontal scrolling to align).
    pub fn align_view_middle(&mut self, area: Rect, mode: Option<ModeId>, ctx: Ctx<'_, InWindow>) {
        let view = {
            let laid = self.document.laid(area, mode, ctx);
            let format = laid.layout().format();
            if format.soft_wrap {
                return;
            }
            let slice = laid.text();
            let cursor = self.document.cursor_char(slice);
            let view = laid.view();
            let annotations = laid.layout().annotations();
            let col =
                visual_offset_from_block(slice, view.anchor, cursor, format, &annotations).0.col;
            let horizontal_offset = col.saturating_sub(laid.text_area().width as usize / 2);
            ViewPosition { horizontal_offset, ..view }
        };
        self.document.set_view(view);
    }

    /// Scroll the view by `lines`, pulling the primary cursor along just
    /// enough to keep it inside the scrolloff bounds (otherwise the view
    /// would follow the cursor straight back).
    /// With [`Movement::Extend`] the pulled cursor extends the primary
    /// selection instead of collapsing it.
    pub fn scroll_view(
        &mut self,
        lines: u16,
        direction: Direction,
        behaviour: Movement,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
    ) {
        let height = area.height as usize;
        if height == 0 || lines == 0 {
            return;
        }
        let scrolloff = ctx.config().editor.scrolloff as usize;
        let scrolloff_top = scrolloff.min(height.saturating_sub(1) / 2);
        let scrolloff_bottom = scrolloff.min(height / 2);

        let document = &self.document;
        let (view, selection) = {
            let laid = document.laid(area, mode, ctx);
            let view_pos = laid.view();
            let (slice, layout) = (laid.text(), laid.layout());
            let text_fmt = layout.format();
            let annotations = layout.annotations();
            let offset = match direction {
                Direction::Forward => lines as isize,
                Direction::Backward => -(lines as isize),
            };
            let (anchor, vertical_offset) = char_idx_at_visual_offset(
                slice,
                view_pos.anchor,
                view_pos.vertical_offset as isize + offset,
                0,
                text_fmt,
                &annotations,
            );

            let cursor = document.cursor_char(slice);
            let head = match direction {
                Direction::Forward => {
                    let top = char_idx_at_visual_text_offset(
                        slice,
                        anchor,
                        (vertical_offset + scrolloff_top) as isize,
                        0,
                        text_fmt,
                        &annotations,
                        Direction::Forward,
                    );
                    (cursor < top).then_some(top)
                }
                Direction::Backward => {
                    let row = (vertical_offset + height - scrolloff_bottom - 1) as isize;
                    let bottom = char_idx_at_visual_text_offset(
                        slice,
                        anchor,
                        row,
                        0,
                        text_fmt,
                        &annotations,
                        Direction::Backward,
                    );
                    // The cursor is out of view only past the end of that row, not past its start.
                    let bottom_end = char_idx_at_visual_text_offset(
                        slice,
                        anchor,
                        row,
                        usize::MAX,
                        text_fmt,
                        &annotations,
                        Direction::Backward,
                    );
                    (cursor > bottom_end).then_some(bottom)
                }
            };
            let selection = head.map(|head| {
                let index = document.selection().primary_index();
                let primary = document.selection().primary().put_cursor(
                    slice,
                    head,
                    behaviour == Movement::Extend,
                );
                document.selection().clone().replace(index, primary)
            });
            (ViewPosition { anchor, vertical_offset, ..view_pos }, selection)
        };
        self.document.set_view(view);
        if let Some(selection) = selection {
            self.set_selection(selection);
        }
    }

    /// Select the entire document as a single range.
    pub fn select_all(&mut self) {
        let end = self.document.buffer.read().rope.len_chars();
        self.set_selection(Selection::single(0, end));
    }

    /// Delete the selected text.
    ///
    /// An empty range deletes nothing. In a block-cursor mode a bare cursor is not
    /// empty -- it covers its grapheme (see [`crate::selection::Range::min_width_1`]).
    pub fn delete_selection(&mut self, runtime: &GlobalRuntime) {
        let edit = {
            let buffer_guard = self.document.buffer.read();
            PreparedEdit::new(
                Transaction::delete_by_selection(
                    &buffer_guard.rope,
                    self.document.selection(),
                    |range| (range.from(), range.to()),
                ),
                buffer_guard.history.mutation_epoch(),
            )
        };
        let _ = self.apply_prepared_edit(&edit, runtime);
    }

    /// Indent every line touched by the selection by `count` of the buffer's levels. Blank
    /// lines are skipped. The selection's column positions shift by the
    /// inserted width on each affected line.
    pub fn indent(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) -> bool {
        self.indent_inner(count, config, runtime, false)
    }

    /// Remove up to `count` of the buffer's indent levels of leading whitespace from every
    /// line touched by the selection. Blank lines and lines with no
    /// leading whitespace are skipped.
    pub fn unindent(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) -> bool {
        self.indent_inner(count, config, runtime, true)
    }

    fn indent_inner(
        &mut self,
        count: u16,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
        unindent: bool,
    ) -> bool {
        let count = count.max(1) as usize;
        let (changes, any_change) = {
            let buffer_guard = self.document.buffer.read();
            let indentation = buffer_guard.indentation(config);
            let slice = buffer_guard.rope.slice(..);
            let selection = self.document.selection();
            let mut changes: Vec<Change> = Vec::new();
            let mut seen_lines = std::collections::HashSet::new();
            let mut any_change = false;

            for range in selection.iter() {
                let (start_line, end_line) = range.line_range(slice);
                for line in start_line..=end_line {
                    if !seen_lines.insert(line) {
                        continue;
                    }
                    if unindent {
                        let Some(chars_to_drop) = crate::movement::indent::unindent_leading_chars(
                            slice,
                            line,
                            &indentation,
                            count,
                        ) else {
                            continue;
                        };
                        if chars_to_drop == 0 {
                            continue;
                        }
                        let start = slice.line_to_char(line);
                        changes.push((start, start + chars_to_drop, None));
                        any_change = true;
                    } else {
                        let Some(unit) =
                            crate::movement::indent::indent_unit(slice, line, &indentation, count)
                        else {
                            continue;
                        };
                        let pos = slice.line_to_char(line);
                        changes.push((pos, pos, Some(unit)));
                        any_change = true;
                    }
                }
            }

            (changes, any_change)
        };

        if !any_change {
            return false;
        }

        let edit = {
            let buffer_guard = self.document.buffer.read();
            let txn = Transaction::change(&buffer_guard.rope, changes.into_iter());
            PreparedEdit::new(txn, buffer_guard.history.mutation_epoch())
        };
        self.apply_prepared_edit(&edit, runtime)
    }
}

#[cfg(test)]
mod test {

    use ratatui::layout::Rect;
    use ropey::Rope;
    use smallvec::smallvec;

    use super::*;
    use crate::buffer::core::Buffer;
    use crate::buffer::core::BufferSource;
    use crate::buffer::shared::SharedBuffer;
    use crate::catalog::Catalogs;
    use crate::config::EditorConfig;
    use crate::config::ThemeConfig;
    use crate::indent::IndentStyle;
    use crate::indent::IndentWidth;
    use crate::indent::Indentation;
    use crate::indent::TabWidth;
    use crate::position::Position;
    use crate::test::runtime;
    use crate::tui::widget::editor::NoopEditorMovementFactory;
    use crate::tui::widget::editor::movement::EditorMovementFactory;

    /// Editor over an in-memory buffer.
    fn editor(text: &str) -> Editor {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "test".into() },
            Rope::from_str(text),
            None,
        );
        Editor::new(SharedBuffer::new(buffer), NoopEditorMovementFactory.create(), 1)
    }

    /// Runs `run` with a 20 by 10 area and the view of a window configured with `config`.
    fn laid_out<R>(config: &EditorConfig, run: impl FnOnce(Rect, Ctx<'_, InWindow>) -> R) -> R {
        laid_out_in(config, 20, 10, run)
    }

    fn laid_out_in<R>(
        config: &EditorConfig,
        width: u16,
        height: u16,
        run: impl FnOnce(Rect, Ctx<'_, InWindow>) -> R,
    ) -> R {
        runtime::viewing(config.clone(), |view| run(Rect::new(0, 0, width, height), view))
    }

    fn test_config() -> EditorConfig {
        EditorConfig { scrolloff: 2, ..EditorConfig::default() }
    }

    /// A 30-line document ("line 0\n" .. "line 29\n").
    fn editor_30_lines() -> Editor {
        let text: String = (0..30).map(|i| format!("line {i}\n")).collect();
        editor(&text)
    }

    fn line(editor: &Editor, line: usize) -> usize {
        editor.document.buffer.read().rope.line_to_char(line)
    }

    fn cursor_line(editor: &Editor) -> usize {
        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        slice.char_to_line(editor.document.selection().primary().cursor(slice))
    }

    fn cursor_col(editor: &Editor) -> usize {
        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        let pos = editor.document.selection().primary().cursor(slice);
        pos - slice.line_to_char(slice.char_to_line(pos))
    }

    fn j(editor: &mut Editor, config: &EditorConfig) {
        laid_out(config, |area, view| {
            editor.move_visual_line_down(1, Movement::Move, area, None, view)
        });
    }
    fn gj(editor: &mut Editor, config: &EditorConfig) {
        laid_out(config, |area, view| editor.move_line_down(1, Movement::Move, area, None, view));
    }
    fn gk(editor: &mut Editor, config: &EditorConfig) {
        laid_out(config, |area, view| editor.move_line_up(1, Movement::Move, area, None, view));
    }

    #[test]
    fn test_scroll_view_pulls_cursor_only_at_scrolloff() {
        let mut editor = editor_30_lines();
        let config = test_config();
        editor.set_selection(Selection::point(line(&editor, 5)));

        // A cursor still inside the scrolloff bounds stays put.
        laid_out(&config, |area, view| {
            editor.scroll_view(1, Direction::Forward, Movement::Move, area, None, view)
        });
        assert_eq!(editor.document.saved_view().anchor, line(&editor, 1));
        assert_eq!(cursor_line(&editor), 5);

        // Scrolling the top edge (anchor + scrolloff) past the cursor pulls
        // the cursor along to the edge.
        laid_out(&config, |area, view| {
            editor.scroll_view(4, Direction::Forward, Movement::Move, area, None, view)
        });
        assert_eq!(editor.document.saved_view().anchor, line(&editor, 5));
        assert_eq!(cursor_line(&editor), 7);

        // Same on the way back up: the bottom edge is
        // anchor + height - 1 - scrolloff.
        editor.set_selection(Selection::point(line(&editor, 12)));
        laid_out(&config, |area, view| {
            editor.scroll_view(1, Direction::Backward, Movement::Move, area, None, view)
        });
        assert_eq!(editor.document.saved_view().anchor, line(&editor, 4));
        assert_eq!(cursor_line(&editor), 11);
    }

    #[test]
    fn test_scroll_view_extend_keeps_anchor() {
        let mut editor = editor_30_lines();
        let config = test_config();
        editor.set_selection(Selection::point(0));

        laid_out(&config, |area, view| {
            editor.scroll_view(5, Direction::Forward, Movement::Extend, area, None, view)
        });
        let range = editor.document.selection().primary();
        assert_eq!(range.anchor, 0);
        assert_eq!(cursor_line(&editor), 7);

        // The Move flavour collapses the pulled selection to a point.
        editor.set_selection(Selection::point(0));
        editor.document.set_view(ViewPosition::default());
        laid_out(&config, |area, view| {
            editor.scroll_view(5, Direction::Forward, Movement::Move, area, None, view)
        });
        let range = editor.document.selection().primary();
        assert_eq!(range.anchor, range.head);
        assert_eq!(cursor_line(&editor), 7);
    }

    #[test]
    fn test_goto_window() {
        let mut editor = editor_30_lines();
        let config = test_config();
        let anchor = line(&editor, 5);
        editor.set_selection(Selection::point(line(&editor, 8)));
        editor.document.set_view(ViewPosition { anchor, ..ViewPosition::default() });

        // Top/Bottom respect scrolloff; Center splits the full viewport.
        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Top, Movement::Move, area, None, view)
        });
        assert_eq!(cursor_line(&editor), 7);
        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Center, Movement::Move, area, None, view)
        });
        assert_eq!(cursor_line(&editor), 9);
        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Bottom, Movement::Move, area, None, view)
        });
        assert_eq!(cursor_line(&editor), 12);

        // Extend keeps the selection anchored at the original position;
        // extending backward keeps the grapheme under the original cursor
        // selected, so the anchor sits one past it.
        editor.set_selection(Selection::point(line(&editor, 9)));
        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Top, Movement::Extend, area, None, view)
        });
        let range = editor.document.selection().primary();
        assert_eq!(range.anchor, line(&editor, 9) + 1);
        assert_eq!(cursor_line(&editor), 7);
    }

    #[test]
    fn test_goto_window_short_doc() {
        // 4 lines in a 10-row viewport: alignment targets the last row with
        // content (row 4, the line past the trailing newline), not row 9.
        let mut editor = editor("a\nb\nc\nd\n");
        let config = EditorConfig { scrolloff: 0, ..test_config() };

        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Top, Movement::Move, area, None, view)
        });
        assert_eq!(cursor_line(&editor), 0);
        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Center, Movement::Move, area, None, view)
        });
        assert_eq!(cursor_line(&editor), 2);
        laid_out(&config, |area, view| {
            editor.goto_window(ViewAlign::Bottom, Movement::Move, area, None, view)
        });
        assert_eq!(cursor_line(&editor), 4);
    }

    #[test]
    fn test_align_view_middle() {
        let text = "x".repeat(100);
        let mut editor = editor(&text);
        let config = test_config();

        // Cursor at column 50 in a width-20 viewport: scroll to 50 - 20/2.
        editor.set_selection(Selection::point(50));
        laid_out(&config, |area, view| editor.align_view_middle(area, None, view));
        assert_eq!(editor.document.saved_view().horizontal_offset, 40);

        // Near the line start there is nothing to scroll.
        editor.set_selection(Selection::point(5));
        laid_out(&config, |area, view| editor.align_view_middle(area, None, view));
        assert_eq!(editor.document.saved_view().horizontal_offset, 0);

        // With soft wrap there is no horizontal scrolling to align: no-op.
        let mut soft_wrap_config = test_config();
        soft_wrap_config.soft_wrap.enable = true;
        editor.set_selection(Selection::point(50));
        laid_out(&soft_wrap_config, |area, view| editor.align_view_middle(area, None, view));
        assert_eq!(editor.document.saved_view().horizontal_offset, 0);
    }

    #[test]
    fn test_visual_line_preserves_sticky_column_through_short_lines() {
        let mut editor = editor("hello\nhi\nworld\nhi\nfive\n");
        let config = test_config();
        editor.set_selection(Selection::point(4));

        j(&mut editor, &config);
        assert_eq!(cursor_line(&editor), 1);
        assert_eq!(cursor_col(&editor), 2);

        j(&mut editor, &config);
        assert_eq!(cursor_line(&editor), 2);
        assert_eq!(cursor_col(&editor), 4);

        j(&mut editor, &config);
        assert_eq!(cursor_line(&editor), 3);
        assert_eq!(cursor_col(&editor), 2);

        j(&mut editor, &config);
        assert_eq!(cursor_line(&editor), 4);
        assert_eq!(cursor_col(&editor), 4);
    }

    /// Apply what a block-cursor mode's settle would.
    fn widen(editor: &mut Editor) {
        let selection = {
            let buffer_guard = editor.document.buffer.read();
            editor.document.selection().clone().min_width_1(buffer_guard.rope.slice(..))
        };
        editor.set_selection(selection);
    }

    #[test]
    fn test_sticky_column_survives_widening_between_moves() {
        // Widening moves `head` but leaves `cursor()` and the sticky column alone, so a
        // j/k chain keeps its column either way.
        let mut editor = editor("hello\nhi\nworld\nhi\nfive\n");
        let config = test_config();
        editor.set_selection(Selection::point(4));
        widen(&mut editor);

        for (line, col) in [(1, 2), (2, 4), (3, 2), (4, 4)] {
            j(&mut editor, &config);
            widen(&mut editor);
            assert_eq!(cursor_line(&editor), line);
            assert_eq!(cursor_col(&editor), col);
        }
    }

    #[test]
    fn test_visual_line_j_soft_wrap() {
        // Editor config uses `wrap_indicator = "-> "` (3 chars) by default,
        // viewport 12. Visual layout:
        //   row 0: "abcdefghijkl" cols 0..=11
        //   row 1: "-> " (cols 0..=2 wrap_ind), "mnopqrstu" cols 3..=11
        //   row 2: "-> " cols 0..=2, "vwxyz" cols 3..=7
        //   row 3: "bcde" cols 0..=3, "\n" col 4 (logical line 1, no wrap_ind)
        // Cursor at char 13 ('n', row 1 col 4). j → row 2 col 4 = 'w' (char 22).
        // j → row 3 col 4 — 'bcde' only fills cols 0..=3; the next grapheme
        // is the trailing '\n' at col 4 (char 31). The algorithm pins the
        // target col even when the row is short.
        let mut editor = editor("abcdefghijklmnopqrstuvwxyz\nbcde\n");
        let mut config = test_config();
        config.soft_wrap.enable = true;
        editor.set_selection(Selection::point(13));

        laid_out_in(&config, 12, 10, |area, view| {
            editor.move_visual_line_down(1, Movement::Move, area, None, view)
        });
        assert_eq!(
            editor
                .document
                .selection()
                .primary()
                .cursor(editor.document.buffer.read().rope.slice(..)),
            22,
        );

        laid_out_in(&config, 12, 10, |area, view| {
            editor.move_visual_line_down(1, Movement::Move, area, None, view)
        });
        assert_eq!(
            editor
                .document
                .selection()
                .primary()
                .cursor(editor.document.buffer.read().rope.slice(..)),
            31,
        );
    }

    #[test]
    fn test_visual_line_extend_keeps_anchor() {
        let mut editor = editor("hello\nhi\nworld\n");
        let config = test_config();
        editor.set_selection(Selection::point(4));

        let original_anchor = editor.document.selection().primary().anchor;
        laid_out(&config, |area, view| {
            editor.move_visual_line_down(1, Movement::Extend, area, None, view)
        });
        // Anchor stays put even though the head moves down.
        assert_eq!(editor.document.selection().primary().anchor, original_anchor);
        assert_eq!(cursor_line(&editor), 1);
        // Cursor clamped to "hi".
        assert_eq!(cursor_col(&editor), 2);
    }

    #[test]
    fn test_textual_line_keeps_sticky_column_too() {
        // `gj`/`gk` (`Textual` mode) keeps the sticky column just like `j`/`k`
        // does. The only behavior the two flavors differ on is soft-wrap
        // awareness, which isn't exercised here, so we just assert that the
        // column is preserved across a jump back up.
        let mut editor = editor("hello\nhi\nworld\n");
        let config = test_config();
        editor.set_selection(Selection::point(4));

        gj(&mut editor, &config);
        assert_eq!(cursor_col(&editor), 2);
        gk(&mut editor, &config);
        // Sticky column restored on the wider line.
        assert_eq!(cursor_col(&editor), 4);
    }

    #[test]
    fn test_horizontal_move_clears_sticky_column() {
        // A horizontal jump should clear the sticky col so the next vertical
        // motion starts fresh from the new cursor column. `put_cursor` clears
        // it for non-extending moves; vertical motion then writes the new col.
        let mut editor = editor("hello\nhi\nworld\n");
        let config = test_config();
        editor.set_selection(Selection::point(4));

        // Build up a sticky col by jumping down twice.
        j(&mut editor, &config);
        j(&mut editor, &config);
        assert_eq!(
            editor.document.selection().primary().old_visual_position,
            Some(Position::new(0, 4))
        );

        // Horizontal move clears it.
        editor.transform_selection(|buffer, range| {
            let text = buffer.rope().slice(..);
            range.put_cursor(text, range.cursor(text) - 1, false)
        });
        assert_eq!(editor.document.selection().primary().old_visual_position, None);
    }

    #[test]
    fn test_vertical_motion_preserves_sticky_column_per_cursor() {
        // With two cursors on a mixed-width buffer, each one should end up
        // with its own sticky column rather than the second range
        // inheriting state from the first.
        let mut editor = editor("hello\nhi\nworld\nshort\n");
        let config = test_config();
        // Cursor 1: line 0, col 4 (sticky col 4 will survive).
        // Cursor 2: line 2, col 1 (sticky col 1 will survive).
        let line2_start = line(&editor, 2);
        editor.set_selection(Selection::new(
            smallvec![Range::new(4, 4), Range::new(line2_start + 1, line2_start + 1)],
            0,
        ));

        laid_out(&config, |area, view| {
            editor.move_visual_line_down(1, Movement::Move, area, None, view)
        });

        // Each range should land on its expected line with the expected
        // sticky column, independently. Cursor 1 should jump from line 0
        // to line 1 (clamped to "hi", col 2), keeping col 4 as its sticky
        // column. Cursor 2 should jump from line 2 to line 3 (clamped to
        // "short", col 5), keeping col 1 as its sticky column.
        let ranges = editor.document.selection().ranges();
        assert_eq!(ranges.len(), 2);

        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        let first_pos = ranges[0].cursor(slice);
        let second_pos = ranges[1].cursor(slice);

        assert_eq!(slice.char_to_line(first_pos), 1);
        assert_eq!(ranges[0].old_visual_position, Some(Position::new(0, 4)));

        assert_eq!(slice.char_to_line(second_pos), 3);
        assert_eq!(ranges[1].old_visual_position, Some(Position::new(0, 1)));
    }

    // open_line_below: inserts a blank line below the cursor's line and
    // lands the cursor at column 0 of the new blank line.
    #[test]
    fn test_open_line_below_inserts_blank_line_and_places_cursor_at_col0() {
        let mut editor = editor("hello\nworld");
        editor.set_selection(Selection::point(2)); // middle of "hello"
        let runtime = test_runtime();

        editor.open_line_below(1, &EditorConfig::default(), runtime);

        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        assert_eq!(slice.to_string(), "hello\n\nworld");
        let pos = editor.document.selection().primary().cursor(slice);
        assert_eq!(slice.char_to_line(pos), 1, "cursor should land on the new blank line");
        assert_eq!(pos - slice.line_to_char(1), 0, "cursor should be at column 0");
    }

    // open_line_above: inserts a blank line above the cursor's line and
    // lands the cursor at column 0 of the new blank line.
    #[test]
    fn test_open_line_above_inserts_blank_line_and_places_cursor_at_col0() {
        let mut editor = editor("hello\nworld");
        editor.set_selection(Selection::point(7)); // middle of "world"
        let runtime = test_runtime();

        editor.open_line_above(1, &EditorConfig::default(), runtime);

        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        assert_eq!(slice.to_string(), "hello\n\nworld");
        let pos = editor.document.selection().primary().cursor(slice);
        assert_eq!(slice.char_to_line(pos), 1, "cursor should land on the new blank line");
        assert_eq!(pos - slice.line_to_char(1), 0, "cursor should be at column 0");
    }

    // open_line_below with multi-cursor: each cursor produces its own blank
    // line; cursors collapse to single points at col 0 of each new line.
    #[test]
    fn test_open_line_below_multi_cursor() {
        let mut editor = editor("aaa\nbbb\nccc");
        let sel = Selection::new(smallvec![Range::point(1), Range::point(5)], 0);
        editor.set_selection(sel);
        let runtime = test_runtime();

        editor.open_line_below(1, &EditorConfig::default(), runtime);

        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        // Each cursor's line gets a blank line inserted below it; the inserted
        // blank lines stack up.
        assert_eq!(slice.to_string(), "aaa\n\nbbb\n\nccc");
        let ranges = editor.document.selection().ranges();
        assert_eq!(ranges.len(), 2);
        for range in ranges {
            let pos = range.cursor(slice);
            assert_eq!(pos - slice.line_to_char(slice.char_to_line(pos)), 0);
        }
    }

    // Two cursors on the same line pressing `o` should produce two new lines
    // with each cursor landing on its own new line.
    #[test]
    fn test_open_line_below_same_line_cursors_yield_two_lines() {
        let mut editor = editor("hello\nworld");
        let sel = Selection::new(smallvec![Range::point(1), Range::point(4)], 0);
        editor.set_selection(sel);
        let runtime = test_runtime();

        editor.open_line_below(1, &EditorConfig::default(), runtime);

        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        assert_eq!(slice.to_string(), "hello\n\n\nworld");
        let ranges = editor.document.selection().ranges();
        assert_eq!(ranges.len(), 2);
        let positions: Vec<usize> = ranges.iter().map(|r| r.cursor(slice)).collect();
        assert_eq!(positions, vec![6, 7], "each cursor lands on its own new blank line");
    }

    fn test_runtime() -> &'static GlobalRuntime {
        use std::sync::OnceLock;
        static RUNTIME: OnceLock<GlobalRuntime> = OnceLock::new();
        RUNTIME.get_or_init(|| {
            GlobalRuntime::new(&ThemeConfig::default(), Catalogs::new()).expect("test runtime")
        })
    }

    #[test]
    fn test_indent_inserts_one_indent_level_at_line_start() {
        let mut ed = editor("hello");
        ed.set_selection(Selection::point(2));
        assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "    hello");
    }

    #[test]
    fn test_indent_with_tabs_style_inserts_a_tab() {
        let tabs = Indentation::tabs(TabWidth::new(4).expect("1 to 16"));
        let config = EditorConfig { indentation: tabs, ..EditorConfig::default() };
        let mut ed = editor("hello");
        ed.set_selection(Selection::point(2));
        assert!(ed.indent(1, &config, test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "\thello");
    }

    #[test]
    fn test_indent_with_spaces_uses_indent_width() {
        let spaces = Indentation::spaces(IndentWidth::new(2).expect("1 to 16"));
        let config = EditorConfig { indentation: spaces, ..EditorConfig::default() };
        let mut ed = editor("hello");
        ed.set_selection(Selection::point(2));
        assert!(ed.indent(1, &config, test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "  hello");
    }

    #[test]
    fn test_indent_count_multiplies_level() {
        let mut ed = editor("hello");
        ed.set_selection(Selection::point(2));
        assert!(ed.indent(3, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "            hello");
    }

    #[test]
    fn test_indent_multi_line_selection() {
        let mut ed = editor("a\nb\nc");
        ed.set_selection(Selection::single(0, 5));
        assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "    a\n    b\n    c");
    }

    #[test]
    fn test_indent_skips_blank_lines() {
        let mut ed = editor("a\n\nb");
        ed.set_selection(Selection::single(0, 4));
        assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "    a\n\n    b");
    }

    #[test]
    fn test_indent_blanks_only_returns_false() {
        let mut ed = editor("\n\n\n");
        ed.set_selection(Selection::single(0, 0));
        let base_revision = ed.document.buffer.read().history.current_revision();
        assert!(!ed.indent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "\n\n\n");
        assert_eq!(buffer_guard.history.current_revision(), base_revision);
    }

    #[test]
    fn test_indent_dedups_multi_range_same_line() {
        // Three cursors on the same line should produce ONE indent level, not three.
        let mut ed = editor("hello");
        let sel = Selection::new(smallvec![Range::point(1), Range::point(2), Range::point(3)], 0);
        ed.set_selection(sel);
        assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "    hello");
    }

    #[test]
    fn test_unindent_removes_one_indent_level() {
        let mut ed = editor("    hello");
        ed.set_selection(Selection::point(4));
        assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "hello");
    }

    #[test]
    fn test_unindent_with_spaces_removes_indent_width() {
        let mut ed = editor("    hello");
        ed.document.buffer.write().set_indent_override(Some(IndentStyle::spaces(2)));
        ed.set_selection(Selection::point(4));
        assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "  hello");
    }

    #[test]
    fn test_unindent_stops_at_first_non_whitespace() {
        let mut ed = editor("  hello");
        ed.set_selection(Selection::point(2));
        assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "hello");
    }

    #[test]
    fn test_unindent_no_leading_whitespace_returns_false() {
        let mut ed = editor("hello");
        ed.set_selection(Selection::point(2));
        let base_revision = ed.document.buffer.read().history.current_revision();
        assert!(!ed.unindent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "hello");
        assert_eq!(buffer_guard.history.current_revision(), base_revision);
    }

    #[test]
    fn test_unindent_skips_blank_lines() {
        let mut ed = editor("    a\n\n    b");
        ed.set_selection(Selection::single(0, 10));
        assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "a\n\nb");
    }

    #[test]
    fn test_indent_shifts_cursor_with_inserted_indent() {
        let mut ed = editor("hello");
        ed.set_selection(Selection::point(2));
        assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "    hello");
        assert_eq!(ed.document.selection().primary().from(), 6);
        assert_eq!(ed.document.selection().primary().to(), 6);
    }

    #[test]
    fn test_unindent_shifts_cursor_with_removed_indent() {
        let mut ed = editor("    hello");
        ed.set_selection(Selection::point(6));
        assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "hello");
        assert_eq!(ed.document.selection().primary().from(), 2);
        assert_eq!(ed.document.selection().primary().to(), 2);
    }

    #[test]
    fn test_transform_selection_gives_each_range_its_buffer_and_merges_what_overlaps() {
        let mut editor = editor("one\ntwo\nsix");
        let ranges = smallvec![Range::point(1), Range::new(5, 6), Range::point(9)];
        editor.set_selection(Selection::new(ranges, 1));

        let mut given = Vec::new();
        editor.transform_selection(|buffer, range| {
            assert_eq!(buffer.rope().len_lines(), 3);
            given.push((range.anchor, range.head));
            Range::new(range.anchor + 1, range.head + 2)
        });
        assert_eq!(given, [(1, 1), (5, 6), (9, 9)]);
        let selection = editor.document.selection();
        assert_eq!(selection.ranges(), [Range::new(2, 3), Range::new(6, 8), Range::new(10, 11)]);
        assert_eq!(selection.primary_index(), 1);

        editor.transform_selection(|_, range| Range::new(0, range.head));
        assert_eq!(editor.document.selection().ranges(), [Range::new(0, 11)]);
        assert_eq!(editor.document.selection().primary_index(), 0);
    }

    #[test]
    fn test_transform_selection_by_row_gives_how_the_text_is_drawn() {
        let mut editor = editor("one\ntwo");
        let ranges = smallvec![Range::point(1), Range::point(5)];
        editor.set_selection(Selection::new(ranges, 1));

        let mut config = test_config();
        config.soft_wrap.enable = true;
        let mut given = Vec::new();
        laid_out(&config, |area, view| {
            editor.transform_selection_by_row(area, None, view, |text, range, format, _| {
                assert!(format.soft_wrap);
                given.push((text.len_chars(), range.head));
                Range::point(range.head + 1)
            });
        });
        assert_eq!(given, [(7, 1), (7, 5)]);
        let selection = editor.document.selection();
        assert_eq!(selection.ranges(), [Range::point(2), Range::point(6)]);
        assert_eq!(selection.primary_index(), 1);
    }
}
