//! The decoration seam: a pull-provider registry plugins use to paint over the text render.
//!
//! A provider is registered once (mirroring [`GlobalGutterRegistry`]) and called
//! synchronously during render, after the view has settled where it sits. It reads state from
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

use crate::buffer::BufferId;
use crate::config::EditorConfig;
use crate::extensions::Extensions;
use crate::mark::store::MarkStore;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::syntax::Language;
use crate::syntax::Syntax;
use crate::theme::Theme;

/// A plugin-registered painter over the text render. Called synchronously each frame.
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

/// Declarative, owned items emitted by a provider. One Vec per kind; the host lowers.
#[derive(Default)]
pub struct DecorationSink {
    pub line_highlights: Vec<LineHighlight>,
}

impl DecorationSink {
    /// A full-width background highlight over `doc_line`.
    pub fn line_highlight(&mut self, doc_line: usize, style: Style, priority: i32) {
        self.line_highlights.push(LineHighlight { doc_line, style, priority });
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

/// Frame-owned, lowered decorations.
#[derive(Default)]
pub struct LoweredDecorations {
    /// Doc line → priority-merged background style. Painted full-width under the line's
    /// glyphs; the text draw patches its own fg (and any bg) on top.
    line_bg: HashMap<usize, Style>,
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

        Self { line_bg }
    }

    /// The priority-merged background style for `doc_line`, if any provider highlighted it.
    pub fn line_background(&self, doc_line: usize) -> Option<Style> {
        self.line_bg.get(&doc_line).copied()
    }
}

#[cfg(test)]
mod tests {
    use ratatui::buffer::Buffer as RBuffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;

    use super::*;
    use crate::config::EditorConfig;
    use crate::graphemes::Grapheme;
    use crate::position::Position;
    use crate::tui::widget::document::text_renderer::TextRenderer;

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
