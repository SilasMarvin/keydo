//! The `DocumentFormatter` forms the bridge between the raw document text
//! and onscreen positioning. It yields the text graphemes as an iterator
//! and traverses (part) of the document text. During that traversal it
//! handles grapheme detection, softwrapping and annotations.
//! It yields `FormattedGrapheme`s and their corresponding visual coordinates.
//!
//! As both virtual text and softwrapping can insert additional lines into the document
//! it is generally not possible to find the start of the previous visual line.
//! Instead the `DocumentFormatter` starts at the last "checkpoint" (usually a linebreak)
//! called a "block" and the caller must advance it as needed.
//!
//! This is pretty much a 1:1 copy of https://github.com/helix-editor/helix/blob/master/helix-core/src/doc_formatter.rs

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::Debug;
use std::mem::replace;

use keydo_stdx::rope::RopeGraphemes;
use keydo_stdx::rope::RopeSliceExt;
use ratatui::layout::Rect;
use ropey::RopeSlice;
use unicode_segmentation::Graphemes;
use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::graphemes::Grapheme;
use crate::graphemes::GraphemeStr;
use crate::position::Position;
use crate::syntax::EditorConfigOverride;
use crate::syntax::Highlight;
use crate::syntax::SoftWrapConfigOverride;
use crate::tui::widget::document::text_annotation::TextAnnotations;

/// TODO make Highlight a u32 to reduce the size of this enum to a single word.
#[derive(Debug, Clone, Copy)]
pub enum GraphemeSource {
    Document {
        codepoints: u32,
    },
    /// Inline virtual text can not be highlighted with a `Highlight` iterator
    /// because it's not part of the document. Instead the `Highlight`
    /// is emitted right by the document formatter
    VirtualText {
        highlight: Option<Highlight>,
    },
}

impl GraphemeSource {
    /// Returns whether this grapheme is virtual inline text
    pub fn is_virtual(self) -> bool {
        matches!(self, GraphemeSource::VirtualText { .. })
    }

    pub fn is_eof(self) -> bool {
        // all doc chars except the EOF char have non-zero codepoints
        matches!(self, GraphemeSource::Document { codepoints: 0 })
    }

    pub fn doc_chars(self) -> usize {
        match self {
            GraphemeSource::Document { codepoints } => codepoints as usize,
            GraphemeSource::VirtualText { .. } => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FormattedGrapheme<'a> {
    pub raw: Grapheme<'a>,
    pub source: GraphemeSource,
    pub visual_pos: Position,
    /// Document line at the start of the grapheme
    pub line_idx: usize,
    /// Document char position at the start of the grapheme
    pub char_idx: usize,
}

impl FormattedGrapheme<'_> {
    pub fn is_virtual(&self) -> bool {
        self.source.is_virtual()
    }

    pub fn doc_chars(&self) -> usize {
        self.source.doc_chars()
    }

    pub fn is_whitespace(&self) -> bool {
        self.raw.is_whitespace()
    }

    pub fn width(&self) -> usize {
        self.raw.width()
    }

    pub fn is_word_boundary(&self) -> bool {
        self.raw.is_word_boundary()
    }
}

#[derive(Debug, Clone)]
struct GraphemeWithSource<'a> {
    grapheme: Grapheme<'a>,
    source: GraphemeSource,
}

impl<'a> GraphemeWithSource<'a> {
    fn new(
        g: GraphemeStr<'a>,
        visual_x: usize,
        tab_width: u16,
        source: GraphemeSource,
    ) -> GraphemeWithSource<'a> {
        GraphemeWithSource { grapheme: Grapheme::new(g, visual_x, tab_width), source }
    }
    fn placeholder() -> Self {
        GraphemeWithSource {
            grapheme: Grapheme::Other { g: " ".into() },
            source: GraphemeSource::Document { codepoints: 0 },
        }
    }

    fn doc_chars(&self) -> usize {
        self.source.doc_chars()
    }

    fn is_whitespace(&self) -> bool {
        self.grapheme.is_whitespace()
    }

    fn is_newline(&self) -> bool {
        matches!(self.grapheme, Grapheme::Newline)
    }

    fn is_eof(&self) -> bool {
        self.source.is_eof()
    }

    fn width(&self) -> usize {
        self.grapheme.width()
    }

    fn is_word_boundary(&self) -> bool {
        self.grapheme.is_word_boundary()
    }
}

