//! What a view puts into a document's text that takes room on screen: inline text between
//! characters, and virtual lines between document lines.
//!
//! Every measurement of where a character sits, render's and every movement's, walks the same
//! [`ViewLayout`], so a movement lands where the screen says it will.
//!
//! A [`LayoutContext`] carries no selection, theme, mode or viewport, so a layout changes only
//! when stored state does. Layout that should follow the cursor has to be written to the view's
//! extensions first. Styles are named with [`ThemedStyle`] and resolved only when drawn.

use parking_lot::RwLock;
use ropey::RopeSlice;
use unicode_segmentation::UnicodeSegmentation;

use crate::Tendril;
use crate::buffer::BufferId;
use crate::extensions::Extensions;
use crate::graphemes::Grapheme;
use crate::graphemes::ensure_grapheme_boundary_prev;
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
pub trait LayoutProvider: Send + Sync {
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
}

/// One virtual (non-document) display line.
pub struct VirtualLine {
    pub spans: Vec<(String, ThemedStyle)>,
}

#[derive(Default)]
pub struct LayoutSink {
    inline: Vec<InlineAnnotation>,
    virtual_lines: Vec<(usize, Vec<VirtualLine>)>,
}

impl LayoutSink {
    /// Text drawn before the character at `char_idx`, pushing the rest of the line along.
    pub fn inline_text(&mut self, char_idx: usize, text: impl Into<Tendril>, style: ThemedStyle) {
        self.inline.push(InlineAnnotation { char_idx, text: text.into(), style: Some(style) });
    }

    /// Rows drawn after `anchor_doc_line`, below any emitted there before them.
    pub fn virtual_lines(&mut self, anchor_doc_line: usize, lines: Vec<VirtualLine>) {
        self.virtual_lines.push((anchor_doc_line, lines));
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
    /// Sorted by `char_idx`; annotations sharing one keep the order they were emitted in.
    inline: Vec<InlineAnnotation>,
    /// Sorted by anchor line, one block per line.
    virt: Vec<VirtBlock>,
}

/// Virtual lines drawn after `anchor_doc_line`, reserved at `anchor_end_char`: the char just past
/// that line's line ending, which is where the formatter ends the line's final visual row. A
/// soft-wrap point inside the line comes before it and so never reserves the rows.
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
        let mut inline = sink.inline;
        // The formatter only stops at grapheme boundaries, and a position it never stops at
        // would hold back every annotation after it.
        inline.retain(|annotation| annotation.char_idx <= doc.len_chars());
        for annotation in &mut inline {
            annotation.char_idx = ensure_grapheme_boundary_prev(doc, annotation.char_idx);
        }
        inline.sort_by_key(|annotation| annotation.char_idx);

        let mut blocks = sink.virtual_lines;
        blocks.retain(|(anchor, _)| *anchor < doc.len_lines());
        blocks.sort_by_key(|(anchor, _)| *anchor);
        let mut virt: Vec<VirtBlock> = Vec::with_capacity(blocks.len());
        for (anchor, lines) in blocks {
            match virt.last_mut() {
                Some(block) if block.anchor_doc_line == anchor => block.lines.extend(lines),
                _ => virt.push(VirtBlock {
                    anchor_doc_line: anchor,
                    anchor_end_char: doc.line_to_char(anchor + 1),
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

    /// Draws the virtual lines anchored at `pos`'s document line into the rows below its final
    /// visual row.
    pub(super) fn draw_virtual_lines(
        &self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        theme: &Theme,
    ) {
        let Ok(idx) = self.virt.binary_search_by_key(&pos.doc_line, |block| block.anchor_doc_line)
        else {
            return;
        };
        let tab_width = renderer.indent_width;
        let base_row = pos.visual_line as usize + 1;
        for (i, line) in self.virt[idx].lines.iter().enumerate() {
            let row = (base_row + i) as u16;
            let mut col = 0u16;
            for (text, style) in &line.spans {
                let style = style.resolve(theme);
                for g in text.graphemes(true) {
                    let grapheme = Grapheme::new(g.into(), col as usize, tab_width);
                    let width = grapheme.width() as u16;
                    renderer.draw_decoration_grapheme(grapheme, style, row, col);
                    col = col.saturating_add(width);
                }
            }
        }
    }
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
        doc_line: usize,
    ) -> Position {
        let mut rows = 0;
        while let Some(block) = self.blocks.get(self.next) {
            // The last line and the empty line after a trailing newline share an end char.
            if block.anchor_doc_line > doc_line || block.anchor_end_char > line_end_char_idx {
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
    use ratatui::style::Style;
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

    const PLAIN: ThemedStyle = ThemedStyle::new("ui.virtual", Style::new());

    /// A layout of `(anchor_doc_line, row_count)` blocks.
    fn with_blocks(doc: RopeSlice, blocks: &[(usize, usize)], soft_wrap: bool) -> ViewLayout {
        let mut sink = LayoutSink::default();
        for &(anchor, rows) in blocks {
            let lines = (0..rows).map(|_| VirtualLine { spans: vec![] }).collect();
            sink.virtual_lines(anchor, lines);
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
    fn blocks_at_one_anchor_stack_in_the_order_they_were_emitted() {
        let rope = Rope::from_str("a\nb\n");
        let doc = rope.slice(..);
        let line = |text: &str| VirtualLine { spans: vec![(text.into(), PLAIN)] };
        let mut sink = LayoutSink::default();
        sink.virtual_lines(0, vec![line("first")]);
        sink.virtual_lines(0, vec![line("second"), line("third")]);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1 + 3);
        let drawn: Vec<&str> =
            layout.virt[0].lines.iter().map(|line| line.spans[0].0.as_str()).collect();
        assert_eq!(drawn, ["first", "second", "third"]);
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
