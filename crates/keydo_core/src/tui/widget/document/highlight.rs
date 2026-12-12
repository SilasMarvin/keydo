//! Reusable syntax highlighting: walk the editor's highlighter and turn a parsed
//! document into styled spans.

use std::ops::Range;

use keydo_stdx::rope::RopeSliceExt;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;
use ropey::RopeSlice;

use crate::line_ending;
use crate::syntax::HighlightEvent;
use crate::syntax::Highlighter;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;
use crate::syntax::scope::ScopeId;
use crate::theme::Theme;

/// Tracks the running syntax style while walking a document's highlight events.
pub(crate) struct SyntaxHighlighter<'h, 'r, 't> {
    inner: Option<Highlighter<'h>>,
    text: RopeSlice<'r>,
    /// The character index of the next highlight event, or `usize::MAX` if the highlighter is
    /// finished.
    pub(crate) pos: usize,
    theme: &'t Theme,
    text_style: Style,
    pub(crate) style: Style,
    /// The scope of the most deeply nested highlight in `style`, if any.
    pub(crate) innermost: Option<ScopeId>,
}

impl<'h, 'r, 't> SyntaxHighlighter<'h, 'r, 't> {
    pub(crate) fn new(
        inner: Option<Highlighter<'h>>,
        text: RopeSlice<'r>,
        theme: &'t Theme,
        text_style: Style,
    ) -> Self {
        let mut highlighter =
            Self { inner, text, pos: 0, theme, style: text_style, text_style, innermost: None };
        highlighter.update_pos();
        highlighter
    }

    fn update_pos(&mut self) {
        self.pos = self
            .inner
            .as_ref()
            .and_then(|highlighter| {
                let next_byte_idx = highlighter.next_event_offset();
                (next_byte_idx != u32::MAX).then(|| {
                    self.text.byte_to_char(self.text.ceil_char_boundary(next_byte_idx as usize))
                })
            })
            .unwrap_or(usize::MAX);
    }

    pub(crate) fn advance(&mut self) {
        let Some(highlighter) = self.inner.as_mut() else {
            return;
        };

        let (event, highlights) = highlighter.advance();
        let base = match event {
            HighlightEvent::Refresh => self.text_style,
            HighlightEvent::Push => self.style,
        };

        self.style =
            highlights.fold(base, |acc, highlight| acc.patch(self.theme.highlight(highlight)));
        self.innermost = highlighter.active_highlights().next_back().and_then(ScopeId::of);
        self.update_pos();
    }
}

/// Highlight `lines` of a parsed document into styled ratatui [`Line`]s.
pub fn highlight_lines(
    text: RopeSlice,
    syntax: Option<&Syntax>,
    loader: &LanguageRegistry,
    theme: &Theme,
    lines: Range<usize>,
    base: Style,
) -> Vec<Line<'static>> {
    let len_lines = text.len_lines();
    let start_line = lines.start.min(len_lines);
    let end_line = lines.end.min(len_lines);
    if start_line >= end_line {
        return Vec::new();
    }

    let start_char = text.line_to_char(start_line);
    let end_char = text.line_to_char(end_line);
    let byte_range = text.char_to_byte(start_char) as u32..text.char_to_byte(end_char) as u32;

    let highlighter = syntax.map(|syntax| syntax.highlighter(text, loader, byte_range));
    let mut hl = SyntaxHighlighter::new(highlighter, text, theme, base);

    let mut out = Vec::new();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_style = base;

    // Walk ropey's line index instead of scanning for '\n'. Ropey also breaks on
    // CRLF/CR/VT/FF/NEL/LS/PS, and callers index what we return by document line.
    for line_idx in start_line..end_line {
        let line_start = text.line_to_char(line_idx);
        let content_end = line_ending::line_end_char_index(&text, line_idx);
        let mut chars = text.chars_at(line_start);
        for char_idx in line_start..content_end {
            while char_idx >= hl.pos {
                hl.advance();
            }
            let ch = chars.next().expect("char within line");
            if hl.style != run_style {
                push_run(&mut spans, &mut run, run_style);
            }
            run_style = hl.style;
            run.push(ch);
        }
        push_run(&mut spans, &mut run, run_style);
        out.push(Line::from(std::mem::take(&mut spans)));
    }
    out
}

/// Flush the accumulated run into a span, if non-empty.
fn push_run(spans: &mut Vec<Span<'static>>, run: &mut String, style: Style) {
    if !run.is_empty() {
        spans.push(Span::styled(std::mem::take(run), style));
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;
    use ropey::Rope;

    use super::*;

    #[test]
    fn one_line_per_doc_line_without_syntax() {
        let rope = Rope::from_str("alpha\nbeta\ngamma\n");
        let base = Style::new().fg(Color::White);
        let lines = highlight_lines(
            rope.slice(..),
            None,
            &LanguageRegistry::default(),
            &Theme::default(),
            0..3,
            base,
        );

        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "alpha");
        assert_eq!(lines[1].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "beta");
        assert_eq!(lines[2].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "gamma");
        assert_eq!(lines[0].spans[0].style.fg, Some(Color::White), "base fg applied");
    }

    #[test]
    fn emits_only_the_requested_range() {
        let rope = Rope::from_str("one\ntwo\nthree\nfour\n");
        let lines = highlight_lines(
            rope.slice(..),
            None,
            &LanguageRegistry::default(),
            &Theme::default(),
            1..3,
            Style::default(),
        );

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "two");
        assert_eq!(lines[1].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "three");
    }

    #[test]
    fn final_line_without_trailing_newline() {
        let rope = Rope::from_str("first\nlast");
        let lines = highlight_lines(
            rope.slice(..),
            None,
            &LanguageRegistry::default(),
            &Theme::default(),
            0..2,
            Style::default(),
        );

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].spans.iter().map(|s| s.content.as_ref()).collect::<String>(), "last");
    }

    #[test]
    fn splits_on_every_line_ending_ropey_recognizes() {
        // LF, CR and CRLF break; VT, FF, NEL, LS and PS are ordinary characters and stay
        // inside their line.
        let rope = Rope::from_str("crlf\r\nff\u{000C}cr\rls\u{2028}lf\n");
        assert_eq!(rope.len_lines(), 4);
        let lines = highlight_lines(
            rope.slice(..),
            None,
            &LanguageRegistry::default(),
            &Theme::default(),
            0..3,
            Style::default(),
        );

        let content: Vec<String> =
            lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(
            content,
            ["crlf", "ff\u{000C}cr", "ls\u{2028}lf"],
            "one line per break, no stray CR"
        );
    }

    #[test]
    #[allow(clippy::reversed_empty_ranges, reason = "the inverted range is the point")]
    fn empty_and_inverted_ranges_yield_nothing() {
        let rope = Rope::from_str("a\nb\n");
        let slice = rope.slice(..);
        let loader = LanguageRegistry::default();
        let theme = Theme::default();
        assert!(highlight_lines(slice, None, &loader, &theme, 1..1, Style::default()).is_empty());
        assert!(highlight_lines(slice, None, &loader, &theme, 5..2, Style::default()).is_empty());
    }
}