#[derive(Debug, Clone)]
pub struct TextFormat {
    pub soft_wrap: bool,
    pub tab_width: u16,
    pub max_wrap: u16,
    pub max_indent_retain: u16,
    pub wrap_indicator: Box<str>,
    pub wrap_indicator_highlight: Option<Highlight>,
    pub viewport_width: u16,
    pub soft_wrap_at_text_width: bool,
}

// test implementation is basically only used for testing or when softwrap is always disabled
impl Default for TextFormat {
    fn default() -> Self {
        TextFormat {
            soft_wrap: false,
            tab_width: 4,
            max_wrap: 3,
            max_indent_retain: 4,
            wrap_indicator: Box::from(" "),
            viewport_width: 17,
            wrap_indicator_highlight: None,
            soft_wrap_at_text_width: false,
        }
    }
}

impl TextFormat {
    /// [`TextFormat::from_config`] for a buffer, applying the buffer
    /// language's editor-config overrides on top of the global config.
    /// All viewport layout for a buffer must go through here so every
    /// call site agrees on the override.
    pub fn for_buffer(
        buffer: &Buffer,
        config: &EditorConfig,
        viewport_width: u16,
        wrap_indicator_highlight: Option<Highlight>,
    ) -> Self {
        let language_config = buffer.language.as_ref().map(|state| &state.config.editor);
        Self::from_config(config, language_config, viewport_width, wrap_indicator_highlight)
    }

    /// [`Self::for_buffer`] when `last_area` is `Some`, else [`Self::default`].
    /// All viewport-aware editor operations go through this so the
    /// pre-render fallback is in one place.
    pub fn for_buffer_or_default(
        buffer: &Buffer,
        config: &EditorConfig,
        last_area: Option<Rect>,
    ) -> Self {
        match last_area {
            Some(area) => Self::for_buffer(buffer, config, area.width, None),
            None => Self::default(),
        }
    }

    pub fn from_config(
        config: &EditorConfig,
        language_config: Option<&EditorConfigOverride>,
        viewport_width: u16,
        wrap_indicator_highlight: Option<Highlight>,
    ) -> Self {
        let mut viewport_width = viewport_width.max(1);
        let text_width = language_config
            .and_then(|config| config.text_width)
            .unwrap_or(config.text_width)
            .max(1);

        let mut soft_wrap_at_text_width = language_config
            .and_then(|config| config.soft_wrap.as_ref())
            .and_then(|soft_wrap| soft_wrap.wrap_at_text_width)
            .unwrap_or(config.soft_wrap.wrap_at_text_width);
        if soft_wrap_at_text_width {
            if text_width >= viewport_width {
                soft_wrap_at_text_width = false;
            } else {
                viewport_width = text_width;
            }
        }

        let soft_wrap_override = language_config.and_then(|config| config.soft_wrap.as_ref());
        let enable_soft_wrap =
            soft_wrap_override_value(soft_wrap_override, |soft_wrap| soft_wrap.enable)
                .unwrap_or(config.soft_wrap.enable);
        let max_wrap = soft_wrap_override_value(soft_wrap_override, |soft_wrap| soft_wrap.max_wrap)
            .unwrap_or(config.soft_wrap.max_wrap);
        let max_indent_retain =
            soft_wrap_override_value(soft_wrap_override, |soft_wrap| soft_wrap.max_indent_retain)
                .unwrap_or(config.soft_wrap.max_indent_retain);
        let wrap_indicator = soft_wrap_override
            .and_then(|soft_wrap| soft_wrap.wrap_indicator.as_deref())
            .unwrap_or(config.soft_wrap.wrap_indicator.as_str());

        TextFormat {
            soft_wrap: enable_soft_wrap && viewport_width > 10,
            tab_width: language_config
                .and_then(|config| config.tab_width)
                .unwrap_or(config.indent_width)
                .max(1),
            max_wrap: max_wrap.min(viewport_width / 4),
            max_indent_retain: max_indent_retain.min(((viewport_width as u32 * 2) / 5) as u16),
            wrap_indicator: wrap_indicator.into(),
            wrap_indicator_highlight,
            viewport_width,
            soft_wrap_at_text_width,
        }
    }
}

