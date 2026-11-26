//! The decoration seam: a pull-provider registry plugins use to paint over the text render and
//! to name scopes the syntax highlighting draws.
//!
//! A provider is registered once (mirroring [`GlobalGutterRegistry`]) and called
//! synchronously while a frame is painted, told where the view sits. It reads state from
//! per-scope [`Extensions`] bags and emits declarative items into a [`DecorationSink`], in
//! **buffer coordinates** (doc line / char index). Decorations only paint: anything that takes
//! room on screen is a [`LayoutProvider`](super::layout::LayoutProvider) instead.
//!
//! Providers only add; none reads another's output. Overlaps resolve by `priority` at
//! lowering.
//!
//! [`GlobalGutterRegistry`]: super::gutter::GlobalGutterRegistry

use std::collections::HashMap;
use std::ops::Range;

use parking_lot::RwLock;
use ratatui::style::Style;
use ropey::RopeSlice;
use serde::Deserialize;
use unicode_segmentation::UnicodeSegmentation;

use crate::Tendril;
use crate::buffer::BufferId;
use crate::config::EditorConfig;
use crate::extensions::Extensions;
use crate::graphemes::grapheme_width;
use crate::mark::store::MarkStore;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::syntax::Language;
use crate::syntax::Syntax;
use crate::syntax::scope::ScopeId;
use crate::theme::Theme;

/// A plugin-registered painter over the text render.
pub trait DecorationProvider: Send + Sync {
    /// Cheap early-out; skip [`decorate`](Self::decorate) entirely when it returns false.
    fn enabled(&self, _cx: &DecorationContext) -> bool {
        true
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink);
}

/// Read-only editor state borrowed for one frame. Scoped to the one (buffer, view) being
/// rendered. Styles a provider paints are resolved by the provider; scopes it names, by the draw.
pub struct DecorationContext<'a> {
    pub buffer_id: BufferId,
    pub text: RopeSlice<'a>,
    /// The buffer's mutation epoch, which every change to the text advances.
    pub epoch: u64,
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
    /// The mode of the widget the document is drawn in; `None` for one that takes no keys.
    pub mode: Option<ModeId>,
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

/// How a [`ScopeHighlight`] meets the syntax highlight beneath it, judged by the innermost
/// grammar capture's scope name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeMerge {
    /// Drawn unless the innermost capture is the scope or one beneath it, which says as much and
    /// more.
    Refine,
    /// Drawn whatever the syntax highlight is.
    Replace,
}

/// A char range named as one scope and drawn in place of the syntax highlight there, as its
/// [`ScopeMerge`] says: the text's base style patched with the scope's, the syntax style
/// dropped. A scope the theme does not style leaves the syntax highlight be.
///
/// Where scope highlights overlap, the highest `priority` (then the later emitted) alone decides
/// the stretch; a lower one beneath is not consulted when the winner refines. Priorities rank
/// scope highlights only, apart from range and line highlights.
pub struct ScopeHighlight {
    /// Half-open char range in the document.
    pub range: Range<usize>,
    pub scope: ScopeId,
    pub merge: ScopeMerge,
    pub priority: i32,
}

/// One grapheme drawn in place of a grapheme of the text, which stays as it is.
pub struct GraphemeOverlay {
    /// A char of the grapheme it is drawn in place of.
    pub char_idx: usize,
    pub grapheme: Tendril,
    pub style: Style,
    pub priority: i32,
}

/// Declarative, owned items emitted by a provider. One Vec per kind; the host lowers.
#[derive(Default)]
pub struct DecorationSink {
    pub line_highlights: Vec<LineHighlight>,
    pub range_highlights: Vec<RangeHighlight>,
    pub scope_highlights: Vec<ScopeHighlight>,
    pub overlays: Vec<GraphemeOverlay>,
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

