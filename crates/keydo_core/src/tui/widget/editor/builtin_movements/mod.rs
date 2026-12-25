//! What movement plugins share on the editor widget.
//!
//! [`Editor::transform_selection`] and [`Editor::transform_selection_by_row`] apply a plugin's own
//! motions. The rest edits and reshapes the selection, or needs the layout, indentation or language
//! that core has.
//!
//! A method that uses where the cursor is, and not only the text selected, takes it to be a block
//! on a character: moving by row or scrolling the view does, as does adding a line beside the
//! cursor's. For a caret between characters, apply [`visual_target`] or [`textual_target`] with
//! [`Editor::transform_selection_by_row`].
//!
//! Names follow [`crate::movement`], plus `align_*`/`scroll_*` for operations that move the
//! viewport instead of the cursor.
//!
//! [`textual_target`]: crate::movement::vertical::textual_target
//! [`visual_target`]: crate::movement::vertical::visual_target

use keydo_stdx::rope::RopeSliceExt;
use ratatui::layout::Rect;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::Tendril;
use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::context::Ctx;
use crate::context::InWindow;
use crate::graphemes::nth_next_grapheme_boundary;
use crate::indent::Open;
use crate::mode::ModeId;
use crate::movement;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::movement::line_copy::copy_selection_on_line;
use crate::movement::vertical::move_vertically;
use crate::movement::vertical::move_vertically_visual;
use crate::position::char_idx_at_visual_offset;
use crate::position::char_idx_at_visual_text_offset;
use crate::position::char_idx_on_text_row;
use crate::position::softwrapped_dimensions;
use crate::position::visual_offset_from_block;
use crate::runtime::GlobalRuntime;
use crate::selection;
use crate::selection::Range;
use crate::selection::Selection;
use crate::transaction::Assoc;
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
    &TextAnnotations<'_>,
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
    /// `area` in `mode`: its format, and what else is drawn among it. The buffer is locked in the
    /// same way.
    pub fn transform_selection_by_row(
        &mut self,
        area: Rect,
        mode: Option<ModeId>,
        ctx: Ctx<'_, InWindow>,
        mut transform: impl FnMut(RopeSlice<'_>, Range, &TextFormat, &TextAnnotations<'_>) -> Range,
    ) {
        let selection = {
            let laid = self.document.laid(area, mode, ctx);
            let (text, format) = (laid.text(), laid.layout().format());
            let annotations = laid.layout().annotations();
            let selection = self.document.selection().clone();
            selection.transform(|range| transform(text, range, format, &annotations))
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

    /// Select `count` lines from the current one; repeating extends the selection
    /// `count` lines further down.
    pub fn extend_line_below(&mut self, count: u16) {
        self.transform_selection(|buffer, range| {
            movement::extend_line_below(buffer.rope.slice(..), range, count.into())
        });
    }

    /// Collapse every range to a point at its block cursor.
    pub fn collapse_selection(&mut self) {
        self.transform_selection(|buffer, range| {
            movement::collapse_selection(buffer.rope.slice(..), range)
        });
    }

    /// Extend every range to cover the full lines it touches.
    pub fn extend_to_line_bounds(&mut self) {
        self.transform_selection(|buffer, range| {
            movement::extend_to_line_bounds(buffer.rope.slice(..), range)
        });
    }

    /// Shrink every range to the line boundaries inside it.
    pub fn shrink_to_line_bounds(&mut self) {
        self.transform_selection(|buffer, range| {
            movement::shrink_to_line_bounds(buffer.rope.slice(..), range)
        });
    }

    /// Select the entire document as a single range.
    pub fn select_all(&mut self) {
        let end = self.document.buffer.read().rope.len_chars();
        self.set_selection(Selection::single(0, end));
    }

    /// Swap the anchor and head of every range.
    pub fn flip_selections(&mut self) {
        self.transform_selection(|_, range| range.flip());
    }

    /// Make every range face forward (anchor before head).
    pub fn ensure_selections_forward(&mut self) {
        self.transform_selection(|_, range| range.with_direction(Direction::Forward));
    }

    /// Trim surrounding whitespace from every range. Ranges that are empty or
    /// all whitespace are dropped; if that drops everything, fall back to
    /// collapsing to the primary cursor.
    pub fn trim_selections(&mut self) {
        let trimmed = {
            let buffer_guard = self.document.buffer.read();
            let slice = buffer_guard.rope.slice(..);
            selection::trim_selections(slice, self.document.selection())
        };
        match trimmed {
            Some(selection) => self.set_selection(selection),
            None => {
                self.collapse_selection();
                self.keep_primary_selection();
            }
        }
    }

    /// Add `count` copies of every range on the lines past it in `direction`, in the same columns,
    /// passing over lines too short to have them.
    pub fn copy_selection_on_line(
        &mut self,
        direction: Direction,
        count: u16,
        config: &EditorConfig,
    ) {
        let copied = {
            let buffer = self.document.buffer.read();
            let tab_width = buffer.indentation(config).tab_width().get().into();
            let selection = self.document.selection();
            let text = buffer.rope.slice(..);
            copy_selection_on_line(text, selection, direction, count.into(), tab_width)
        };
        self.set_selection(copied);
    }

    /// Keep only the primary range.
    pub fn keep_primary_selection(&mut self) {
        self.set_selection(self.document.selection().clone().into_single());
    }

    /// Remove the primary range, unless it is the only one.
    pub fn remove_primary_selection(&mut self) {
        if self.document.selection().len() > 1 {
            let index = self.document.selection().primary_index();
            self.set_selection(self.document.selection().clone().remove(index));
        }
    }

    /// Cycle which range is primary.
    pub fn rotate_selections(&mut self, direction: Direction) {
        let len = self.document.selection().len();
        let index = self.document.selection().primary_index();
        let mut selection = self.document.selection().clone();
        selection.set_primary_index(match direction {
            Direction::Forward => (index + 1) % len,
            Direction::Backward => (index + len - 1) % len,
        });
        self.set_selection(selection);
    }

    /// Merge every range into one covering them all.
    pub fn merge_selections(&mut self) {
        self.set_selection(self.document.selection().clone().merge_ranges());
    }

    /// Merge ranges that touch or overlap.
    pub fn merge_consecutive_selections(&mut self) {
        self.set_selection(self.document.selection().clone().merge_consecutive_ranges());
    }

    /// Split every range into one range per line it covers.
    pub fn split_selection_on_newline(&mut self) {
        let buffer_guard = self.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        let selection = selection::split_on_newline(slice, self.document.selection());
        drop(buffer_guard);
        self.set_selection(selection);
    }

    /// Delete the selected text.
    ///
    /// An empty range deletes nothing. In a block-cursor mode a bare cursor is not
    /// empty -- it covers its grapheme (see [`crate::selection::Range::min_width_1`]).
    pub fn delete_selection(&mut self, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            editor.delete_selection(runtime);
        };
        self.as_step(again, |editor| {
            let edit = {
                let buffer_guard = editor.document.buffer.read();
                PreparedEdit::new(
                    Transaction::delete_by_selection(
                        &buffer_guard.rope,
                        editor.document.selection(),
                        |range| (range.from(), range.to()),
                    ),
                    buffer_guard.history.mutation_epoch(),
                )
            };
            let _ = editor.apply_prepared_edit(&edit, runtime);
        })
    }

    /// Replace characters starting at the cursor with copies of `ch`.
    ///
    /// A count spans that many graphemes from the start of each range, stopping where the next
    /// range starts. Without one the range is replaced as it stands -- in a block-cursor mode, the
    /// grapheme under the cursor.
    pub fn replace_with_char(&mut self, ch: char, count: u16, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            editor.replace_with_char(ch, count, runtime);
        };
        self.as_step(again, |editor| {
            let spans = count.max(1) as usize;
            let edit = {
                let buffer_guard = editor.document.buffer.read();
                let slice = buffer_guard.rope.slice(..);
                let selection = editor.document.selection();
                let copies = |count: usize| Some(Tendril::from(ch.to_string().repeat(count)));

                let mut next_ranges = selection.iter().skip(1);
                let txn =
                    Transaction::change_by_selection(&buffer_guard.rope, selection, |range| {
                        let next_start = next_ranges.next().map(Range::from);
                        if spans == 1 {
                            return (range.from(), range.to(), copies(range.len()));
                        }
                        let end = nth_next_grapheme_boundary(slice, range.from(), spans);
                        match next_start {
                            Some(next) if next < end => {
                                let replaced = slice.slice(range.from()..next).graphemes().count();
                                (range.from(), next, copies(replaced))
                            }
                            _ => (range.from(), end, copies(spans)),
                        }
                    });

                PreparedEdit::new(txn, buffer_guard.history.mutation_epoch())
            };
            let _ = editor.apply_prepared_edit(&edit, runtime);
        })
    }

    /// Apply a case transform (toggle/upper/lower) to the selected text in
    /// every range.
    pub fn change_case(
        &mut self,
        kind: crate::movement::case::CaseTransform,
        runtime: &GlobalRuntime,
    ) {
        let again = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            editor.change_case(kind, runtime);
        };
        self.as_step(again, |editor| {
            let edit = {
                let buffer_guard = editor.document.buffer.read();
                let txn = Transaction::change_by_selection(
                    &buffer_guard.rope,
                    editor.document.selection(),
                    |range| {
                        let slice = range.slice(buffer_guard.rope.slice(..));
                        let text = crate::movement::case::transform(slice, kind);
                        (range.from(), range.to(), Some(text))
                    },
                );
                PreparedEdit::new(txn, buffer_guard.history.mutation_epoch())
            };
            let _ = editor.apply_prepared_edit(&edit, runtime);
        })
    }

    /// Add `amount` to the integer in every selected range. Negative
    /// amounts subtract. Ranges whose text is empty or does not parse as
    /// a supported integer literal are left unchanged. When no range is
    /// incremented the buffer is not modified and `false` is returned.
    ///
    /// The selection is updated to cover the rewritten text in each range
    /// that was changed, matching the change in length.
    pub fn increment_number(&mut self, amount: i64, runtime: &GlobalRuntime) -> bool {
        let again = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            editor.increment_number(amount, runtime);
        };
        self.as_step(again, |editor| {
            let (changes, new_selection) = {
                let buffer_guard = editor.document.buffer.read();
                let slice = buffer_guard.rope.slice(..);
                let selection = editor.document.selection();
                let mut changes: Vec<Change> = Vec::with_capacity(selection.len());
                let mut new_ranges: SmallVec<[Range; 1]> = SmallVec::with_capacity(selection.len());
                let mut cumulative_length_diff: i128 = 0;

                for range in selection.iter() {
                    let new_from = ((range.from() as i128) + cumulative_length_diff) as usize;
                    let new_text =
                        crate::movement::increment::integer(&range.fragment(slice), amount);
                    match new_text {
                        None => {
                            new_ranges.push(Range::new(
                                new_from,
                                ((range.to() as i128) + cumulative_length_diff) as usize,
                            ));
                        }
                        Some(new_text) => {
                            let new_char_len = new_text.as_str().chars().count();
                            let original_len = range.to() - range.from();
                            cumulative_length_diff += new_char_len as i128 - original_len as i128;
                            new_ranges.push(Range::new(new_from, new_from + new_char_len));
                            changes.push((range.from(), range.to(), Some(new_text)));
                        }
                    }
                }

                (changes, Selection::new(new_ranges, selection.primary_index()))
            };

            if changes.iter().all(|(_, _, t)| t.is_none()) {
                return false;
            }

            let edit = {
                let buffer_guard = editor.document.buffer.read();
                let txn = Transaction::change(&buffer_guard.rope, changes.into_iter())
                    .with_selection(new_selection);
                PreparedEdit::new(txn, buffer_guard.history.mutation_epoch())
            };
            editor.apply_prepared_edit(&edit, runtime)
        })
    }

    /// Insert a blank line below each cursor's line without moving the
    /// cursor.
    pub fn insert_newline_below(&mut self, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            editor.insert_newline_below(runtime);
        };
        self.as_step(again, |editor| {
            editor.add_blank_lines(runtime, Open::Below);
        })
    }

    /// Insert a blank line above each cursor's line without moving the
    /// cursor.
    pub fn insert_newline_above(&mut self, runtime: &GlobalRuntime) {
        let again = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            editor.insert_newline_above(runtime);
        };
        self.as_step(again, |editor| {
            editor.add_blank_lines(runtime, Open::Above);
        })
    }

    /// Indent every line touched by the selection by `count` of the buffer's levels. Blank
    /// lines are skipped. The selection's column positions shift by the
    /// inserted width on each affected line.
    pub fn indent(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) -> bool {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.indent(count, config, runtime);
        };
        self.as_step(again, |editor| editor.indent_inner(count, config, runtime, false))
    }

    /// Remove up to `count` of the buffer's indent levels of leading whitespace from every
    /// line touched by the selection. Blank lines and lines with no
    /// leading whitespace are skipped.
    pub fn unindent(&mut self, count: u16, config: &EditorConfig, runtime: &GlobalRuntime) -> bool {
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            editor.unindent(count, config, runtime);
        };
        self.as_step(again, |editor| editor.indent_inner(count, config, runtime, true))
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

    /// A blank line on the `open` side of each cursor's line, one per range, the selection kept.
    fn add_blank_lines(&mut self, runtime: &GlobalRuntime, open: Open) {
        let edit = {
            let buffer_guard = self.document.buffer.read();
            let slice = buffer_guard.rope.slice(..);
            let selection = self.document.selection();
            let line_ending = Tendril::from(buffer_guard.line_ending.as_str());
            let txn = Transaction::change_by_selection(&buffer_guard.rope, selection, |range| {
                let line = range.cursor_line(slice);
                // After the line's own ending, which the cursor can be on.
                let at = slice.line_to_char(match open {
                    Open::Below => line + 1,
                    Open::Above => line,
                });
                (at, at, Some(line_ending.clone()))
            });
            // A cursor at the end of the text is where a line below it goes, and would follow it.
            let end = slice.len_chars();
            let mut kept = selection.clone().map_no_normalize(txn.changes());
            let last = selection.len() - 1;
            if open == Open::Below && selection.ranges()[last] == Range::point(end) {
                let end = txn.changes().map_pos(end, Assoc::Before);
                kept = kept.replace(last, Range::point(end));
            }
            PreparedEdit::new(txn.with_selection(kept), buffer_guard.history.mutation_epoch())
        };
        let _ = self.apply_prepared_edit(&edit, runtime);
    }
}

#[cfg(test)]
mod tests;
