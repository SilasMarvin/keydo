//! What a view puts into a document's text that takes room on screen: inline text between
//! characters, and virtual lines between document lines.
//!
//! Every measurement of where a character sits, render's and every movement's, walks the same
//! [`ViewLayout`], so a movement lands where the screen says it will.
//!
//! A [`LayoutContext`] carries the primary cursor, but not the rest of the selection, the theme,
//! the mode or the viewport, so a layout changes only when stored state or the cursor does. A
//! movement is measured against the layout from before it moves; a line that follows the cursor
//! moves under its new line on the next frame. Styles are named with [`ThemedStyle`] and resolved
//! only when drawn.

use parking_lot::RwLock;
use ropey::RopeSlice;
use unicode_segmentation::UnicodeSegmentation;

use crate::Tendril;
use crate::buffer::BufferId;
use crate::config::EditorConfig;
use crate::extensions::Extensions;
use crate::graphemes::Grapheme;
use crate::graphemes::ensure_grapheme_boundary_prev;
use crate::line_ending::LineEnding;
use crate::mark::store::MarkStore;
use crate::position::Position;
use crate::syntax::Language;
use crate::syntax::Syntax;
use crate::theme::Theme;
use crate::theme::ThemedStyle;
use crate::tui::widget::document::LinePos;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::InlineAnnotation;
use crate::tui::widget::document::text_annotation::LineAnnotation;
use crate::tui::widget::document::text_annotation::TextAnnotations;
use crate::tui::widget::document::text_renderer::TextRenderer;

/// A plugin-registered source of inline text and virtual lines.
///
/// It runs on every frame and again for every movement that has to know where a character sits,
/// so it has to be cheap and to answer the same way for the same state.
pub trait LayoutProvider: Send + Sync {
    /// A cheap early-out, so a provider with nothing to add costs one call.
    fn enabled(&self, _cx: &LayoutContext) -> bool {
        true
    }

    fn layout(&self, cx: &LayoutContext, sink: &mut LayoutSink);
}

/// What a layout may depend on.
pub struct LayoutContext<'a> {
    pub buffer_id: BufferId,
    pub text: RopeSlice<'a>,
    pub language: Option<&'a Language>,
    /// Queried in **byte** offsets; convert from char coords via the rope.
    pub syntax: Option<&'a Syntax>,
    pub marks: &'a MarkStore,
    pub buffer_ext: &'a Extensions,
    pub view_ext: &'a Extensions,
    /// The primary cursor's char index.
    pub cursor: usize,
    /// How the host lays the text out: the width it has (the view's less its gutter, as the last
    /// frame drew it), the tab width, and the soft-wrap settings. What a provider that lays out
    /// text of its own has to match.
    pub format: &'a TextFormat,
    pub config: &'a EditorConfig,
}

/// One virtual (non-document) display line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualLine {
    pub spans: Vec<(Tendril, ThemedStyle)>,
    pub align: RowAlign,
}

/// Where a virtual line's columns start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAlign {
    /// With the document's columns, so the row scrolls sideways with the text. What a row
    /// standing in for text wants: a deleted line lines up with the line above it.
    Text,
    /// With the view's left edge, wherever the text is scrolled to. What a row about the text
    /// wants, such as a message under the line it belongs to.
    View,
}

impl VirtualLine {
    /// A row whose columns are the document's.
    pub fn text_aligned(spans: Vec<(Tendril, ThemedStyle)>) -> Self {
        Self { spans, align: RowAlign::Text }
    }

    /// A row that stays at the view's left edge however far the text is scrolled.
    pub fn view_aligned(spans: Vec<(Tendril, ThemedStyle)>) -> Self {
        Self { spans, align: RowAlign::View }
    }
}

#[derive(Default)]
pub struct LayoutSink {
    inline: Vec<InlineAnnotation>,
    virtual_lines: Vec<(usize, i32, Vec<VirtualLine>)>,
}