fn soft_wrap_override_value<T>(
    override_config: Option<&SoftWrapConfigOverride>,
    getter: impl FnOnce(&SoftWrapConfigOverride) -> Option<T>,
) -> Option<T> {
    override_config.and_then(getter)
}

#[derive(Debug)]
pub struct DocumentFormatter<'t> {
    text_fmt: &'t TextFormat,
    annotations: &'t TextAnnotations<'t>,

    /// The visual position at the end of the last yielded word boundary
    visual_pos: Position,
    graphemes: RopeGraphemes<'t>,
    /// The character pos of the `graphemes` iter used for inserting annotations
    char_pos: usize,
    /// The line pos of the `graphemes` iter used for inserting annotations
    line_pos: usize,
    exhausted: bool,

    inline_annotation_graphemes: Option<(Graphemes<'t>, Option<Highlight>)>,

    // softwrap specific
    /// The indentation of the current line
    /// Is set to `None` if the indentation level is not yet known
    /// because no non-whitespace graphemes have been encountered yet
    indent_level: Option<usize>,
    /// In case a long word needs to be split a single grapheme might need to be wrapped
    /// while the rest of the word stays on the same line
    peeked_grapheme: Option<GraphemeWithSource<'t>>,
    /// A first-in first-out (fifo) buffer for the Graphemes of any given word
    word_buf: Vec<GraphemeWithSource<'t>>,
    /// The index of the next grapheme that will be yielded from the `word_buf`
    word_i: usize,
}

impl<'t> DocumentFormatter<'t> {
    /// Creates a new formatter at the last block before `char_idx`.
    /// A block is a chunk which always ends with a linebreak.
    /// This is usually just a normal line break.
    /// However very long lines are always wrapped at constant intervals that can be cheaply
    /// calculated to avoid pathological behaviour.
    pub fn new_at_prev_checkpoint(
        text: RopeSlice<'t>,
        text_fmt: &'t TextFormat,
        annotations: &'t TextAnnotations,
        char_idx: usize,
    ) -> Self {
        // TODO divide long lines into blocks to avoid bad performance for long lines
        let block_line_idx = text.char_to_line(char_idx.min(text.len_chars()));
        let block_char_idx = text.line_to_char(block_line_idx);
        annotations.reset_pos(block_char_idx);

        DocumentFormatter {
            text_fmt,
            annotations,
            visual_pos: Position::new(0, 0),
            graphemes: text.slice(block_char_idx..).graphemes(),
            char_pos: block_char_idx,
            exhausted: false,
            indent_level: None,
            peeked_grapheme: None,
            word_buf: Vec::with_capacity(64),
            word_i: 0,
            line_pos: block_line_idx,
            inline_annotation_graphemes: None,
        }
    }

    fn next_inline_annotation_grapheme(
        &mut self,
        char_pos: usize,
    ) -> Option<(&'t str, Option<Highlight>)> {
        loop {
            if let Some(&mut (ref mut annotation, highlight)) =
                self.inline_annotation_graphemes.as_mut()
            {
                if let Some(grapheme) = annotation.next() {
                    return Some((grapheme, highlight));
                }
            }

            if let Some((annotation, highlight)) =
                self.annotations.next_inline_annotation_at(char_pos)
            {
                self.inline_annotation_graphemes =
                    Some((UnicodeSegmentation::graphemes(&*annotation.text, true), highlight))
            } else {
                return None;
            }
        }
    }

