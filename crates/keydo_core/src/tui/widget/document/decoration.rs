//! The decoration seam: a pull-provider registry plugins use to contribute to the
//! text render.
//!
//! A provider is registered once (mirroring [`GlobalGutterRegistry`]) and called
//! synchronously during render. It reads state from per-scope [`Extensions`] bags and
//! emits declarative items into a [`DecorationSink`]. The host lowers those items into
//! the concrete render primitives (virtual-line reservations, background fills). Plugins
//! never see `TextAnnotations`/`LineAnnotation` — all positions are **buffer
//! coordinates** (doc line / char index), the stable contract that lets the layout engine
//! change underneath them.
//!
//! Providers only add; none reads another's output. Overlaps resolve by `priority` at
//! lowering (per-kind — see the render module).
//!
//! [`GlobalGutterRegistry`]: super::gutter::GlobalGutterRegistry

use std::collections::HashMap;
use std::ops::Range;

use parking_lot::RwLock;
use ratatui::style::Style;
use ropey::RopeSlice;
use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::BufferId;
use crate::config::EditorConfig;
use crate::extensions::Extensions;
use crate::graphemes::Grapheme;
use crate::mark::store::MarkStore;
use crate::mode::ModeId;
use crate::position::Position;
use crate::selection::Selection;
use crate::syntax::Language;
use crate::syntax::Syntax;
use crate::theme::Theme;
use crate::tui::widget::document::LinePos;
use crate::tui::widget::document::text_annotation::InlineAnnotation;
use crate::tui::widget::document::text_annotation::LineAnnotation;
use crate::tui::widget::document::text_renderer::TextRenderer;

/// A plugin-registered contributor to the text render. Called synchronously each frame.
pub trait DecorationProvider: Send + Sync {
    /// Cheap early-out; skip [`decorate`](Self::decorate) entirely when it returns false.
    fn enabled(&self, _cx: &DecorationContext) -> bool {
        true
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink);
}

/// Read-only editor state borrowed for one frame. Scoped to the one (buffer, view) being
/// rendered. Providers resolve theme keys themselves, so the sink receives concrete styles.
pub struct DecorationContext<'a> {
    pub buffer_id: BufferId,
    pub text: RopeSlice<'a>,
    /// Resolved language, if any — the cheap gate ("only decorate Rust").
    pub language: Option<&'a Language>,
    /// Parsed syntax tree, if available, for syntax-aware decorations. `None` when the
    /// language has no parser or parsing failed. Its node queries are in **byte** offsets
    /// (tree-sitter native); convert from char coords via the rope.
    pub syntax: Option<&'a Syntax>,
    /// Full selection — every cursor/range (`iter()`, `primary_index()`).
    pub selection: &'a Selection,
    /// Document lines in the viewport, `first..last` (half-open). A scoping hint for cheap
    /// per-line work; the draw clips off-screen output, so it need not be exact.
    pub visible_doc_lines: Range<usize>,
    pub mode: ModeId,
    /// Per-view (Document) bag — e.g. a per-view toggle.
    pub view_ext: &'a Extensions,
    /// Per-buffer (Buffer) bag — e.g. cached diff hunks.
    pub buffer_ext: &'a Extensions,
    /// Marks for this buffer. A provider reads its own namespace and joins its own payloads.
    pub marks: &'a MarkStore,
    pub theme: &'a Theme,
    pub config: &'a EditorConfig,
}

/// A full-width background highlight over one document line.
pub struct LineHighlight {
    pub doc_line: usize,
    pub style: Style,
    pub priority: i32,
}

/// An inline style patched over one char range (e.g. a diagnostic squiggle).
pub struct RangeHighlight {
    /// Half-open char range in the document.
    pub range: Range<usize>,
    pub style: Style,
    pub priority: i32,
}

/// One virtual (non-document) display line: a sequence of styled spans.
pub struct VirtualLine {
    pub spans: Vec<(String, Style)>,
}

/// A block of virtual lines anchored after a document line.
pub struct VirtualLines {
    pub anchor_doc_line: usize,
    pub lines: Vec<VirtualLine>,
    pub priority: i32,
}