impl LayoutSink {
    /// Text drawn before the character at `char_idx`, pushing the rest of the line along.
    pub fn inline_text(&mut self, char_idx: usize, text: impl Into<Tendril>, style: ThemedStyle) {
        self.inline.push(InlineAnnotation { char_idx, text: text.into(), style: Some(style) });
    }

    /// What a provider has put in so far: the rows anchored at each line, with the priority they
    /// were given. For a provider's own tests.
    pub fn emitted_virtual_lines(&self) -> impl Iterator<Item = (usize, i32, &[VirtualLine])> {
        self.virtual_lines.iter().map(|(anchor, priority, lines)| (*anchor, *priority, &lines[..]))
    }

    /// The inline text put in so far, in the order it was emitted. For a provider's own tests.
    pub fn emitted_inline_text(&self) -> impl Iterator<Item = (usize, &str)> {
        self.inline.iter().map(|annotation| (annotation.char_idx, annotation.text.as_str()))
    }

    /// Rows drawn after `anchor_doc_line`. Blocks at one line stack by `priority`, lowest nearest
    /// the line, and blocks of one priority in the order they were emitted.
    pub fn virtual_lines(
        &mut self,
        anchor_doc_line: usize,
        lines: Vec<VirtualLine>,
        priority: i32,
    ) {
        self.virtual_lines.push((anchor_doc_line, priority, lines));
    }
}

#[derive(Default)]
pub struct GlobalLayoutRegistry {
    providers: RwLock<Vec<Box<dyn LayoutProvider>>>,
}

impl GlobalLayoutRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, provider: Box<dyn LayoutProvider>) {
        self.providers.write().push(provider);
    }

    fn collect(&self, cx: &LayoutContext, sink: &mut LayoutSink) {
        for provider in self.providers.read().iter() {
            if provider.enabled(cx) {
                provider.layout(cx, sink);
            }
        }
    }
}

/// Where every character of a buffer sits in one view: the text format, plus everything the
/// layout providers put into the text.
pub struct ViewLayout {
    format: TextFormat,
    /// Sorted by `char_idx`, then by where they were anchored, then by emission order.
    inline: Vec<InlineAnnotation>,
    /// Sorted by anchor line, one block per line.
    virt: Vec<VirtBlock>,
}

/// Virtual lines drawn after `anchor_doc_line`, reserved at `anchor_end_char`: the char just past
/// that line's line ending, which is where the formatter ends the line's final visual row. A
/// soft-wrap point inside the line comes before it and so never reserves the rows. The last line
/// has no line ending, so its block is never reserved, only drawn after the last row.
struct VirtBlock {
    anchor_doc_line: usize,
    anchor_end_char: usize,
    lines: Vec<VirtualLine>,
}

impl ViewLayout {
    pub(super) fn collect(
        registry: &GlobalLayoutRegistry,
        cx: &LayoutContext,
        format: TextFormat,
    ) -> Self {
        let mut sink = LayoutSink::default();
        registry.collect(cx, &mut sink);
        Self::lower(sink, cx.text, format)
    }