    fn advance_grapheme(&mut self, col: usize, char_pos: usize) -> Option<GraphemeWithSource<'t>> {
        let (grapheme, source) =
            if let Some((grapheme, highlight)) = self.next_inline_annotation_grapheme(char_pos) {
                (grapheme.into(), GraphemeSource::VirtualText { highlight })
            } else if let Some(grapheme) = self.graphemes.next() {
                let codepoints = grapheme.len_chars() as u32;

                let overlay = self.annotations.overlay_at(char_pos);
                let grapheme = match overlay {
                    Some((overlay, _)) => overlay.grapheme.as_str().into(),
                    None => Cow::from(grapheme).into(),
                };

                (grapheme, GraphemeSource::Document { codepoints })
            } else {
                if self.exhausted {
                    return None;
                }
                self.exhausted = true;
                // EOF grapheme is required for rendering
                // and correct position computations
                return Some(GraphemeWithSource {
                    grapheme: Grapheme::Other { g: " ".into() },
                    source: GraphemeSource::Document { codepoints: 0 },
                });
            };

        let grapheme = GraphemeWithSource::new(grapheme, col, self.text_fmt.tab_width, source);

        Some(grapheme)
    }

    /// Move a word to the next visual line
    fn wrap_word(&mut self) -> usize {
        // softwrap this word to the next line
        let indent_carry_over = if let Some(indent) = self.indent_level {
            if indent as u16 <= self.text_fmt.max_indent_retain { indent as u16 } else { 0 }
        } else {
            // ensure the indent stays 0
            self.indent_level = Some(0);
            0
        };

        let virtual_lines =
            self.annotations.virtual_lines_at(self.char_pos, self.visual_pos, self.line_pos);
        self.visual_pos.col = indent_carry_over as usize;
        self.visual_pos.row += 1 + virtual_lines;
        let mut i = 0;
        let mut word_width = 0;
        let wrap_indicator = UnicodeSegmentation::graphemes(&*self.text_fmt.wrap_indicator, true)
            .map(|g| {
                i += 1;
                let grapheme = GraphemeWithSource::new(
                    g.into(),
                    self.visual_pos.col + word_width,
                    self.text_fmt.tab_width,
                    GraphemeSource::VirtualText {
                        highlight: self.text_fmt.wrap_indicator_highlight,
                    },
                );
                word_width += grapheme.width();
                grapheme
            });
        self.word_buf.splice(0..0, wrap_indicator);

        for grapheme in &mut self.word_buf[i..] {
            let visual_x = self.visual_pos.col + word_width;
            grapheme.grapheme.change_position(visual_x, self.text_fmt.tab_width);
            word_width += grapheme.width();
        }
        if let Some(grapheme) = &mut self.peeked_grapheme {
            let visual_x = self.visual_pos.col + word_width;
            grapheme.grapheme.change_position(visual_x, self.text_fmt.tab_width);
        }
        word_width
    }

    fn peek_grapheme(&mut self, col: usize, char_pos: usize) -> Option<&GraphemeWithSource<'t>> {
        if self.peeked_grapheme.is_none() {
            self.peeked_grapheme = self.advance_grapheme(col, char_pos);
        }
        self.peeked_grapheme.as_ref()
    }

    fn next_grapheme(&mut self, col: usize, char_pos: usize) -> Option<GraphemeWithSource<'t>> {
        self.peek_grapheme(col, char_pos);
        self.peeked_grapheme.take()
    }

    fn advance_to_next_word(&mut self) {
        self.word_buf.clear();
        let mut word_width = 0;
        let mut word_chars = 0;

        if self.exhausted {
            return;
        }

        loop {
            let mut col = self.visual_pos.col + word_width;
            let char_pos = self.char_pos + word_chars;
            match col.cmp(&(self.text_fmt.viewport_width as usize)) {
                // The EOF char and newline chars are always selectable in helix. That means
                // that wrapping happens "too-early" if a word fits a line perfectly. This
                // is intentional so that all selectable graphemes are always visible (and
                // therefore the cursor never disappears). However if the user manually set a
                // lower softwrap width then this is undesirable. Just increasing the viewport-
                // width by one doesn't work because if a line is wrapped multiple times then
                // some words may extend past the specified width.
                //
                // So we special case a word that ends exactly at line bounds and is followed
                // by a newline/eof character here.
                Ordering::Equal
                    if self.text_fmt.soft_wrap_at_text_width
                        && self
                            .peek_grapheme(col, char_pos)
                            .is_some_and(|grapheme| grapheme.is_newline() || grapheme.is_eof()) => {
                }
                Ordering::Equal if word_width > self.text_fmt.max_wrap as usize => return,
                Ordering::Greater if word_width > self.text_fmt.max_wrap as usize => {
                    self.peeked_grapheme = self.word_buf.pop();
                    return;
                }
                Ordering::Equal | Ordering::Greater => {
                    word_width = self.wrap_word();
                    col = self.visual_pos.col + word_width;
                }
                Ordering::Less => (),
            }

            let Some(grapheme) = self.next_grapheme(col, char_pos) else {
                return;
            };
            word_chars += grapheme.doc_chars();

            // Track indentation
            if !grapheme.is_whitespace() && self.indent_level.is_none() {
                self.indent_level = Some(self.visual_pos.col);
            } else if grapheme.grapheme == Grapheme::Newline {
                self.indent_level = None;
            }

            let is_word_boundary = grapheme.is_word_boundary();
            word_width += grapheme.width();
            self.word_buf.push(grapheme);

            if is_word_boundary {
                return;
            }
        }
    }

    /// returns the char index at the end of the last yielded grapheme
    pub fn next_char_pos(&self) -> usize {
        self.char_pos
    }
    /// returns the visual position at the end of the last yielded grapheme
    pub fn next_visual_pos(&self) -> Position {
        self.visual_pos
    }
}