    /// Names what `range` is, for the syntax highlighting to draw; see [`ScopeHighlight`].
    pub fn scope_highlight(
        &mut self,
        range: Range<usize>,
        scope: ScopeId,
        merge: ScopeMerge,
        priority: i32,
    ) {
        self.scope_highlights.push(ScopeHighlight { range, scope, merge, priority });
    }

    /// Draws the first grapheme of `grapheme` in place of the one at `char_idx`, in that one's
    /// columns; a wider one is not drawn. `style` goes over the plain text style, under the
    /// selection. The highest priority at a grapheme wins, then the one emitted later.
    pub fn overlay(
        &mut self,
        char_idx: usize,
        grapheme: impl Into<Tendril>,
        style: Style,
        priority: i32,
    ) {
        self.overlays.push(GraphemeOverlay {
            char_idx,
            grapheme: grapheme.into(),
            style,
            priority,
        });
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

#[derive(Default)]
pub struct LoweredDecorations {
    /// Doc line → priority-merged background style. Painted full-width under the line's
    /// glyphs; the text draw patches its own fg (and any bg) on top.
    line_bg: HashMap<usize, Style>,
    /// Disjoint char ranges, sorted by start, each with its covering styles merged low→high.
    ranges: Vec<(Range<usize>, Style)>,
    /// Disjoint char ranges, sorted by start, each with the scope that won it.
    scopes: Vec<(Range<usize>, ScopeClaim)>,
    /// Sorted by char, each one grapheme; those sharing a char keep the order they were emitted
    /// in.
    overlays: Vec<GraphemeOverlay>,
}

impl LoweredDecorations {
    /// Run providers into a sink and lower the result.
    pub fn collect(registry: &GlobalDecorationRegistry, cx: &DecorationContext) -> Self {
        let mut sink = DecorationSink::default();
        registry.collect(cx, &mut sink);
        Self::lower(sink)
    }

    fn lower(sink: DecorationSink) -> Self {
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

        Self {
            line_bg,
            ranges: flatten_ranges(sink.range_highlights),
            scopes: flatten_scopes(sink.scope_highlights),
            overlays: single_graphemes(sink.overlays),
        }
    }

    /// Walks this frame's scope highlights in render order.
    pub fn scope_highlights(&self) -> ScopeStyleCursor<'_> {
        ScopeStyleCursor { segments: &self.scopes, idx: 0, last: None }
    }

    /// Walks this frame's grapheme overlays in render order.
    pub fn overlays(&self) -> OverlayCursor<'_> {
        OverlayCursor { overlays: &self.overlays, idx: 0 }
    }

    /// Walks this frame's inline range styles in render order.
    pub fn range_styles(&self) -> RangeStyleCursor<'_> {
        RangeStyleCursor { segments: &self.ranges, idx: 0 }
    }

    /// The priority-merged background style for `doc_line`, if any provider highlighted it.
    pub fn line_background(&self, doc_line: usize) -> Option<Style> {
        self.line_bg.get(&doc_line).copied()
    }
}

/// Cuts each overlay to its first grapheme, dropping the empty ones, and sorts them by char.
fn single_graphemes(mut overlays: Vec<GraphemeOverlay>) -> Vec<GraphemeOverlay> {
    overlays.retain_mut(|overlay| {
        let Some(first) = overlay.grapheme.graphemes(true).next() else {
            return false;
        };
        if first.starts_with(char::is_control) {
            // A tab or a line ending has no width of its own to draw in one cell.
            overlay.grapheme = " ".into();
        } else if first.len() < overlay.grapheme.len() {
            overlay.grapheme = first.into();
        }
        true
    });
    // A stable sort leaves overlays at one char in the order they were emitted.
    overlays.sort_by_key(|overlay| overlay.char_idx);
    overlays
}