/// Text drawn *inside* a line, pushing the real text along to make room.
///
/// Unlike a highlight this changes where the document's own characters sit, which is why it
/// goes through the formatter rather than the renderer: soft wrap, the cursor and every
/// coordinate downstream have to agree about the width it takes.
pub struct InlineText {
    /// The char offset it is drawn before.
    pub char_idx: usize,
    pub text: String,
    pub style: Style,
    pub priority: i32,
}

/// Declarative, owned items emitted by a provider. One Vec per kind; the host lowers.
#[derive(Default)]
pub struct DecorationSink {
    pub line_highlights: Vec<LineHighlight>,
    pub range_highlights: Vec<RangeHighlight>,
    pub virtual_lines: Vec<VirtualLines>,
    pub inline_texts: Vec<InlineText>,
}

impl DecorationSink {
    /// A full-width background highlight over `doc_line`.
    pub fn line_highlight(&mut self, doc_line: usize, style: Style, priority: i32) {
        self.line_highlights.push(LineHighlight { doc_line, style, priority });
    }

    /// An inline style patched onto the text's own; a fg here erases syntax highlighting.
    pub fn range_highlight(&mut self, range: Range<usize>, style: Style, priority: i32) {
        self.range_highlights.push(RangeHighlight { range, style, priority });
    }

    /// Text drawn before `char_idx`, moving the document's own text out of the way — an inlay
    /// hint, or anything else that belongs in the line without being in the file.
    pub fn inline_text(&mut self, char_idx: usize, text: String, style: Style, priority: i32) {
        self.inline_texts.push(InlineText { char_idx, text, style, priority });
    }

    /// Virtual lines drawn after `anchor_doc_line` (e.g. deleted text at a diff deletion).
    pub fn virtual_lines(
        &mut self,
        anchor_doc_line: usize,
        lines: Vec<VirtualLine>,
        priority: i32,
    ) {
        self.virtual_lines.push(VirtualLines { anchor_doc_line, lines, priority });
    }
}

/// Append-only registry of decoration providers, threaded as an `Arc` exactly like
/// [`GlobalGutterRegistry`](super::gutter::GlobalGutterRegistry).
pub struct GlobalDecorationRegistry {
    providers: RwLock<Vec<Box<dyn DecorationProvider>>>,
}

impl GlobalDecorationRegistry {
    pub fn new() -> Self {
        Self { providers: RwLock::new(Vec::new()) }
    }

    pub fn register(&self, provider: Box<dyn DecorationProvider>) {
        self.providers.write().push(provider);
    }

    /// Run every enabled provider into `sink`.
    pub fn collect(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        for provider in self.providers.read().iter() {
            if provider.enabled(cx) {
                provider.decorate(cx, sink);
            }
        }
    }
}

impl Default for GlobalDecorationRegistry {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Lowering: the host side that turns declarative sink items into the concrete
// render primitives. Plugins never touch anything below this line.
// ---------------------------------------------------------------------------

/// A block of virtual lines anchored at the *end* of a document line, keyed by the
/// char index just past that line's newline so the reservation fires exactly at the
/// line's final visual line (not at intermediate soft-wrap points).
struct VirtBlock {
    anchor_doc_line: usize,
    anchor_end_char: usize,
    lines: Vec<VirtualLine>,
}

/// Frame-owned, lowered decorations. Owns the `virt` Vec that both the reservation
/// ([`VirtLineReservation`]) and the draw ([`draw_virtual_lines`]) read — making
/// "reserve N rows == draw N rows" a single-owner property.
#[derive(Default)]
pub struct LoweredDecorations {
    /// Sorted by `anchor_doc_line`, at most one block per line.
    virt: Vec<VirtBlock>,
    /// Doc line → priority-merged background style. Painted full-width under the line's
    /// glyphs; the text draw patches its own fg (and any bg) on top.
    line_bg: HashMap<usize, Style>,
    /// Disjoint char ranges, sorted by start, each with its covering styles merged low→high.
    ranges: Vec<(Range<usize>, Style)>,
    /// Inline virtual text, one layer per colour because that is the granularity the
    /// formatter styles it at. Each layer is sorted by char offset, which is what
    /// [`TextAnnotations`](super::text_annotation::TextAnnotations) requires of it.
    inline: Vec<(Style, Vec<InlineAnnotation>)>,
}

impl LoweredDecorations {
    /// Run providers into a sink and lower the result.
    pub fn collect(registry: &GlobalDecorationRegistry, cx: &DecorationContext) -> Self {
        let mut sink = DecorationSink::default();
        registry.collect(cx, &mut sink);
        Self::lower(sink, cx.text)
    }