    fn lower(sink: LayoutSink, doc: RopeSlice, format: TextFormat) -> Self {
        let mut inline: Vec<(usize, InlineAnnotation)> = sink
            .inline
            .into_iter()
            .filter(|annotation| annotation.char_idx <= doc.len_chars())
            .map(|mut annotation| {
                let emitted_at = annotation.char_idx;
                // The formatter only stops at grapheme boundaries, and a position it never stops
                // at would hold back every annotation after it.
                annotation.char_idx = ensure_grapheme_boundary_prev(doc, emitted_at);
                // A line ending would end the row without ending the document line.
                if annotation.text.graphemes(true).any(is_line_ending) {
                    annotation.text = annotation
                        .text
                        .graphemes(true)
                        .map(|g| if is_line_ending(g) { " " } else { g })
                        .collect::<String>()
                        .into();
                }
                (emitted_at, annotation)
            })
            .collect();
        inline.sort_by_key(|(emitted_at, annotation)| (annotation.char_idx, *emitted_at));
        let inline = inline.into_iter().map(|(_, annotation)| annotation).collect();

        let mut blocks = sink.virtual_lines;
        blocks.retain(|(anchor, ..)| *anchor < doc.len_lines());
        // A stable sort leaves blocks of one priority in the order they were emitted.
        blocks.sort_by_key(|(anchor, priority, _)| (*anchor, *priority));
        let mut virt: Vec<VirtBlock> = Vec::with_capacity(blocks.len());
        for (anchor, _, lines) in blocks {
            match virt.last_mut() {
                Some(block) if block.anchor_doc_line == anchor => block.lines.extend(lines),
                _ => virt.push(VirtBlock {
                    anchor_doc_line: anchor,
                    anchor_end_char: if anchor + 1 < doc.len_lines() {
                        doc.line_to_char(anchor + 1)
                    } else {
                        usize::MAX
                    },
                    lines,
                }),
            }
        }

        Self { format, inline, virt }
    }

    pub fn format(&self) -> &TextFormat {
        &self.format
    }

    /// A fresh walker over this layout for the formatter. Each walk resets it, so one can serve
    /// several walks in turn, but two walks must not interleave on it.
    pub fn annotations(&self) -> TextAnnotations<'_> {
        let mut annotations = TextAnnotations::new();
        annotations.add_inline_annotations(&self.inline);
        annotations
            .add_line_annotation(Box::new(VirtLineReservation { blocks: &self.virt, next: 0 }));
        annotations
    }

    /// How many virtual lines are drawn after `doc_line`.
    pub(super) fn virtual_rows_after(&self, doc_line: usize) -> usize {
        self.block_at(doc_line).map_or(0, |block| block.lines.len())
    }

    fn block_at(&self, doc_line: usize) -> Option<&VirtBlock> {
        let idx = self.virt.binary_search_by_key(&doc_line, |block| block.anchor_doc_line).ok()?;
        Some(&self.virt[idx])
    }

    /// Draws the virtual lines anchored at `pos`'s document line into the rows below its final
    /// visual row, skipping the ones outside the viewport.
    pub(super) fn draw_virtual_lines(
        &self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        theme: &Theme,
    ) {
        let Some(block) = self.block_at(pos.doc_line) else {
            return;
        };
        let tab_width = renderer.indent_width;
        let base_row = pos.visual_line + 1;
        let first = renderer.offset.row.saturating_sub(base_row);
        let end =
            (renderer.offset.row + renderer.viewport.height as usize).saturating_sub(base_row);
        for (i, line) in block.lines.iter().enumerate().take(end).skip(first) {
            let row = base_row + i;
            let mut col = match line.align {
                RowAlign::Text => 0,
                RowAlign::View => renderer.offset.col,
            };
            for (text, style) in &line.spans {
                let style = style.resolve(theme);
                for g in text.graphemes(true) {
                    let grapheme = Grapheme::new(g.into(), col, tab_width);
                    let width = grapheme.width();
                    renderer.draw_decoration_grapheme(grapheme, style, Position::new(row, col));
                    col += width;
                }
            }
        }
    }
}

fn is_line_ending(grapheme: &str) -> bool {
    LineEnding::from_str(grapheme).is_some()
}

/// Reserves each block's rows once, at the end of its anchor line's final visual row.
struct VirtLineReservation<'a> {
    blocks: &'a [VirtBlock],
    next: usize,
}