impl<'t> Iterator for DocumentFormatter<'t> {
    type Item = FormattedGrapheme<'t>;

    fn next(&mut self) -> Option<Self::Item> {
        let grapheme = if self.text_fmt.soft_wrap {
            if self.word_i >= self.word_buf.len() {
                self.advance_to_next_word();
                self.word_i = 0;
            }
            let grapheme =
                replace(self.word_buf.get_mut(self.word_i)?, GraphemeWithSource::placeholder());
            self.word_i += 1;
            grapheme
        } else {
            self.advance_grapheme(self.visual_pos.col, self.char_pos)?
        };

        let grapheme = FormattedGrapheme {
            raw: grapheme.grapheme,
            source: grapheme.source,
            visual_pos: self.visual_pos,
            line_idx: self.line_pos,
            char_idx: self.char_pos,
        };

        self.char_pos += grapheme.doc_chars();
        if !grapheme.is_virtual() {
            self.annotations.process_virtual_text_anchors(&grapheme);
        }
        if grapheme.raw == Grapheme::Newline {
            // move to end of newline char
            self.visual_pos.col += 1;
            let virtual_lines =
                self.annotations.virtual_lines_at(self.char_pos, self.visual_pos, self.line_pos);
            self.visual_pos.row += 1 + virtual_lines;
            self.visual_pos.col = 0;
            if !grapheme.is_virtual() {
                self.line_pos += 1;
            }
        } else {
            self.visual_pos.col += grapheme.width();
        }
        Some(grapheme)
    }
}

#[cfg(test)]
mod tests {
    use crate::config::EditorConfig;
    use crate::syntax::EditorConfigOverride;
    use crate::syntax::SoftWrapConfigOverride;
    use crate::tui::widget::document::formatter::DocumentFormatter;
    use crate::tui::widget::document::formatter::TextFormat;
    use crate::tui::widget::document::text_annotation::InlineAnnotation;
    use crate::tui::widget::document::text_annotation::Overlay;
    use crate::tui::widget::document::text_annotation::TextAnnotations;