    fn lower(sink: DecorationSink, doc: RopeSlice) -> Self {
        let len_lines = doc.len_lines();
        // Every provider's rows at an anchor, stacked lowest priority first.
        let mut stacked: HashMap<usize, Vec<(i32, Vec<VirtualLine>)>> = HashMap::new();
        for vls in sink.virtual_lines {
            if vls.anchor_doc_line >= len_lines {
                continue;
            }
            stacked.entry(vls.anchor_doc_line).or_default().push((vls.priority, vls.lines));
        }
        let inline = Self::lower_inline(sink.inline_texts);
        let mut virt: Vec<VirtBlock> = stacked
            .into_iter()
            .map(|(anchor, mut blocks)| {
                blocks.sort_by_key(|(priority, _)| *priority);
                VirtBlock {
                    anchor_doc_line: anchor,
                    anchor_end_char: doc.line_to_char((anchor + 1).min(len_lines)),
                    lines: blocks.into_iter().flat_map(|(_, lines)| lines).collect(),
                }
            })
            .collect();
        // By anchor line: the last line and the phantom one after it share an `anchor_end_char`.
        virt.sort_unstable_by_key(|block| block.anchor_doc_line);

        // Line highlights *patch* low→high priority so a diff bg composes under syntax fg
        // (never winner-take-all — that would erase the fg).
        let mut highlights = sink.line_highlights;
        highlights.sort_by_key(|h| h.priority);
        let mut line_bg: HashMap<usize, Style> = HashMap::new();
        for h in highlights {
            line_bg
                .entry(h.doc_line)
                .and_modify(|existing| *existing = existing.patch(h.style))
                .or_insert(h.style);
        }

        Self { virt, line_bg, ranges: flatten_ranges(sink.range_highlights), inline }
    }

    /// The priority-merged background style for `doc_line`, if any provider highlighted it.
    pub fn line_background(&self, doc_line: usize) -> Option<Style> {
        self.line_bg.get(&doc_line).copied()
    }

    /// Walks this frame's inline range styles in render order.
    pub fn range_styles(&self) -> RangeStyleCursor<'_> {
        RangeStyleCursor { segments: &self.ranges, idx: 0 }
    }

    /// Groups inline text by colour, because the formatter styles a whole layer at once.
    ///
    /// Several hints fit at one offset, unlike a virtual line. Within a colour they are drawn
    /// highest priority first; across colours the formatter takes the layers in the order they
    /// were created, so priority orders a layer rather than the offset.
    fn lower_inline(mut texts: Vec<InlineText>) -> Vec<(Style, Vec<InlineAnnotation>)> {
        texts.sort_by(|a, b| a.char_idx.cmp(&b.char_idx).then(b.priority.cmp(&a.priority)));
        // One layer per distinct style: the annotations in a layer share it, and the formatter
        // hands it back with the grapheme.
        let mut layers: Vec<(Style, Vec<InlineAnnotation>)> = Vec::new();
        for text in texts {
            let annotation = InlineAnnotation::new(text.char_idx, text.text);
            match layers.iter_mut().find(|(style, _)| *style == text.style) {
                Some((_, layer)) => layer.push(annotation),
                None => layers.push((text.style, vec![annotation])),
            }
        }
        // Sorting the whole set first means each layer is already in order.
        layers
    }