/// Each stretch of text over which the set of `items` covering it holds still, with what `reduce`
/// makes of that set (indices into `items`, in the order they opened); adjacent equal stretches
/// are joined.
fn sweep<H, T: PartialEq>(
    items: &[H],
    range: impl Fn(&H) -> &Range<usize>,
    mut reduce: impl FnMut(&[usize]) -> T,
) -> Vec<(Range<usize>, T)> {
    // (position, +1 open / -1 close, index); closes sort before opens at the same position.
    let mut events: Vec<(usize, i8, usize)> = Vec::with_capacity(items.len() * 2);
    for (i, item) in items.iter().enumerate() {
        let range = range(item);
        if !range.is_empty() {
            events.push((range.start, 1, i));
            events.push((range.end, -1, i));
        }
    }
    // The index is part of the key: an unstable sort promises nothing about equal ones.
    events.sort_unstable_by_key(|&(pos, delta, at)| (pos, delta, at));

    let mut segments: Vec<(Range<usize>, T)> = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let mut prev = events.first().map_or(0, |event| event.0);
    let mut i = 0;
    while i < events.len() {
        let pos = events[i].0;
        if pos > prev && !active.is_empty() {
            let value = reduce(&active);
            match segments.last_mut() {
                Some((range, last)) if range.end == prev && *last == value => range.end = pos,
                _ => segments.push((prev..pos, value)),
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

/// The covering styles of each stretch, patched low to high priority.
fn flatten_ranges(highlights: Vec<RangeHighlight>) -> Vec<(Range<usize>, Style)> {
    let mut order = Vec::new();
    sweep(
        &highlights,
        |h| &h.range,
        |active| {
            order.clear();
            order.extend_from_slice(active);
            // Sink index breaks a priority tie: the later of two equal claims lands on top.
            order.sort_by_key(|&idx| (highlights[idx].priority, idx));
            order.iter().fold(Style::default(), |merged, &idx| merged.patch(highlights[idx].style))
        },
    )
}

/// The scope winning each stretch of text: the highest priority, and the later of equals.
fn flatten_scopes(highlights: Vec<ScopeHighlight>) -> Vec<(Range<usize>, ScopeClaim)> {
    sweep(
        &highlights,
        |h| &h.range,
        |active| {
            let winner = active
                .iter()
                .copied()
                .max_by_key(|&idx| (highlights[idx].priority, idx))
                .expect("a stretch is only reduced while something covers it");
            ScopeClaim { scope: highlights[winner].scope, merge: highlights[winner].merge }
        },
    )
}

/// The scope a stretch of text is drawn as, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScopeClaim {
    scope: ScopeId,
    merge: ScopeMerge,
}

/// A syntax scope last checked against a refining scope, and whether it refines it.
#[derive(Clone, Copy)]
struct Refinement {
    syntax: ScopeId,
    scope: ScopeId,
    refines: bool,
}

/// Draws scope highlights into syntax highlighting as graphemes draw; `char_idx` must be
/// non-decreasing across calls.
pub struct ScopeStyleCursor<'a> {
    segments: &'a [(Range<usize>, ScopeClaim)],
    idx: usize,
    last: Option<Refinement>,
}

impl ScopeStyleCursor<'_> {
    /// The style to draw `char_idx` in, given the syntax highlighter's innermost scope and style
    /// there and the text's base style.
    pub fn style_for(
        &mut self,
        char_idx: usize,
        syntax: Option<ScopeId>,
        syntax_style: Style,
        base: Style,
        theme: &Theme,
    ) -> Style {
        while let Some((range, _)) = self.segments.get(self.idx) {
            if char_idx < range.end {
                break;
            }
            self.idx += 1;
        }
        let Some((range, claim)) = self.segments.get(self.idx) else {
            return syntax_style;
        };
        if !range.contains(&char_idx) {
            return syntax_style;
        }
        let ScopeClaim { scope, merge } = *claim;
        if merge == ScopeMerge::Refine
            && let Some(syntax) = syntax
            && self.refines(syntax, scope)
        {
            return syntax_style;
        }
        match theme.scope_style(scope) {
            Some(style) => base.patch(style),
            None => syntax_style,
        }
    }

    fn refines(&mut self, syntax: ScopeId, scope: ScopeId) -> bool {
        match self.last {
            Some(last) if last.syntax == syntax && last.scope == scope => last.refines,
            _ => {
                let refines = syntax.is_within(scope);
                self.last = Some(Refinement { syntax, scope, refines });
                refines
            }
        }
    }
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

/// Hands out the overlay for each grapheme as it draws; `char_idx` must not decrease across calls.
pub struct OverlayCursor<'a> {
    overlays: &'a [GraphemeOverlay],
    idx: usize,
}

impl<'a> OverlayCursor<'a> {
    /// The overlay to draw in place of the grapheme of `chars` chars at `char_idx` that takes
    /// `width` columns, if one that fits is anchored inside it.
    pub fn overlay_for(
        &mut self,
        char_idx: usize,
        chars: usize,
        width: usize,
    ) -> Option<&'a GraphemeOverlay> {
        let overlays = self.overlays;
        while overlays.get(self.idx).is_some_and(|overlay| overlay.char_idx < char_idx) {
            self.idx += 1;
        }
        let first = self.idx;
        while overlays.get(self.idx).is_some_and(|overlay| overlay.char_idx < char_idx + chars) {
            self.idx += 1;
        }
        // `max_by_key` keeps the last of equal keys, which is the one emitted last.
        overlays[first..self.idx]
            .iter()
            .filter(|overlay| grapheme_width(&overlay.grapheme) <= width)
            .max_by_key(|overlay| overlay.priority)
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;
    use ratatui::style::Modifier;

    use super::*;

    fn styles_at(lowered: &LoweredDecorations, positions: &[usize]) -> Vec<Option<Style>> {
        let mut cursor = lowered.range_styles();
        positions.iter().map(|&pos| cursor.style_for(pos)).collect()
    }

    #[test]
    fn a_range_highlight_covers_exactly_its_half_open_range() {
        let mut sink = DecorationSink::default();
        sink.range_highlight(2..4, Style::new().bg(Color::Red), 0);

        let lowered = LoweredDecorations::lower(sink);
        let red = Some(Style::new().bg(Color::Red));
        assert_eq!(styles_at(&lowered, &[0, 1, 2, 3, 4, 5]), [None, None, red, red, None, None]);
    }

    #[test]
    fn overlapping_ranges_patch_low_to_high_priority() {
        let mut sink = DecorationSink::default();
        sink.range_highlight(0..6, Style::new().add_modifier(Modifier::UNDERLINED), 1);
        sink.range_highlight(2..4, Style::new().bg(Color::Red), 5);

        let lowered = LoweredDecorations::lower(sink);
        let styles = styles_at(&lowered, &[0, 2, 5]);

        assert_eq!(styles[0].expect("outside the error").bg, None);
        let inner = styles[1].expect("inside both");
        assert_eq!(inner.bg, Some(Color::Red), "higher priority bg applies");
        assert!(inner.add_modifier.contains(Modifier::UNDERLINED), "lower priority modifier kept");
        assert_eq!(styles[2].expect("past the error").bg, None, "bg ends with its range");
    }

    #[test]
    fn equal_priority_ranges_resolve_in_sink_order() {
        let mut sink = DecorationSink::default();
        // The first closes early, so retiring it must not reorder the two that outlive it.
        sink.range_highlight(0..2, Style::new().bg(Color::Green), 0);
        sink.range_highlight(0..6, Style::new().bg(Color::Red), 0);
        sink.range_highlight(1..6, Style::new().bg(Color::Blue), 0);

        let lowered = LoweredDecorations::lower(sink);
        let styles = styles_at(&lowered, &[0, 1, 3]);
        assert_eq!(styles[0].expect("covered").bg, Some(Color::Red), "under the first two");
        assert_eq!(styles[1].expect("covered").bg, Some(Color::Blue), "under all three");
        assert_eq!(styles[2].expect("covered").bg, Some(Color::Blue), "once the first has gone");
    }

    #[test]
    fn a_later_equal_priority_range_wins_even_though_it_opens_first() {
        let mut sink = DecorationSink::default();
        sink.range_highlight(3..6, Style::new().bg(Color::Green), 0);
        sink.range_highlight(0..6, Style::new().bg(Color::Red), 0);

        let lowered = LoweredDecorations::lower(sink);

        let styles = styles_at(&lowered, &[1, 4]);
        assert_eq!(styles[0].expect("covered").bg, Some(Color::Red), "only the second covers it");
        assert_eq!(styles[1].expect("covered").bg, Some(Color::Red), "the later of the two");
    }

    #[test]
    fn abutting_ranges_do_not_bleed_into_each_other() {
        let mut sink = DecorationSink::default();
        sink.range_highlight(0..3, Style::new().bg(Color::Red), 0);
        sink.range_highlight(3..6, Style::new().bg(Color::Blue), 0);

        let lowered = LoweredDecorations::lower(sink);
        let styles = styles_at(&lowered, &[2, 3]);
        assert_eq!(styles[0].expect("first range").bg, Some(Color::Red));
        assert_eq!(styles[1].expect("second range").bg, Some(Color::Blue));
    }

    #[test]
    fn an_empty_range_highlights_nothing() {
        let mut sink = DecorationSink::default();
        sink.range_highlight(3..3, Style::new().bg(Color::Red), 0);

        let lowered = LoweredDecorations::lower(sink);
        assert_eq!(styles_at(&lowered, &[2, 3, 4]), [None, None, None]);
    }

    fn overlay_at(
        cursor: &mut OverlayCursor<'_>,
        char_idx: usize,
        chars: usize,
        width: usize,
    ) -> Option<String> {
        cursor.overlay_for(char_idx, chars, width).map(|overlay| overlay.grapheme.to_string())
    }

    #[test]
    fn an_overlay_is_handed_to_the_grapheme_it_is_anchored_in() {
        let mut sink = DecorationSink::default();
        sink.overlay(4, "b", Style::new(), 0);
        sink.overlay(1, "a", Style::new(), 0);

        let lowered = LoweredDecorations::lower(sink);
        let mut cursor = lowered.overlays();

        assert_eq!(overlay_at(&mut cursor, 0, 1, 1), None);
        assert_eq!(overlay_at(&mut cursor, 1, 1, 1).as_deref(), Some("a"));
        assert_eq!(overlay_at(&mut cursor, 2, 1, 1), None);
        // A grapheme of three chars, anchored at its second.
        assert_eq!(overlay_at(&mut cursor, 3, 3, 1).as_deref(), Some("b"));
        assert_eq!(overlay_at(&mut cursor, 6, 1, 1), None);
    }

    #[test]
    fn the_highest_priority_overlay_at_a_grapheme_wins_and_then_the_later_one() {
        let mut sink = DecorationSink::default();
        sink.overlay(0, "low", Style::new(), 0);
        sink.overlay(0, "x", Style::new(), 5);
        sink.overlay(0, "y", Style::new(), 5);
        sink.overlay(0, "z", Style::new(), 1);

        let lowered = LoweredDecorations::lower(sink);

        assert_eq!(overlay_at(&mut lowered.overlays(), 0, 1, 1).as_deref(), Some("y"));
    }

    #[test]
    fn an_overlay_is_cut_to_its_first_grapheme_and_an_empty_one_is_dropped() {
        let mut sink = DecorationSink::default();
        sink.overlay(0, "ab", Style::new(), 0);
        sink.overlay(1, "", Style::new(), 0);

        let lowered = LoweredDecorations::lower(sink);
        let mut cursor = lowered.overlays();

        assert_eq!(overlay_at(&mut cursor, 0, 1, 1).as_deref(), Some("a"));
        assert_eq!(overlay_at(&mut cursor, 1, 1, 1), None);
    }

    #[test]
    fn a_tab_or_a_line_ending_overlay_is_drawn_as_a_blank() {
        let mut sink = DecorationSink::default();
        sink.overlay(0, "\t", Style::new(), 0);
        sink.overlay(1, "\r\n", Style::new(), 0);

        let lowered = LoweredDecorations::lower(sink);
        let mut cursor = lowered.overlays();

        assert_eq!(overlay_at(&mut cursor, 0, 1, 1).as_deref(), Some(" "));
        assert_eq!(overlay_at(&mut cursor, 1, 1, 1).as_deref(), Some(" "));
    }

    #[test]
    fn an_overlay_wider_than_its_grapheme_gives_way_to_one_that_fits() {
        let mut sink = DecorationSink::default();
        sink.overlay(0, "a", Style::new(), 0);
        sink.overlay(0, "中", Style::new(), 9);

        let lowered = LoweredDecorations::lower(sink);

        assert_eq!(overlay_at(&mut lowered.overlays(), 0, 1, 1).as_deref(), Some("a"));
        assert_eq!(overlay_at(&mut lowered.overlays(), 0, 1, 2).as_deref(), Some("中"));
    }

    #[test]
    fn line_highlight_patches_low_to_high_priority() {
        let mut sink = DecorationSink::default();
        // Low priority carries the fg; high priority overrides only the bg.
        sink.line_highlight(0, Style::new().bg(Color::Blue).fg(Color::Red), 1);
        sink.line_highlight(0, Style::new().bg(Color::Green), 5);

        let lowered = LoweredDecorations::lower(sink);
        let bg = lowered.line_background(0).expect("line 0 highlighted");

        assert_eq!(bg.bg, Some(Color::Green), "higher priority bg wins");
        assert_eq!(bg.fg, Some(Color::Red), "lower priority fg preserved — patch, not replace");
        assert!(lowered.line_background(1).is_none(), "unhighlighted line has no bg");
    }

    mod scope_layer {
        use ratatui::style::Color;
        use ratatui::style::Modifier;
        use ratatui::style::Style;

        use super::super::*;

        fn theme() -> Theme {
            let toml = r##"
                "variable" = "#000001"
                "variable.parameter" = "#000002"
                "keyword" = { fg = "#000003", modifiers = ["bold"] }
                "keyword.control.import" = "#000004"
                "type" = "#000005"
                "type.builtin" = "#000006"
            "##;
            Theme::from_toml(toml::from_str(toml).expect("valid toml")).0
        }

        fn id(name: &str) -> ScopeId {
            ScopeId::intern(name)
        }

        fn fg(theme: &Theme, name: &str) -> Option<Color> {
            theme.scope_style(id(name)).and_then(|style| style.fg)
        }

        /// Draws `at` under `sink`, with `syntax` as the syntax highlighter's innermost scope.
        fn draw(sink: DecorationSink, theme: &Theme, at: usize, syntax: Option<&str>) -> Style {
            let lowered = LoweredDecorations::lower(sink);
            let innermost = syntax.map(id);
            let syntax_style = innermost
                .map_or(Style::default(), |scope| theme.scope_style(scope).unwrap_or_default());
            lowered.scope_highlights().style_for(
                at,
                innermost,
                syntax_style,
                Style::default(),
                theme,
            )
        }

        fn sink(range: Range<usize>, scope: &str, merge: ScopeMerge) -> DecorationSink {
            let mut sink = DecorationSink::default();
            sink.scope_highlight(range, id(scope), merge, 0);
            sink
        }

        #[test]
        fn a_scope_draws_where_syntax_has_nothing() {
            let theme = theme();
            let sink = sink(0..3, "keyword", ScopeMerge::Refine);

            assert_eq!(draw(sink, &theme, 1, None).fg, fg(&theme, "keyword"));
        }

        #[test]
        fn a_scope_replaces_a_syntax_highlight_it_contradicts() {
            let theme = theme();
            let sink = sink(0..3, "variable", ScopeMerge::Refine);

            let style = draw(sink, &theme, 1, Some("keyword"));
            assert_eq!(style.fg, fg(&theme, "variable"));
            assert!(!style.add_modifier.contains(Modifier::BOLD), "nothing of the keyword is kept");
        }

        #[test]
        fn a_more_specific_scope_replaces_a_broader_syntax_highlight() {
            let theme = theme();
            let sink = sink(0..3, "variable.parameter", ScopeMerge::Refine);

            assert_eq!(
                draw(sink, &theme, 1, Some("variable")).fg,
                fg(&theme, "variable.parameter")
            );
        }

        #[test]
        fn a_refining_scope_keeps_a_syntax_highlight_beneath_it() {
            let theme = theme();
            let sink = sink(0..3, "keyword", ScopeMerge::Refine);

            let style = draw(sink, &theme, 1, Some("keyword.control.import"));
            assert_eq!(style.fg, fg(&theme, "keyword.control.import"));
        }

        #[test]
        fn a_replacing_scope_draws_over_a_syntax_highlight_beneath_it() {
            let theme = theme();
            let sink = sink(0..3, "type", ScopeMerge::Replace);

            assert_eq!(draw(sink, &theme, 1, Some("type.builtin")).fg, fg(&theme, "type"));
        }

        #[test]
        fn scopes_are_compared_as_captured_not_as_the_theme_styles_them() {
            let theme = theme();
            let lowered =
                LoweredDecorations::lower(sink(0..3, "keyword.control", ScopeMerge::Refine));
            // Styled as plain `keyword`, inside an outer italic layer.
            let syntax_style = theme.get("keyword").add_modifier(Modifier::ITALIC);

            let style = lowered.scope_highlights().style_for(
                1,
                Some(id("keyword.control.repeat")),
                syntax_style,
                Style::default(),
                &theme,
            );
            assert_eq!(style, syntax_style, "the capture is beneath the scope, so it stays");
        }

        #[test]
        fn a_scope_the_theme_cannot_draw_leaves_syntax_alone() {
            let theme = theme();
            let sink = sink(0..3, "label", ScopeMerge::Replace);

            assert_eq!(draw(sink, &theme, 1, Some("keyword")).fg, fg(&theme, "keyword"));
        }

        #[test]
        fn outside_every_range_syntax_draws_unchanged() {
            let theme = theme();
            let sink = sink(2..4, "variable", ScopeMerge::Refine);
            let lowered = LoweredDecorations::lower(sink);

            let keyword = Some(id("keyword"));
            let keyword_style = theme.scope_style(id("keyword")).expect("styled");
            let mut cursor = lowered.scope_highlights();
            let styles: Vec<Style> = (1..5)
                .map(|at| cursor.style_for(at, keyword, keyword_style, Style::default(), &theme))
                .collect();
            assert_eq!(styles[0], keyword_style);
            assert_eq!(styles[1].fg, fg(&theme, "variable"));
            assert_eq!(styles[2].fg, fg(&theme, "variable"));
            assert_eq!(styles[3], keyword_style, "the range is half-open");
        }

        #[test]
        fn the_higher_priority_scope_wins_an_overlap_and_the_later_a_tie() {
            let theme = theme();
            let mut sink = DecorationSink::default();
            sink.scope_highlight(0..6, id("type"), ScopeMerge::Refine, 5);
            sink.scope_highlight(0..6, id("variable"), ScopeMerge::Refine, 0);
            sink.scope_highlight(4..6, id("keyword"), ScopeMerge::Refine, 5);

            let lowered = LoweredDecorations::lower(sink);
            let mut cursor = lowered.scope_highlights();
            let mut at =
                |pos| cursor.style_for(pos, None, Style::default(), Style::default(), &theme).fg;
            assert_eq!(at(1), fg(&theme, "type"), "higher priority");
            assert_eq!(at(5), fg(&theme, "keyword"), "equal priority, later");
        }
    }
}