    impl TextFormat {
        fn new_test(softwrap: bool) -> Self {
            TextFormat {
                soft_wrap: softwrap,
                tab_width: 2,
                max_wrap: 3,
                max_indent_retain: 4,
                wrap_indicator: ".".into(),
                wrap_indicator_highlight: None,
                // use a prime number to allow lining up too often with repeat
                viewport_width: 17,
                soft_wrap_at_text_width: false,
            }
        }
    }

    impl<'t> DocumentFormatter<'t> {
        fn collect_to_str(&mut self) -> String {
            use std::fmt::Write;
            let mut res = String::new();
            let viewport_width = self.text_fmt.viewport_width;
            let soft_wrap_at_text_width = self.text_fmt.soft_wrap_at_text_width;
            let mut line = 0;

            for grapheme in self {
                if grapheme.visual_pos.row != line {
                    line += 1;
                    assert_eq!(grapheme.visual_pos.row, line);
                    write!(res, "\n{}", ".".repeat(grapheme.visual_pos.col)).unwrap();
                }
                if !soft_wrap_at_text_width {
                    assert!(
                        grapheme.visual_pos.col <= viewport_width as usize,
                        "softwrapped failed {}<={viewport_width}",
                        grapheme.visual_pos.col
                    );
                }
                write!(res, "{}", grapheme.raw).unwrap();
            }

            res
        }
    }

    fn softwrap_text(text: &str) -> String {
        DocumentFormatter::new_at_prev_checkpoint(
            text.into(),
            &TextFormat::new_test(true),
            &TextAnnotations::default(),
            0,
        )
        .collect_to_str()
    }

    #[test]
    fn basic_softwrap() {
        assert_eq!(
            softwrap_text(&"foo ".repeat(10)),
            "foo foo foo foo \n.foo foo foo foo \n.foo foo  "
        );
        assert_eq!(
            softwrap_text(&"fooo ".repeat(10)),
            "fooo fooo fooo \n.fooo fooo fooo \n.fooo fooo fooo \n.fooo  "
        );

        // check that we don't wrap unnecessarily
        assert_eq!(softwrap_text("\t\txxxx1xxxx2xx\n"), "    xxxx1xxxx2xx \n ");
    }

    #[test]
    fn softwrap_indentation() {
        assert_eq!(
            softwrap_text("\t\tfoo1 foo2 foo3 foo4 foo5 foo6\n"),
            "    foo1 foo2 \n.....foo3 foo4 \n.....foo5 foo6 \n "
        );
        assert_eq!(
            softwrap_text("\t\t\tfoo1 foo2 foo3 foo4 foo5 foo6\n"),
            "      foo1 foo2 \n.foo3 foo4 foo5 \n.foo6 \n "
        );
    }

    #[test]
    fn long_word_softwrap() {
        assert_eq!(
            softwrap_text("\t\txxxx1xxxx2xxxx3xxxx4xxxx5xxxx6xxxx7xxxx8xxxx9xxx\n"),
            "    xxxx1xxxx2xxx\n.....x3xxxx4xxxx5\n.....xxxx6xxxx7xx\n.....xx8xxxx9xxx \n "
        );
        assert_eq!(softwrap_text("xxxxxxxx1xxxx2xxx\n"), "xxxxxxxx1xxxx2xxx\n. \n ");
        assert_eq!(
            softwrap_text("\t\txxxx1xxxx 2xxxx3xxxx4xxxx5xxxx6xxxx7xxxx8xxxx9xxx\n"),
            "    xxxx1xxxx \n.....2xxxx3xxxx4x\n.....xxx5xxxx6xxx\n.....x7xxxx8xxxx9\n.....xxx \n "
        );
        assert_eq!(
            softwrap_text("\t\txxxx1xxx 2xxxx3xxxx4xxxx5xxxx6xxxx7xxxx8xxxx9xxx\n"),
            "    xxxx1xxx 2xxx\n.....x3xxxx4xxxx5\n.....xxxx6xxxx7xx\n.....xx8xxxx9xxx \n "
        );
    }