impl LineAnnotation for VirtLineReservation<'_> {
    fn reset_pos(&mut self, char_idx: usize) -> usize {
        // A walk starts at a line start. A block ending there belongs to the line before it,
        // whose rows the walk is already past.
        self.next = self.blocks.partition_point(|block| block.anchor_end_char <= char_idx);
        self.blocks.get(self.next).map_or(usize::MAX, |block| block.anchor_end_char)
    }

    fn insert_virtual_lines(
        &mut self,
        line_end_char_idx: usize,
        _line_end_visual_pos: Position,
        _doc_line: usize,
    ) -> Position {
        let mut rows = 0;
        while let Some(block) = self.blocks.get(self.next) {
            if block.anchor_end_char > line_end_char_idx {
                break;
            }
            rows += block.lines.len();
            self.next += 1;
        }
        Position::new(rows, 0)
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;
    use crate::position::visual_offset_from_block;

    fn text_format(soft_wrap: bool) -> TextFormat {
        TextFormat {
            soft_wrap,
            tab_width: 2,
            max_wrap: 3,
            max_indent_retain: 4,
            wrap_indicator: ".".into(),
            viewport_width: 17,
            soft_wrap_at_text_width: false,
        }
    }

    const PLAIN: ThemedStyle = ThemedStyle::new("ui.virtual");

    /// A layout of `(anchor_doc_line, row_count)` blocks.
    fn with_blocks(doc: RopeSlice, blocks: &[(usize, usize)], soft_wrap: bool) -> ViewLayout {
        let mut sink = LayoutSink::default();
        for &(anchor, rows) in blocks {
            let lines = (0..rows).map(|_| VirtualLine::text_aligned(vec![])).collect();
            sink.virtual_lines(anchor, lines, 0);
        }
        ViewLayout::lower(sink, doc, text_format(soft_wrap))
    }

    /// Row of `pos` in a walk that starts at the line holding `from`.
    fn row_from(doc: RopeSlice, from: usize, pos: usize, layout: &ViewLayout) -> usize {
        visual_offset_from_block(doc, from, pos, layout.format(), &layout.annotations()).0.row
    }

    #[test]
    fn reserved_rows_push_the_following_lines_down() {
        let rope = Rope::from_str("line0\nline1\nline2\n");
        let doc = rope.slice(..);

        let layout = with_blocks(doc, &[(1, 3)], false);

        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1, "the anchor line stays");
        assert_eq!(row_from(doc, 0, doc.line_to_char(2), &layout), 2 + 3);
    }

    #[test]
    fn a_walk_starting_after_a_block_does_not_count_it_again() {
        let rope = Rope::from_str("line0\nline1\nline2\nline3\n");
        let doc = rope.slice(..);

        let layout = with_blocks(doc, &[(1, 2)], false);

        // The block after line 1 ends where line 2 starts. A walk from line 2 is past it.
        let line2 = doc.line_to_char(2);
        assert_eq!(row_from(doc, line2, doc.line_to_char(3), &layout), 1);
    }

    #[test]
    fn a_wrapped_anchor_line_reserves_once_not_per_row() {
        let long = "aaaa bbbb cccc dddd eeee ffff gggg";
        let rope = Rope::from_str(&format!("{long}\nafter\n"));
        let doc = rope.slice(..);
        let plain = with_blocks(doc, &[], true);
        let wrapped_rows = row_from(doc, 0, doc.line_to_char(1), &plain);
        assert!(wrapped_rows >= 2, "the anchor line has to wrap for this to test anything");

        let layout = with_blocks(doc, &[(0, 2)], true);

        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), wrapped_rows + 2);
    }

    #[test]
    fn a_block_after_the_last_line_is_not_reserved_before_it() {
        // Line 1 is the empty line after the trailing newline; it shares its end char with
        // line 0.
        let rope = Rope::from_str("line0\n");
        let doc = rope.slice(..);

        let layout = with_blocks(doc, &[(1, 2)], false);

        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1);
    }

    #[test]
    fn a_last_line_without_a_line_ending_never_reserves_its_block() {
        // Exactly the view's width, so the end-of-text position wraps onto a row of its own.
        let rope = Rope::from_str(&"a".repeat(17));
        let doc = rope.slice(..);

        let layout = with_blocks(doc, &[(0, 2)], true);

        assert_eq!(row_from(doc, 0, doc.len_chars(), &layout), 1, "drawn after, never reserved");
    }

    #[test]
    fn blocks_at_one_anchor_stack_in_the_order_they_were_emitted() {
        let rope = Rope::from_str("a\nb\n");
        let doc = rope.slice(..);
        let line = |text: &str| VirtualLine::text_aligned(vec![(text.into(), PLAIN)]);
        let mut sink = LayoutSink::default();
        sink.virtual_lines(0, vec![line("first")], 0);
        sink.virtual_lines(0, vec![line("second"), line("third")], 0);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1 + 3);
        let drawn: Vec<&str> =
            layout.virt[0].lines.iter().map(|line| line.spans[0].0.as_str()).collect();
        assert_eq!(drawn, ["first", "second", "third"]);
    }

    #[test]
    fn blocks_at_one_anchor_stack_by_priority_before_emission_order() {
        let rope = Rope::from_str("a\nb\n");
        let doc = rope.slice(..);
        let line = |text: &str| VirtualLine::text_aligned(vec![(text.into(), PLAIN)]);
        let mut sink = LayoutSink::default();
        sink.virtual_lines(0, vec![line("late")], 10);
        sink.virtual_lines(0, vec![line("early")], -1);
        sink.virtual_lines(0, vec![line("also late")], 10);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        let drawn: Vec<&str> =
            layout.virt[0].lines.iter().map(|line| line.spans[0].0.as_str()).collect();
        assert_eq!(drawn, ["early", "late", "also late"]);
    }

    #[test]
    fn inline_text_takes_room_in_the_line() {
        let rope = Rope::from_str("let a = run();\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.inline_text(5, ": u32", PLAIN);
        let layout = ViewLayout::lower(sink, doc, text_format(false));

        let col = visual_offset_from_block(doc, 0, 8, layout.format(), &layout.annotations()).0.col;

        assert_eq!(col, 8 + ": u32".len());
    }

    #[test]
    fn inline_text_sharing_an_offset_keeps_its_emitted_order() {
        let rope = Rope::from_str("ab\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.inline_text(1, "x", PLAIN);
        sink.inline_text(0, "y", PLAIN);
        sink.inline_text(1, "z", PLAIN);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        let texts: Vec<&str> = layout.inline.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(texts, ["y", "x", "z"]);
    }

    #[test]
    fn inline_text_moved_to_a_grapheme_start_follows_what_was_already_there() {
        // Char 3 sits between the `\r` and the `\n`, and moves back to char 2.
        let rope = Rope::from_str("ab\r\ncd\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.inline_text(3, "x", PLAIN);
        sink.inline_text(2, "y", PLAIN);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        let texts: Vec<&str> = layout.inline.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(texts, ["y", "x"]);
    }

    #[test]
    fn line_endings_in_inline_text_are_drawn_as_spaces() {
        let rope = Rope::from_str("abc\ndef\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.inline_text(3, "x\ny\r\nz", PLAIN);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        assert_eq!(layout.inline[0].text.as_str(), "x y z");
        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1, "the line stays one row");
    }

    #[test]
    fn inline_text_inside_a_grapheme_is_drawn_before_it() {
        // Char 3 sits between the `\r` and the `\n`.
        let rope = Rope::from_str("ab\r\ncdef\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.inline_text(3, "X", PLAIN);
        sink.inline_text(6, "YY", PLAIN);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        let col = |pos| {
            visual_offset_from_block(doc, 0, pos, layout.format(), &layout.annotations()).0.col
        };
        assert_eq!(col(2), 1 + 2, "`X` is drawn before the line ending");
        assert_eq!(col(7), 2 + 3, "and the text after it is still laid out");
    }

    #[test]
    fn inline_text_past_the_end_is_dropped() {
        let rope = Rope::from_str("ab\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.inline_text(100, "X", PLAIN);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        assert!(layout.inline.is_empty());
    }
}
