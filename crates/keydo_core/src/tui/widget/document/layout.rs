//! What a view puts into a document's text that takes room on screen: inline text between
//! characters, and virtual lines between document lines.
//!
//! [`LayoutProvider`]s are registered once, like decoration providers, but they are called
//! whenever a view is laid out: by render, by the cursor, and by every movement that measures the
//! screen. All of them build the same [`ViewLayout`] through [`Document::layout`], which is what
//! keeps a movement's idea of where a character sits equal to where it is drawn.
//!
//! A [`LayoutContext`] carries no selection, theme, mode or viewport. A layout is therefore a
//! function of the text, stored state and width alone: moving the cursor cannot change it, and
//! every caller gets the same one. Styles are named with [`ThemedStyle`] and resolved only when
//! drawn.
//!
//! [`Document::layout`]: super::Document::layout

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use parking_lot::RwLock;
use ratatui::style::Style;
use ropey::RopeSlice;
use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::BufferId;
use crate::extensions::Extensions;
use crate::graphemes::Grapheme;
use crate::mark::store::MarkStore;
use crate::position::Position;
use crate::syntax::Language;
use crate::syntax::Syntax;
use crate::theme::Theme;
use crate::tui::widget::document::LinePos;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::InlineAnnotation;
use crate::tui::widget::document::text_annotation::LineAnnotation;
use crate::tui::widget::document::text_annotation::TextAnnotations;
use crate::tui::widget::document::text_renderer::TextRenderer;

/// A style named by a theme scope, resolved when it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemedStyle {
    pub scope: &'static str,
    /// What the style is when the theme is silent, and what the theme's style patches.
    pub fallback: Style,
}

impl ThemedStyle {
    pub const fn new(scope: &'static str, fallback: Style) -> Self {
        Self { scope, fallback }
    }

    /// The theme's style for `scope`, falling back through the scope's dotted parents, patched
    /// over `fallback`.
    pub fn resolve(&self, theme: &Theme) -> Style {
        theme.try_get(self.scope).map_or(self.fallback, |style| self.fallback.patch(style))
    }
}

/// A plugin-registered source of inline text and virtual lines.
pub trait LayoutProvider: Send + Sync {
    /// Cheap early-out; skip [`layout`](Self::layout) entirely when it returns false.
    fn enabled(&self, _cx: &LayoutContext) -> bool {
        true
    }

    fn layout(&self, cx: &LayoutContext, sink: &mut LayoutSink);
}

/// What a layout may depend on. Everything here is stored state: nothing that changes when the
/// cursor moves or the view scrolls.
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

/// Text drawn inside a line, before the character at `char_idx`, pushing the rest of the line
/// along.
pub struct InlineText {
    pub char_idx: usize,
    pub text: String,
    pub style: ThemedStyle,
}

/// One virtual (non-document) display line.
pub struct VirtualLine {
    pub spans: Vec<(String, ThemedStyle)>,
}

struct VirtualLines {
    anchor_doc_line: usize,
    lines: Vec<VirtualLine>,
    priority: i32,
}

#[derive(Default)]
pub struct LayoutSink {
    inline: Vec<InlineText>,
    virtual_lines: Vec<VirtualLines>,
}

impl LayoutSink {
    /// Text drawn before the character at `char_idx`.
    pub fn inline_text(&mut self, char_idx: usize, text: impl Into<String>, style: ThemedStyle) {
        self.inline.push(InlineText { char_idx, text: text.into(), style });
    }

    /// Rows drawn after `anchor_doc_line`. Where several providers anchor at one line, the
    /// highest `priority` is drawn and the rest are dropped.
    pub fn virtual_lines(
        &mut self,
        anchor_doc_line: usize,
        lines: Vec<VirtualLine>,
        priority: i32,
    ) {
        self.virtual_lines.push(VirtualLines { anchor_doc_line, lines, priority });
    }
}

/// Append-only registry of layout providers, threaded as an `Arc` like
/// [`GlobalDecorationRegistry`](super::decoration::GlobalDecorationRegistry).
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
/// layout providers put into the text. Built by [`Document::layout`] and nowhere else.
///
/// [`Document::layout`]: super::Document::layout
pub struct ViewLayout {
    format: TextFormat,
    /// Sorted by `char_idx`; annotations sharing one keep the order they were emitted in.
    inline: Vec<InlineAnnotation>,
    /// Sorted by anchor line, at most one block per line.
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
        let mut inline: Vec<InlineAnnotation> = sink
            .inline
            .into_iter()
            .map(|text| InlineAnnotation::new(text.char_idx, text.text).with_style(text.style))
            .collect();
        inline.sort_by_key(|annotation| annotation.char_idx);

        let len_lines = doc.len_lines();
        let mut best: HashMap<usize, (i32, Vec<VirtualLine>)> = HashMap::new();
        for block in sink.virtual_lines {
            if block.anchor_doc_line >= len_lines {
                continue;
            }
            match best.entry(block.anchor_doc_line) {
                Entry::Occupied(mut held) if block.priority > held.get().0 => {
                    held.insert((block.priority, block.lines));
                }
                Entry::Occupied(_) => {}
                Entry::Vacant(slot) => {
                    slot.insert((block.priority, block.lines));
                }
            }
        }
        let mut virt: Vec<VirtBlock> = best
            .into_iter()
            .map(|(anchor, (_, lines))| VirtBlock {
                anchor_doc_line: anchor,
                anchor_end_char: doc.line_to_char((anchor + 1).min(len_lines)),
                lines,
            })
            .collect();
        virt.sort_by_key(|block| block.anchor_doc_line);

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
    /// visual row: the rows [`VirtLineReservation`] reserved for them.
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
    use ratatui::style::Color;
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
            wrap_indicator_style: None,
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
    fn the_highest_priority_block_at_an_anchor_wins() {
        let rope = Rope::from_str("a\nb\n");
        let doc = rope.slice(..);
        let mut sink = LayoutSink::default();
        sink.virtual_lines(0, vec![VirtualLine { spans: vec![] }], 5);
        sink.virtual_lines(0, (0..3).map(|_| VirtualLine { spans: vec![] }).collect(), 1);

        let layout = ViewLayout::lower(sink, doc, text_format(false));

        assert_eq!(row_from(doc, 0, doc.line_to_char(1), &layout), 1 + 1);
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
    fn a_themed_style_patches_the_theme_over_its_fallback() {
        let mut theme = Theme::default();
        theme.set("diff.minus".into(), Style::new().fg(Color::Red));
        let fallback = Style::new().fg(Color::Gray).bg(Color::Black);

        let themed = ThemedStyle::new("diff.minus", fallback).resolve(&theme);
        let silent = ThemedStyle::new("diff.plus", fallback).resolve(&theme);

        assert_eq!(themed, Style::new().fg(Color::Red).bg(Color::Black));
        assert_eq!(silent, fallback);
    }
}