    #[test]
    fn softwrap_multichar_grapheme() {
        assert_eq!(softwrap_text("xxxx xxxx xxx a\u{0301}bc\n"), "xxxx xxxx xxx \n.ábc \n ")
    }

    fn softwrap_text_at_text_width(text: &str) -> String {
        let mut text_fmt = TextFormat::new_test(true);
        text_fmt.soft_wrap_at_text_width = true;
        let annotations = TextAnnotations::default();
        let mut formatter =
            DocumentFormatter::new_at_prev_checkpoint(text.into(), &text_fmt, &annotations, 0);
        formatter.collect_to_str()
    }
    #[test]
    fn long_word_softwrap_text_width() {
        assert_eq!(
            softwrap_text_at_text_width("xxxxxxxx1xxxx2xxx\nxxxxxxxx1xxxx2xxx"),
            "xxxxxxxx1xxxx2xxx \nxxxxxxxx1xxxx2xxx "
        );
    }

    fn overlay_text(text: &str, char_pos: usize, softwrap: bool, overlays: &[Overlay]) -> String {
        DocumentFormatter::new_at_prev_checkpoint(
            text.into(),
            &TextFormat::new_test(softwrap),
            TextAnnotations::default().add_overlay(overlays, None),
            char_pos,
        )
        .collect_to_str()
    }

    #[test]
    fn overlay() {
        assert_eq!(
            overlay_text("foobar", 0, false, &[Overlay::new(0, "X"), Overlay::new(2, "\t")],),
            "Xo  bar "
        );
        assert_eq!(
            overlay_text(
                &"foo ".repeat(10),
                0,
                true,
                &[Overlay::new(2, "\t"), Overlay::new(5, "\t"), Overlay::new(16, "X"),]
            ),
            "fo   f  o foo \n.foo Xoo foo foo \n.foo foo foo  "
        );
    }

    fn annotate_text(text: &str, softwrap: bool, annotations: &[InlineAnnotation]) -> String {
        DocumentFormatter::new_at_prev_checkpoint(
            text.into(),
            &TextFormat::new_test(softwrap),
            TextAnnotations::default().add_inline_annotations(annotations, None),
            0,
        )
        .collect_to_str()
    }

    #[test]
    fn annotation() {
        assert_eq!(annotate_text("bar", false, &[InlineAnnotation::new(0, "foo")]), "foobar ");
        assert_eq!(
            annotate_text(&"foo ".repeat(10), true, &[InlineAnnotation::new(0, "foo ")]),
            "foo foo foo foo \n.foo foo foo foo \n.foo foo foo  "
        );
    }

    #[test]
    fn annotation_and_overlay() {
        let annotations = [InlineAnnotation { char_idx: 0, text: "fooo".into() }];
        let overlay = [Overlay { char_idx: 0, grapheme: "\t".into() }];
        assert_eq!(
            DocumentFormatter::new_at_prev_checkpoint(
                "bbar".into(),
                &TextFormat::new_test(false),
                TextAnnotations::default()
                    .add_inline_annotations(annotations.as_slice(), None)
                    .add_overlay(overlay.as_slice(), None),
                0,
            )
            .collect_to_str(),
            "fooo  bar "
        );
    }

    #[test]
    fn from_config_applies_language_overrides() {
        let config = EditorConfig::default();
        let fmt = TextFormat::from_config(&config, None, 80, None);
        assert!(!fmt.soft_wrap);
        assert_eq!(fmt.tab_width, config.indent_width);

        let language_config = EditorConfigOverride {
            tab_width: Some(2),
            soft_wrap: Some(SoftWrapConfigOverride { enable: Some(true), ..Default::default() }),
            ..Default::default()
        };
        let fmt = TextFormat::from_config(&config, Some(&language_config), 80, None);
        assert!(fmt.soft_wrap);
        assert_eq!(fmt.tab_width, 2);
    }
}
