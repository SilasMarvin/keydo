//! A panel of server prose, as completion, hover and signature help all draw theirs: a signature
//! in code opening it, ruled off from the documentation, in a frame that scrolls.

use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::syntax::Syntax;
use keydo_core::theme::Theme;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::document::highlight::highlight_lines;
use ropey::Rope;
use ropey::RopeSlice;

use crate::ui::markdown;
use crate::ui::markdown::Header;
use crate::ui::markdown::Highlight;
use crate::ui::markdown::Prose;
use crate::ui::markdown::Styles;
use crate::ui::panel;
use crate::ui::panel::BORDER;
use crate::ui::panel::PADDING;

/// The columns a panel's frame takes around its text.
const CHROME: u16 = 2 * (BORDER + PADDING);

/// What a panel of prose shows: a header in code over markdown.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Docs<'a> {
    pub header: Option<Header<'a>>,
    pub markdown: &'a str,
}

impl Docs<'_> {
    /// Whether there is nothing to show.
    pub(crate) fn is_empty(&self) -> bool {
        let header = self.header.is_some_and(|header| !header.code.trim().is_empty());
        !header && self.markdown.trim().is_empty()
    }

    /// Laid out `width` columns wide, or unwrapped, for measuring.
    pub(crate) fn measured(&self, width: Option<u16>) -> Prose {
        markdown::lines(self.header, self.markdown, width, &Styles::default(), &markdown::plain)
    }

    /// How wide a panel is to show the longest line whole.
    pub(crate) fn wanted_width(&self) -> u16 {
        let longest = self.measured(None).lines.iter().map(Line::width).max().unwrap_or(0);
        u16::try_from(longest).unwrap_or(u16::MAX).saturating_add(CHROME)
    }

    /// How tall a panel `width` wide is to show at most `rows` lines, ending on neither a blank
    /// line nor a heading, or `0` with nothing to show.
    pub(crate) fn height(&self, width: u16, rows: u16) -> u16 {
        framed(&self.measured(Some(width.saturating_sub(CHROME))), usize::from(rows))
    }

    /// How tall a panel `width` wide is to show the header and at most `rows` of what follows.
    pub(crate) fn height_under_header(&self, width: u16, rows: u16) -> u16 {
        let prose = self.measured(Some(width.saturating_sub(CHROME)));
        let limit = match prose.header {
            0 => prose.lines.len(),
            header => header + usize::from(rows),
        };
        framed(&prose, limit)
    }

    /// Draws them framed in `area`, from where `scroll` left them, or from their top with no
    /// scrollbar when they do not scroll.
    pub(crate) fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
        highlight: &Highlight,
        scroll: Option<&mut Scroll>,
    ) {
        let text = panel::text_area(area);
        let styles = Styles::of(theme);
        let prose =
            markdown::lines(self.header, self.markdown, Some(text.width), &styles, highlight);
        let count = u16::try_from(prose.lines.len()).unwrap_or(u16::MAX);
        panel::frame(theme).render(area, buf);
        let top = scroll.map_or(0, |scroll| {
            scroll.drawn = (text.height, count);
            scroll.top = scroll.top.min(count.saturating_sub(text.height));
            panel::scrollbar(area, buf, theme, count, scroll.top);
            scroll.top
        });
        Paragraph::new(prose.lines).scroll((top, 0)).render(text, buf);
    }
}

/// The height of a frame around at most `rows` of `prose`, or `0` with nothing to show.
fn framed(prose: &Prose, rows: usize) -> u16 {
    let shown = u16::try_from(prose.fitting(rows)).unwrap_or(u16::MAX);
    if shown == 0 { 0 } else { shown + 2 * BORDER }
}

/// Highlights code in a language named as a fence names it, with the grammars and theme `ctx`
/// draws with.
pub(crate) fn highlighter<'a>(
    ctx: &'a ViewContext,
) -> impl Fn(Option<&str>, &str) -> Option<Vec<Line<'static>>> + 'a {
    let runtime = ctx.runtime();
    let (loader, theme) = (runtime.syntax_loader(), runtime.theme());
    move |language, code| {
        let name = language?;
        let language = loader
            .language_for_name(name)
            .or_else(|| loader.language_for_match(RopeSlice::from(name)))?;
        let rope = Rope::from_str(code);
        let syntax = Syntax::new(rope.slice(..), language, loader).ok()?;
        let lines = 0..rope.len_lines();
        Some(highlight_lines(rope.slice(..), Some(&syntax), loader, theme, lines, Style::new()))
    }
}

/// Where a panel of prose is scrolled to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scroll {
    /// The first line drawn.
    pub top: u16,
    /// How many lines the last draw had room for, and how many there were.
    pub drawn: (u16, u16),
}

impl Scroll {
    /// Moves half the height drawn, no further than the last line reaching the bottom.
    pub(crate) fn by_half(&mut self, down: bool) {
        self.top = panel::scrolled_by_half(self.top, self.drawn, down);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs<'a>(header: Option<&'a str>, markdown: &'a str) -> Docs<'a> {
        Docs { header: header.map(|code| Header { code, language: None }), markdown }
    }

    #[test]
    fn nothing_to_show_is_empty() {
        assert!(docs(Some("  "), "\n").is_empty());
        assert!(!docs(None, "Text.").is_empty());
        assert!(!docs(Some("fn a()"), "").is_empty());
    }

    #[test]
    fn a_panel_is_as_wide_as_its_longest_line_and_its_frame() {
        assert_eq!(docs(None, "one\n\nthree").wanted_width(), 5 + CHROME);
    }

    #[test]
    fn under_a_header_only_so_many_rows_are_shown() {
        let shown = docs(Some("fn a()"), "one\n\ntwo\n\nthree");

        assert_eq!(
            shown.height_under_header(20, 3),
            2 + 3 + 2 * BORDER,
            "header, rule, one, blank, two"
        );
    }

    #[test]
    fn a_panel_is_as_tall_as_its_lines_and_its_border_up_to_its_rows() {
        let shown = docs(None, "one\n\ntwo\n\nthree");

        assert_eq!(shown.height(20, 10), 5 + 2 * BORDER);
        assert_eq!(shown.height(20, 2), 1 + 2 * BORDER, "ending on a blank line");
        assert_eq!(docs(None, "").height(20, 10), 0);
    }
}