    /// This frame's inline text, one layer per colour, for the formatter to make room for.
    pub fn inline_layers(&self) -> impl Iterator<Item = (Style, &[InlineAnnotation])> {
        self.inline.iter().map(|(style, layer)| (*style, layer.as_slice()))
    }

    /// A [`LineAnnotation`] reserving the rows this frame's virtual lines need, borrowing
    /// the owned `virt` Vec.
    pub fn reservation(&self) -> Box<dyn LineAnnotation + '_> {
        Box::new(VirtLineReservation { blocks: &self.virt, next: 0 })
    }

    fn block_for_line(&self, doc_line: usize) -> Option<&VirtBlock> {
        let idx = self.virt.binary_search_by_key(&doc_line, |block| block.anchor_doc_line).ok()?;
        Some(&self.virt[idx])
    }
}

/// Reserves virtual-line rows in the formatter. Fires each block exactly once, at the
/// end of its anchor doc line's **final** visual line — `anchor_end_char` is the char
/// just past that line's newline, so soft-wrap points (which report smaller
/// `line_end_char_idx`) never trigger it.
struct VirtLineReservation<'a> {
    blocks: &'a [VirtBlock],
    next: usize,
}

impl LineAnnotation for VirtLineReservation<'_> {
    fn reset_pos(&mut self, char_idx: usize) -> usize {
        self.next = self.blocks.partition_point(|block| block.anchor_end_char < char_idx);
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
            // A phantom line after a trailing newline shares the last line's `anchor_end_char`.
            if block.anchor_doc_line > doc_line || block.anchor_end_char > line_end_char_idx {
                break;
            }
            rows += block.lines.len();
            self.next += 1;
        }
        Position::new(rows, 0)
    }
}

/// Draws this frame's virtual lines below `pos`'s final visual line. Mirror of
/// [`VirtLineReservation`]: the row count drawn equals the row count reserved because
/// both read the same `virt` Vec.
pub fn draw_virtual_lines(renderer: &mut TextRenderer, lowered: &LoweredDecorations, pos: LinePos) {
    let Some(block) = lowered.block_for_line(pos.doc_line) else {
        return;
    };
    let tab_width = renderer.indent_width;
    let base_row = pos.visual_line as usize + 1;
    for (i, line) in block.lines.iter().enumerate() {
        let row = (base_row + i) as u16;
        let mut col = 0u16;
        for (text, style) in &line.spans {
            for g in text.graphemes(true) {
                let grapheme = Grapheme::new(g.into(), col as usize, tab_width);
                let width = grapheme.width() as u16;
                renderer.draw_decoration_grapheme(grapheme, *style, row, col);
                col = col.saturating_add(width);
            }
        }
    }
}

/// Flattens overlapping range highlights into disjoint segments, merged low→high priority.
fn flatten_ranges(mut highlights: Vec<RangeHighlight>) -> Vec<(Range<usize>, Style)> {
    highlights.retain(|h| !h.range.is_empty());
    if highlights.is_empty() {
        return Vec::new();
    }

    // (position, +1 open / -1 close, index); closes sort before opens at the same position.
    let mut events: Vec<(usize, i8, usize)> = Vec::with_capacity(highlights.len() * 2);
    for (i, h) in highlights.iter().enumerate() {
        events.push((h.range.start, 1, i));
        events.push((h.range.end, -1, i));
    }
    // The index is part of the key: an unstable sort promises nothing about equal ones.
    events.sort_unstable_by_key(|&(pos, delta, at)| (pos, delta, at));

    let mut segments: Vec<(Range<usize>, Style)> = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let mut prev = events[0].0;
    let mut i = 0;
    while i < events.len() {
        let pos = events[i].0;
        if pos > prev && !active.is_empty() {
            // Sink index breaks a priority tie: the later of two equal claims lands on top.
            active.sort_by_key(|&idx| (highlights[idx].priority, idx));
            let style = active
                .iter()
                .fold(Style::default(), |merged, &idx| merged.patch(highlights[idx].style));
            match segments.last_mut() {
                Some((range, last)) if range.end == prev && *last == style => range.end = pos,
                _ => segments.push((prev..pos, style)),
            }
        }
        while i < events.len() && events[i].0 == pos {
            let (_, delta, idx) = events[i];
            if delta > 0 {
                active.push(idx);
            } else {
                active.retain(|&a| a != idx);
            }
            i += 1;
        }
        prev = pos;
    }
    segments
}

