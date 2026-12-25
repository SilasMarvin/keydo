//! What a view puts into a document's text that takes room on screen: inline text between
//! characters, and virtual lines between document lines.
//!
//! Every measurement of where a character sits, render's and every movement's, walks the same
//! [`ViewLayout`], so a movement lands where the screen says it will.
//!
//! A [`DocumentView`] carries the primary cursor, but not the rest of the selection, the mode or
//! the viewport, so a layout changes only when stored state or the cursor does. A
//! movement is measured against the layout from before it moves; a line that follows the cursor
//! moves under its new line on the next frame. Styles are named by [`StyleKey`] and resolved
//! only when drawn.

use ropey::RopeSlice;
use unicode_segmentation::UnicodeSegmentation;

use crate::Tendril;
use crate::context::Ctx;
use crate::context::Global;
use crate::graphemes::Grapheme;
use crate::graphemes::ensure_grapheme_boundary_prev;
use crate::line_ending;
use crate::position::Position;
use crate::provider::Providers;
use crate::theme::StyleKey;
use crate::theme::Theme;
use crate::tui::widget::document::LinePos;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::provider::DocumentView;
use crate::tui::widget::document::text_annotation::InlineAnnotation;
use crate::tui::widget::document::text_annotation::LineAnnotation;
use crate::tui::widget::document::text_annotation::TextAnnotations;
use crate::tui::widget::document::text_renderer::TextRenderer;

/// A plugin-registered source of inline text and virtual lines.
///
/// It runs each time the document is laid out: after every handler, in every frame, and for
/// every movement that has to know where a character sits. So it has to be cheap and to answer
/// the same way for the same `doc`, `format` and config. See [`provider`](super::provider) for
/// what it must not do.
pub trait LayoutProvider: Send + Sync {
    /// A cheap early-out, so a provider with nothing to add costs one call.
    fn enabled(&self, _ctx: Ctx<'_, Global>, _doc: DocumentView<'_>) -> bool {
        true
    }

    /// `format` is how the host lays the text out: the width it has (the view's less its
    /// gutter), the tab width and the soft-wrap settings, which text laid out by the provider
    /// has to match.
    fn layout(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        format: &TextFormat,
        sink: &mut LayoutSink,
    );
}

/// One virtual (non-document) display line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualLine {
    pub spans: Vec<(Tendril, StyleKey)>,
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
    pub fn text_aligned(spans: Vec<(Tendril, StyleKey)>) -> Self {
        Self { spans, align: RowAlign::Text }
    }

    /// A row that stays at the view's left edge however far the text is scrolled.
    pub fn view_aligned(spans: Vec<(Tendril, StyleKey)>) -> Self {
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
    pub fn inline_text(&mut self, char_idx: usize, text: impl Into<Tendril>, style: StyleKey) {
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

impl Providers<dyn LayoutProvider> {
    fn collect(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        format: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        for provider in self.iter() {
            if provider.enabled(ctx, doc) {
                provider.layout(ctx, doc, format, sink);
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
        registry: &Providers<dyn LayoutProvider>,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        format: TextFormat,
    ) -> Self {
        let mut sink = LayoutSink::default();
        registry.collect(ctx, doc, &format, &mut sink);
        Self::lower(sink, doc.text, format)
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
                if annotation.text.graphemes(true).any(line_ending::str_is_line_ending) {
                    annotation.text = annotation
                        .text
                        .graphemes(true)
                        .map(|g| if line_ending::str_is_line_ending(g) { " " } else { g })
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
        let tab_width = renderer.tab_width;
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
                let style = theme.get(*style);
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
mod tests;