/// Styles graphemes as they draw; `char_idx` must be non-decreasing across calls.
pub struct RangeStyleCursor<'a> {
    segments: &'a [(Range<usize>, Style)],
    idx: usize,
}

impl RangeStyleCursor<'_> {
    pub fn style_for(&mut self, char_idx: usize) -> Option<Style> {
        while let Some((range, _)) = self.segments.get(self.idx) {
            if char_idx < range.end {
                break;
            }
            self.idx += 1;
        }
        self.segments
            .get(self.idx)
            .and_then(|(range, style)| range.contains(&char_idx).then_some(*style))
    }
}

#[cfg(test)]
mod tests {
    use ratatui::buffer::Buffer as RBuffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;
    use ratatui::style::Modifier;
    use ropey::Rope;

    use super::*;
    use crate::config::EditorConfig;
    use crate::tui::widget::document::formatter::TextFormat;
    use crate::tui::widget::document::text_annotation::TextAnnotations;

    impl LoweredDecorations {
        /// Build directly from `(anchor_doc_line, row_count)` pairs, skipping the theme —
        /// the reservation ignores span content, so geometry tests need no styles.
        fn from_blocks(doc: RopeSlice, blocks: &[(usize, usize)]) -> Self {
            let len_lines = doc.len_lines();
            let mut virt: Vec<VirtBlock> = blocks
                .iter()
                .map(|&(anchor, rows)| VirtBlock {
                    anchor_doc_line: anchor,
                    anchor_end_char: doc.line_to_char((anchor + 1).min(len_lines)),
                    lines: (0..rows).map(|_| VirtualLine { spans: vec![] }).collect(),
                })
                .collect();
            virt.sort_unstable_by_key(|block| block.anchor_doc_line);
            Self { virt, line_bg: HashMap::new(), ranges: Vec::new(), inline: Vec::new() }
        }
    }

    /// Inline text is what an inlay hint is made of: the document's own characters move over
    /// to make room, which is the difference between this and a highlight.
    #[test]
    fn inline_text_is_lowered_into_an_annotation_layer() {
        let mut sink = DecorationSink::default();
        sink.inline_text(4, ": i32".into(), Style::default().fg(Color::Rgb(9, 9, 9)), 0);

        let layers = LoweredDecorations::lower_inline(sink.inline_texts);

        assert_eq!(layers.len(), 1, "one colour, one layer");
        assert_eq!(layers[0].1.len(), 1);
        assert_eq!(layers[0].1[0].char_idx, 4);
        assert_eq!(&*layers[0].1[0].text, ": i32");
        assert_eq!(layers[0].0.fg, Some(Color::Rgb(9, 9, 9)));
    }

    /// The formatter styles a whole layer at once, so two colours are two layers.
    #[test]
    fn two_colours_become_two_layers() {
        let mut sink = DecorationSink::default();
        sink.inline_text(1, "a".into(), Style::default().fg(Color::Rgb(1, 1, 1)), 0);
        sink.inline_text(2, "b".into(), Style::default().fg(Color::Rgb(2, 2, 2)), 0);
        sink.inline_text(3, "c".into(), Style::default().fg(Color::Rgb(1, 1, 1)), 0);

        let layers = LoweredDecorations::lower_inline(sink.inline_texts);

        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].1.len(), 2, "both of the first colour, in one layer");
    }

    /// `TextAnnotations` requires each layer sorted by offset, and a provider emitting in any
    /// order is a provider, not a bug.
    #[test]
    fn a_layer_comes_out_in_document_order() {
        let mut sink = DecorationSink::default();
        let colour = Style::default().fg(Color::Rgb(1, 1, 1));
        for char_idx in [9, 2, 5] {
            sink.inline_text(char_idx, "x".into(), colour, 0);
        }

        let layers = LoweredDecorations::lower_inline(sink.inline_texts);

        let offsets: Vec<usize> = layers[0].1.iter().map(|a| a.char_idx).collect();
        assert_eq!(offsets, [2, 5, 9]);
    }

    /// Named colours, backgrounds and modifiers all survive: the layer carries a whole
    /// `Style`, which is what `ui.virtual` in three of the four shipped themes needs.
    #[test]
    fn a_named_colour_and_its_modifiers_reach_the_layer() {
        let styled = Style::default().fg(Color::Gray).add_modifier(Modifier::ITALIC);
        let mut sink = DecorationSink::default();
        sink.inline_text(0, "x".into(), styled, 0);
        sink.inline_text(1, "y".into(), Style::default(), 0);

        let layers = LoweredDecorations::lower_inline(sink.inline_texts);

        assert_eq!(layers.len(), 2, "two styles are two layers");
        assert_eq!(layers[0].0, styled);
        assert_eq!(layers[1].0, Style::default());
    }

    fn text_format(soft_wrap: bool) -> TextFormat {
        TextFormat {
            soft_wrap,
            tab_width: 2,
            max_wrap: 3,
            max_indent_retain: 4,
            wrap_indicator: ".".into(),
            wrap_indicator_style: Style::default(),
            viewport_width: 17,
            soft_wrap_at_text_width: false,
        }
    }

    fn line(text: &str) -> VirtualLine {
        VirtualLine { spans: vec![(text.to_string(), Style::default())] }
    }

    /// Row of the first grapheme of `line` in the block starting at char 0.
    fn row_of_line(doc: RopeSlice, line: usize, tf: &TextFormat, ann: &TextAnnotations) -> usize {
        crate::position::visual_offset_from_block(doc, 0, doc.line_to_char(line), tf, ann).0.row
    }

    #[test]
    fn reservation_offsets_following_lines() {
        let rope = Rope::from_str("line0\nline1\nline2\n");
        let doc = rope.slice(..);
        let tf = text_format(false);

        let base = row_of_line(doc, 2, &tf, &TextAnnotations::default());

        // 3 deleted (virtual) lines anchored at doc line 1 push line 2 down by 3 rows.
        let lowered = LoweredDecorations::from_blocks(doc, &[(1, 3)]);
        let mut ann = TextAnnotations::default();
        ann.add_line_annotation(lowered.reservation());
        let with = row_of_line(doc, 2, &tf, &ann);

        assert_eq!(with, base + 3, "reserved rows must shift following lines down");
    }

    #[test]
    fn a_block_on_the_last_line_and_one_after_it_are_reserved_separately() {
        let rope = Rope::from_str("line0\nline1\n");
        let doc = rope.slice(..);
        let tf = text_format(false);

        let last = LoweredDecorations::from_blocks(doc, &[(1, 2)]);
        let mut only_last = TextAnnotations::default();
        only_last.add_line_annotation(last.reservation());
        let after_one_block = row_of_line(doc, 2, &tf, &only_last);

        let both = LoweredDecorations::from_blocks(doc, &[(1, 2), (2, 3)]);
        let mut with_both = TextAnnotations::default();
        with_both.add_line_annotation(both.reservation());

        assert_eq!(
            row_of_line(doc, 2, &tf, &with_both),
            after_one_block,
            "a block anchored on the phantom line does not push the phantom line down"
        );
    }

    #[test]
    fn reservation_leaves_earlier_lines_untouched() {
        let rope = Rope::from_str("line0\nline1\nline2\n");
        let doc = rope.slice(..);
        let tf = text_format(false);

        // Anchor at line 1: line 1 itself (and line 0) must not move; only line 2+ shifts.
        let lowered = LoweredDecorations::from_blocks(doc, &[(1, 2)]);
        let mut ann = TextAnnotations::default();
        ann.add_line_annotation(lowered.reservation());

        assert_eq!(row_of_line(doc, 1, &tf, &ann), 1, "anchor line stays put");
        assert_eq!(row_of_line(doc, 2, &tf, &ann), 1 + 2 + 1, "line after anchor shifts by K");
    }

    #[test]
    fn softwrapped_anchor_reserves_once_not_per_wrap() {
        // A long anchor line wraps into several visual lines. The reservation must fire
        // once — at the line's final visual line — not at each soft-wrap point.
        let long = "aaaa bbbb cccc dddd eeee ffff gggg"; // > viewport_width (17), wraps
        let text = format!("{long}\nafter\n");
        let rope = Rope::from_str(&text);
        let doc = rope.slice(..);
        let tf = text_format(true);

        let base = row_of_line(doc, 1, &tf, &TextAnnotations::default());
        assert!(base >= 2, "anchor line should soft-wrap into multiple visual rows");

        let lowered = LoweredDecorations::from_blocks(doc, &[(0, 2)]);
        let mut ann = TextAnnotations::default();
        ann.add_line_annotation(lowered.reservation());
        let with = row_of_line(doc, 1, &tf, &ann);

        assert_eq!(with, base + 2, "wrapped anchor must reserve K rows total, not K per wrap");
    }

    #[test]
    fn line_highlight_patches_low_to_high_priority() {
        let rope = Rope::from_str("a\nb\n");
        let doc = rope.slice(..);

        let mut sink = DecorationSink::default();
        // Low priority carries the fg; high priority overrides only the bg.
        sink.line_highlight(0, Style::new().bg(Color::Blue).fg(Color::Red), 1);
        sink.line_highlight(0, Style::new().bg(Color::Green), 5);

        let lowered = LoweredDecorations::lower(sink, doc);
        let bg = lowered.line_background(0).expect("line 0 highlighted");

        assert_eq!(bg.bg, Some(Color::Green), "higher priority bg wins");
        assert_eq!(bg.fg, Some(Color::Red), "lower priority fg preserved — patch, not replace");
        assert!(lowered.line_background(1).is_none(), "unhighlighted line has no bg");
    }

    fn styles_at(lowered: &LoweredDecorations, positions: &[usize]) -> Vec<Option<Style>> {
        let mut cursor = lowered.range_styles();
        positions.iter().map(|&pos| cursor.style_for(pos)).collect()
    }

    #[test]
    fn a_range_highlight_covers_exactly_its_half_open_range() {
        let rope = Rope::from_str("abcdef");
        let mut sink = DecorationSink::default();
        sink.range_highlight(2..4, Style::new().bg(Color::Red), 0);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));
        let red = Some(Style::new().bg(Color::Red));
        assert_eq!(styles_at(&lowered, &[0, 1, 2, 3, 4, 5]), [None, None, red, red, None, None]);
    }

    #[test]
    fn overlapping_ranges_patch_low_to_high_priority() {
        let rope = Rope::from_str("abcdef");
        let mut sink = DecorationSink::default();
        sink.range_highlight(0..6, Style::new().add_modifier(Modifier::UNDERLINED), 1);
        sink.range_highlight(2..4, Style::new().bg(Color::Red), 5);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));
        let styles = styles_at(&lowered, &[0, 2, 5]);

        assert_eq!(styles[0].expect("outside the error").bg, None);
        let inner = styles[1].expect("inside both");
        assert_eq!(inner.bg, Some(Color::Red), "higher priority bg applies");
        assert!(inner.add_modifier.contains(Modifier::UNDERLINED), "lower priority modifier kept");
        assert_eq!(styles[2].expect("past the error").bg, None, "bg ends with its range");
    }

    #[test]
    fn equal_priority_ranges_resolve_in_sink_order() {
        let rope = Rope::from_str("abcdef");
        let mut sink = DecorationSink::default();
        // The first closes early, so retiring it must not reorder the two that outlive it.
        sink.range_highlight(0..2, Style::new().bg(Color::Green), 0);
        sink.range_highlight(0..6, Style::new().bg(Color::Red), 0);
        sink.range_highlight(1..6, Style::new().bg(Color::Blue), 0);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));
        let styles = styles_at(&lowered, &[0, 1, 3]);
        assert_eq!(styles[0].expect("covered").bg, Some(Color::Red), "under the first two");
        assert_eq!(styles[1].expect("covered").bg, Some(Color::Blue), "under all three");
        assert_eq!(styles[2].expect("covered").bg, Some(Color::Blue), "once the first has gone");
    }

    #[test]
    fn a_later_equal_priority_range_wins_even_though_it_opens_first() {
        let rope = Rope::from_str("abcdef");
        let mut sink = DecorationSink::default();
        sink.range_highlight(3..6, Style::new().bg(Color::Green), 0);
        sink.range_highlight(0..6, Style::new().bg(Color::Red), 0);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));

        let styles = styles_at(&lowered, &[1, 4]);
        assert_eq!(styles[0].expect("covered").bg, Some(Color::Red), "only the second covers it");
        assert_eq!(styles[1].expect("covered").bg, Some(Color::Red), "the later of the two");
    }

    #[test]
    fn two_providers_at_one_anchor_both_get_their_rows() {
        let rope = Rope::from_str("one\ntwo\n");
        let mut sink = DecorationSink::default();
        sink.virtual_lines(0, vec![line("low")], 10);
        sink.virtual_lines(0, vec![line("high")], 200);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));

        let block = lowered.block_for_line(0).expect("a block on the first line");
        let texts: Vec<&str> =
            block.lines.iter().map(|line| line.spans.first().expect("a span").0.as_str()).collect();
        assert_eq!(texts, ["low", "high"], "both, lowest priority first");
    }

    #[test]
    fn a_block_on_the_last_line_is_still_found() {
        let rope = Rope::from_str("one\ntwo\n");
        let mut sink = DecorationSink::default();
        sink.virtual_lines(1, vec![line("on two")], 0);
        sink.virtual_lines(2, vec![line("past the end")], 0);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));

        assert!(lowered.block_for_line(1).is_some(), "the last line with text on it");
        assert!(lowered.block_for_line(2).is_some(), "the phantom line after the newline");
    }

    #[test]
    fn abutting_ranges_do_not_bleed_into_each_other() {
        let rope = Rope::from_str("abcdef");
        let mut sink = DecorationSink::default();
        sink.range_highlight(0..3, Style::new().bg(Color::Red), 0);
        sink.range_highlight(3..6, Style::new().bg(Color::Blue), 0);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));
        let styles = styles_at(&lowered, &[2, 3]);
        assert_eq!(styles[0].expect("first range").bg, Some(Color::Red));
        assert_eq!(styles[1].expect("second range").bg, Some(Color::Blue));
    }

    #[test]
    fn an_empty_range_highlights_nothing() {
        let rope = Rope::from_str("abcdef");
        let mut sink = DecorationSink::default();
        sink.range_highlight(3..3, Style::new().bg(Color::Red), 0);

        let lowered = LoweredDecorations::lower(sink, rope.slice(..));
        assert_eq!(styles_at(&lowered, &[2, 3, 4]), [None, None, None]);
    }

    #[test]
    fn fill_line_background_survives_text_and_fills_trailing_cells() {
        let cfg = EditorConfig::default();
        let theme = Theme::default();
        let area = Rect::new(0, 0, 5, 2);
        let mut surface = RBuffer::empty(area);
        let mut renderer = TextRenderer::new(&mut surface, &theme, &cfg, Position::new(0, 0), area);

        renderer.fill_line_background(0, Style::new().bg(Color::Blue));
        // A syntax glyph carries only fg; the background must show through.
        renderer.draw_decoration_grapheme(
            Grapheme::new("x".into(), 0, cfg.indent_width),
            Style::new().fg(Color::Red),
            0,
            0,
        );

        assert_eq!(surface[(0, 0)].fg, Color::Red, "text fg wins");
        assert_eq!(surface[(0, 0)].bg, Color::Blue, "bg shows under text");
        assert_eq!(surface[(4, 0)].bg, Color::Blue, "trailing empty cell filled");
    }
}
