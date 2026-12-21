//! Markdown laid out as styled, wrapped lines for a terminal: headings, emphasis, inline code,
//! links as their text, lists and quotes with hanging indents, rules, tables, and code blocks
//! highlighted by their fence's language.

use pulldown_cmark::CodeBlockKind;
use pulldown_cmark::CowStr;
use pulldown_cmark::Event;
use pulldown_cmark::Options;
use pulldown_cmark::Parser;
use pulldown_cmark::Tag;
use pulldown_cmark::TagEnd;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Widget;
use ropey::Rope;
use ropey::RopeSlice;

use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;
use crate::theme::Theme;
use crate::tui::widget::document::highlight::highlight_lines;

/// How far a code block sits in from the prose around it, unless its [`Layout`] says otherwise.
const CODE_INDENT: u16 = 2;
/// How far a code line's wrapped lines sit in under its first.
const CODE_HANG: u16 = 2;
/// How many columns a tab takes, having no width of its own in a terminal cell.
const TAB: &str = "    ";
/// How far the header's wrapped lines sit in under its first.
const HEADER_HANG: u16 = 4;

/// How each part of the prose is drawn, over the style it is drawn on; the default leaves it all
/// unstyled, as measuring wants.
#[derive(Debug, Clone, Copy, Default)]
pub struct MarkdownStyles {
    pub heading: Style,
    pub code: Style,
    pub quote: Style,
    pub rule: Style,
}

impl MarkdownStyles {
    pub fn from_theme(theme: &Theme) -> Self {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        Self {
            heading: theme.try_get_exact("ui.popup.heading").unwrap_or(bold),
            code: theme.try_get("markup.raw").unwrap_or_default(),
            quote: theme.try_get("markup.quote").unwrap_or_default(),
            rule: theme
                .try_get_exact("ui.popup.border")
                .unwrap_or_else(|| theme.try_get("ui.text.muted").unwrap_or_default()),
        }
    }
}

/// How prose is laid out: the width it wraps to, and how far code blocks sit in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Layout {
    /// The columns lines wrap to; `None` leaves them whole.
    pub width: Option<u16>,
    /// How far a code block sits in from the prose around it.
    pub code_indent: u16,
}

impl Layout {
    /// Wrapped to `width`, or whole when it is `None`, with code blocks two columns in.
    pub fn new(width: Option<u16>) -> Self {
        Self { width, code_indent: CODE_INDENT }
    }

    /// Code blocks `columns` in from the prose around them.
    pub fn code_indent(self, columns: u16) -> Self {
        Self { code_indent: columns, ..self }
    }
}

/// The code prose opens with, drawn flush and ruled off from the markdown under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header<'a> {
    /// None: the markdown is all there is.
    Absent,
    /// This code, such as a signature, written in `language` as a fence names one.
    Code { code: &'a str, language: Option<&'a str> },
    /// The fenced code blocks the markdown itself opens with.
    OpeningFences,
}

/// Highlights code for drawing.
///
/// `code` has no `\r`, and what it returns must be one line per line of `code`, split at `\n`,
/// each as wide as that line: prose is measured without highlighting and drawn with it, and the two
/// must agree.
pub trait CodeHighlighter {
    /// `code` written in `language`, as a fence names one, or `None` to draw it plain.
    fn highlight(&self, language: Option<&str>, code: &str) -> Option<Vec<Line<'static>>>;
}

impl<F: Fn(Option<&str>, &str) -> Option<Vec<Line<'static>>>> CodeHighlighter for F {
    fn highlight(&self, language: Option<&str>, code: &str) -> Option<Vec<Line<'static>>> {
        self(language, code)
    }
}

/// Highlights code in a language named as a fence names one, by its name or by what its
/// injections match, with the editor's grammars and theme.
pub struct FenceHighlighter<'a> {
    loader: &'a LanguageRegistry,
    theme: &'a Theme,
}

impl<'a> FenceHighlighter<'a> {
    pub fn new(loader: &'a LanguageRegistry, theme: &'a Theme) -> Self {
        Self { loader, theme }
    }
}

impl CodeHighlighter for FenceHighlighter<'_> {
    fn highlight(&self, language: Option<&str>, code: &str) -> Option<Vec<Line<'static>>> {
        let name = language?;
        let language = self
            .loader
            .language_for_name(name)
            .or_else(|| self.loader.language_for_match(RopeSlice::from(name)))?;
        let rope = Rope::from_str(code);
        let syntax = Syntax::new(rope.slice(..), language, self.loader).ok()?;
        let lines = 0..rope.len_lines();
        Some(highlight_lines(
            rope.slice(..),
            Some(&syntax),
            self.loader,
            self.theme,
            lines,
            Style::new(),
        ))
    }
}

/// Highlights nothing, as measuring wants.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHighlight;

impl CodeHighlighter for NoHighlight {
    fn highlight(&self, _: Option<&str>, _: &str) -> Option<Vec<Line<'static>>> {
        None
    }
}

/// Markdown laid out in lines.
#[derive(Debug, Default)]
pub struct Prose {
    lines: Vec<Line<'static>>,
    /// Which lines belong with the line after them, as a heading does with what it heads.
    keeps_with_next: Vec<bool>,
    /// How many lines the header and the rule under it take.
    header_rows: usize,
}

impl Prose {
    /// `header` over `markdown`, laid out by `layout`, with blocks a blank line apart; left
    /// whole, a rule is empty, having no width to span.
    pub fn from_markdown(
        header: Header<'_>,
        markdown: &str,
        layout: Layout,
        styles: &MarkdownStyles,
        highlight: &dyn CodeHighlighter,
    ) -> Self {
        let options =
            Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
        // A reference link whose target is never defined, such as `[`Vec`]`, is drawn as its text.
        let unresolved = |_| Some((CowStr::Borrowed(""), CowStr::Borrowed("")));
        let parser = Parser::new_with_broken_link_callback(markdown, options, Some(unresolved));
        let mut writer = Writer {
            width: layout.width,
            code_indent: layout.code_indent,
            styles,
            highlight,
            prose: Prose::default(),
            spans: Vec::new(),
            inline: Vec::new(),
            lists: Vec::new(),
            marker: None,
            quotes: 0,
            code: None,
            heading: false,
            table: None,
            opening: header == Header::OpeningFences,
            ruled: 0,
        };
        if let Header::Code { code, language } = header
            && !code.trim().is_empty()
        {
            writer.code_block(language, code, true);
            if !markdown.trim().is_empty() {
                writer.rule();
                writer.prose.header_rows = writer.prose.lines.len();
            }
        }
        for event in parser {
            writer.event(event);
        }
        writer.finish()
    }

    pub fn lines(&self) -> &[Line<'static>] {
        &self.lines
    }

    pub fn into_lines(self) -> Vec<Line<'static>> {
        self.lines
    }

    /// How many lines the header and the rule under it take, `0` with no header.
    pub fn header_rows(&self) -> usize {
        self.header_rows
    }

    /// How many of the first `max` lines to show so the last shown neither is blank nor belongs
    /// with one left out.
    pub fn rows_to_show(&self, max: usize) -> usize {
        if max >= self.lines.len() {
            return self.lines.len();
        }
        let ends_well = |shown: usize| {
            let last = shown - 1;
            self.lines[last].width() > 0 && !self.keeps_with_next[last]
        };
        (1..=max).rev().find(|&shown| ends_well(shown)).unwrap_or(max)
    }

    /// Its lines from line `top`, as many as fit in `area`.
    pub fn render_from(&self, top: u16, area: Rect, buf: &mut Buffer) {
        let shown = self.lines.iter().skip(usize::from(top)).take(usize::from(area.height));
        for (row, line) in (area.y..).zip(shown) {
            line.render(Rect { y: row, height: 1, ..area }, buf);
        }
    }

    fn push(&mut self, line: Line<'static>, keeps_with_next: bool) {
        self.lines.push(line);
        self.keeps_with_next.push(keeps_with_next);
    }
}

/// Its lines from the top of the area, as many as fit.
impl Widget for &Prose {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.render_from(0, area, buf);
    }
}

/// `line` broken at spaces to fit `width`, each line after the first behind `hang` columns; a
/// word is broken only where it is wider than a line.
pub fn wrap(line: Line<'static>, width: Option<u16>, hang: u16) -> Vec<Line<'static>> {
    let hang = usize::from(hang);
    let Some(width) = width.map(usize::from).filter(|&width| width > hang) else {
        return vec![line];
    };
    let mut lines = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut used = 0;
    for word in words(&line) {
        let word_width: usize = word.iter().map(Span::width).sum();
        let blank = word.iter().all(|span| span.content.trim().is_empty());
        if used + word_width > width && used > hang && !blank {
            lines.push(ended(&mut current));
            current.push(Span::raw(" ".repeat(hang)));
            used = hang;
        }
        // A line neither starts nor ends on the spaces it broke at.
        if blank && ((used == hang && !lines.is_empty()) || used + word_width > width) {
            continue;
        }
        if used + word_width > width {
            for span in word {
                for ch in span.content.chars() {
                    let ch_width = Line::raw(ch.to_string()).width();
                    if used + ch_width > width && used > hang {
                        lines.push(ended(&mut current));
                        current.push(Span::raw(" ".repeat(hang)));
                        used = hang;
                    }
                    current.push(Span::styled(ch.to_string(), span.style));
                    used += ch_width;
                }
            }
            continue;
        }
        current.extend(word);
        used += word_width;
    }
    lines.push(Line::from(current));
    lines
}

/// The line `spans` make, less the spaces it broke at.
fn ended(spans: &mut Vec<Span<'static>>) -> Line<'static> {
    while spans.len() > 1 && spans.last().is_some_and(|span| span.content.trim().is_empty()) {
        spans.pop();
    }
    Line::from(std::mem::take(spans))
}

/// `line`'s text cut into words and the runs of spaces between them, each as the styled pieces
/// it spans, so a word changing style partway, as highlighted code does, stays whole.
fn words(line: &Line<'static>) -> Vec<Vec<Span<'static>>> {
    let mut words: Vec<Vec<Span<'static>>> = Vec::new();
    let mut word: Vec<Span<'static>> = Vec::new();
    let mut in_space = None;
    for span in &line.spans {
        let style = line.style.patch(span.style);
        let mut piece = String::new();
        for ch in span.content.chars() {
            let space = ch == ' ';
            if in_space.is_some_and(|was| was != space) {
                if !piece.is_empty() {
                    word.push(Span::styled(std::mem::take(&mut piece), style));
                }
                words.push(std::mem::take(&mut word));
            }
            in_space = Some(space);
            piece.push(ch);
        }
        if !piece.is_empty() {
            word.push(Span::styled(piece, style));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

struct Writer<'a> {
    width: Option<u16>,
    code_indent: u16,
    styles: &'a MarkdownStyles,
    highlight: &'a dyn CodeHighlighter,
    prose: Prose,
    spans: Vec<Span<'static>>,
    /// The style of each open inline element, innermost last.
    inline: Vec<Style>,
    /// Each open list, as the number its next item takes when it is ordered, and how far its
    /// items' text sits in.
    lists: Vec<(Option<u64>, usize)>,
    /// The open item's marker, until its first line takes it.
    marker: Option<String>,
    quotes: usize,
    /// The open code block's language, its text, and whether it is in the header.
    code: Option<(Option<String>, String, bool)>,
    /// A heading is being written.
    heading: bool,
    /// The open table's rows, each a list of cells.
    table: Option<Vec<Vec<Vec<Span<'static>>>>>,
    /// Nothing but fenced code blocks has been written yet.
    opening: bool,
    /// How many lines there were once the last rule was drawn.
    ruled: usize,
}

impl Writer<'_> {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some((_, code, _)) => code.push_str(&text),
                None => self.push(text.replace('\t', TAB), Style::new()),
            },
            Event::Code(code) => self.push(code.into_string(), self.styles.code),
            Event::SoftBreak => self.push(" ".to_string(), Style::new()),
            Event::HardBreak => self.flush(),
            Event::Rule => {
                // A rule straight after another, as a server's after the header, is the same one.
                if !self.end_header() && self.ruled != self.prose.lines.len() {
                    self.flush();
                    self.rule();
                }
            }
            Event::TaskListMarker(done) => {
                self.push(if done { "[x] " } else { "[ ] " }.to_string(), Style::new());
            }
            // Nothing renders it, so it is shown as written.
            Event::InlineHtml(html) => self.push(html.into_string(), Style::new()),
            Event::Html(html) => {
                for line in html.lines() {
                    self.push(line.to_string(), Style::new());
                    self.flush();
                }
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                self.push(math.into_string(), self.styles.code);
            }
            Event::FootnoteReference(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        let fenced = matches!(tag, Tag::CodeBlock(CodeBlockKind::Fenced(_)));
        let inline = matches!(
            tag,
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
        );
        if !fenced && !inline {
            self.end_header();
        }
        match tag {
            Tag::Paragraph => {
                if self.marker.is_none() {
                    self.gap();
                }
            }
            Tag::Heading { .. } => {
                self.gap();
                self.heading = true;
                self.inline.push(self.styles.heading);
            }
            Tag::BlockQuote(_) => {
                self.gap();
                self.quotes += 1;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                // Set off even under a heading, since only its colors tell it from prose.
                let after_text = self.prose.lines.last().is_some_and(|line| line.width() > 0);
                let after_rule = self.ruled == self.prose.lines.len();
                if after_text && !after_rule && !self.opening {
                    self.prose.push(Line::default(), false);
                }
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split([',', ' '])
                        .next()
                        .filter(|language| !language.is_empty())
                        .map(str::to_string),
                    CodeBlockKind::Indented => None,
                };
                self.code = Some((language, String::new(), self.opening));
            }
            Tag::List(first) => {
                // An item holding only a list keeps its own marker, on a line of its own.
                if self.marker.is_some() {
                    self.push(String::new(), Style::new());
                }
                self.flush();
                if self.lists.is_empty() {
                    self.gap();
                }
                self.lists.push((first, 0));
            }
            Tag::Item => {
                self.flush();
                let outer = self.lists.iter().rev().nth(1).map_or(0, |&(_, hang)| hang);
                let Some((next, hang)) = self.lists.last_mut() else { return };
                let bullet = match next {
                    Some(next) => {
                        *next += 1;
                        format!("{}. ", *next - 1)
                    }
                    None => "• ".to_string(),
                };
                let marker = format!("{}{bullet}", " ".repeat(outer));
                *hang = marker.chars().count();
                self.marker = Some(marker);
            }
            Tag::Emphasis => self.inline.push(Style::new().add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.inline.push(Style::new().add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => {
                self.inline.push(Style::new().add_modifier(Modifier::CROSSED_OUT))
            }
            // Nothing in a panel is followed, so a link is its text.
            Tag::Link { .. } | Tag::Image { .. } => self.inline.push(Style::new()),
            Tag::Table(_) => {
                self.gap();
                self.table = Some(Vec::new());
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(rows) = &mut self.table {
                    rows.push(Vec::new());
                }
            }
            Tag::HtmlBlock
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::TableCell
            | Tag::Superscript
            | Tag::Subscript
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.flush(),
            TagEnd::Item => {
                self.flush();
                self.marker = None;
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                if let Some(row) = self.table.as_mut().and_then(|rows| rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Table => self.table_rows(),
            TagEnd::Heading(_) => {
                self.flush();
                self.heading = false;
                self.inline.pop();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes -= 1;
            }
            TagEnd::CodeBlock => {
                if let Some((language, code, header)) = self.code.take() {
                    self.code_block(language.as_deref(), &code, header);
                }
            }
            TagEnd::List(_) => {
                self.flush();
                self.marker = None;
                self.lists.pop();
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => {
                self.inline.pop();
            }
            _ => {}
        }
    }

    /// The table's rows, each cell padded to its column's widest.
    fn table_rows(&mut self) {
        let rows = self.table.take().unwrap_or_default();
        let mut widths: Vec<usize> = Vec::new();
        for row in &rows {
            for (column, cell) in row.iter().enumerate() {
                let width = cell.iter().map(Span::width).sum();
                match widths.get_mut(column) {
                    Some(widest) => *widest = (*widest).max(width),
                    None => widths.push(width),
                }
            }
        }
        for row in rows {
            for (column, mut cell) in row.into_iter().enumerate() {
                if column > 0 {
                    self.spans.push(Span::raw("  "));
                }
                let width: usize = cell.iter().map(Span::width).sum();
                self.spans.append(&mut cell);
                self.spans.push(Span::raw(" ".repeat(widths[column] - width)));
            }
            self.flush();
        }
    }

    fn code_block(&mut self, language: Option<&str>, code: &str, header: bool) {
        // Lines end in `\n` alone, as the highlighter is promised, and tabs take their columns.
        let code = code.replace("\r\n", "\n").replace('\r', "\n").replace('\t', TAB);
        let code = code.trim_end_matches('\n');
        if code.is_empty() {
            return;
        }
        let lines = self.highlight.highlight(language, code).unwrap_or_else(|| {
            code.split('\n').map(|line| Line::styled(line.to_string(), self.styles.code)).collect()
        });
        debug_assert!(
            lines.len() == code.split('\n').count()
                && lines
                    .iter()
                    .zip(code.split('\n'))
                    .all(|(drawn, written)| { drawn.width() == Line::raw(written).width() }),
            "a highlighter returns each line of the code, as wide as it is written"
        );
        for line in lines {
            if header {
                for wrapped in wrap(line, self.width, HEADER_HANG) {
                    self.prose.push(wrapped, false);
                }
                continue;
            }
            self.spans = line.spans;
            let indent = usize::from(self.code_indent);
            if indent > 0 {
                self.spans.insert(0, Span::raw(" ".repeat(indent)));
            }
            self.flush_hanging(self.code_indent + CODE_HANG);
        }
    }

    fn rule(&mut self) {
        while self.prose.lines.last().is_some_and(|line| line.width() == 0) {
            self.prose.lines.pop();
            self.prose.keeps_with_next.pop();
        }
        let rule = "─".repeat(usize::from(self.width.unwrap_or(0)));
        self.prose.push(Line::styled(rule, self.styles.rule), false);
        self.ruled = self.prose.lines.len();
    }

    /// Rules the header off from what follows it, once; whether it drew the rule.
    fn end_header(&mut self) -> bool {
        if !std::mem::replace(&mut self.opening, false) || self.prose.lines.is_empty() {
            return false;
        }
        self.rule();
        self.prose.header_rows = self.prose.lines.len();
        true
    }

    fn push(&mut self, text: String, style: Style) {
        let style =
            self.inline.iter().fold(Style::new(), |acc, &open| acc.patch(open)).patch(style);
        self.spans.push(Span::styled(text, style));
    }

    /// Ends the line being written, behind its quote bars and list marker, wrapped under them.
    fn flush(&mut self) {
        self.flush_hanging(0);
    }

    /// [`Writer::flush`], its wrapped lines a further `extra` columns in.
    fn flush_hanging(&mut self, extra: u16) {
        if self.spans.is_empty() {
            return;
        }
        let bars = Span::styled("│ ".repeat(self.quotes), self.styles.quote);
        let mut line = vec![bars.clone()];
        let indent = self.lists.last().map_or(0, |&(_, hang)| hang);
        line.push(Span::raw(self.marker.take().unwrap_or_else(|| " ".repeat(indent))));
        let hang = line.iter().map(Span::width).sum::<usize>() + usize::from(extra);
        line.append(&mut self.spans);
        let hang_columns = u16::try_from(hang).unwrap_or(u16::MAX);
        for (at, mut wrapped) in
            wrap(Line::from(line), self.width, hang_columns).into_iter().enumerate()
        {
            // A wrapped line hangs under the text, behind the quote's bars.
            if at > 0 && self.quotes > 0 {
                wrapped.spans[0] = Span::raw(" ".repeat(hang - bars.width()));
                wrapped.spans.insert(0, bars.clone());
            }
            self.prose.push(wrapped, self.heading);
        }
    }

    /// A blank line before the next block, unless it is the first or follows a heading or a
    /// rule, which separates enough.
    fn gap(&mut self) {
        self.flush();
        let after_text = self.prose.lines.last().is_some_and(|line| line.width() > 0);
        let after_rule = self.ruled == self.prose.lines.len();
        let keeps_with_next = self.prose.keeps_with_next.last().copied().unwrap_or(false);
        if after_text && !after_rule && !keeps_with_next {
            self.prose.push(Line::default(), false);
        }
    }

    fn finish(mut self) -> Prose {
        self.flush();
        while self.prose.lines.last().is_some_and(|line| line.width() == 0) {
            self.prose.lines.pop();
            self.prose.keeps_with_next.pop();
        }
        self.prose
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_at(markdown: &str, width: Option<u16>) -> Vec<String> {
        Prose::from_markdown(
            Header::OpeningFences,
            markdown,
            Layout::new(width),
            &MarkdownStyles::default(),
            &NoHighlight,
        )
        .lines
        .iter()
        .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
        .collect()
    }

    fn text(markdown: &str) -> Vec<String> {
        text_at(markdown, Some(40))
    }

    #[test]
    fn headings_and_links_lose_their_markup() {
        assert_eq!(text("# Event\n\nSee [`read`](fn.read.html)."), ["Event", "See read."]);
    }

    #[test]
    fn an_intra_doc_link_is_drawn_as_its_text() {
        assert_eq!(text("Keys must implement [`Ord`]."), ["Keys must implement Ord."]);
    }

    #[test]
    fn a_paragraphs_lines_join_up_and_wrap_at_spaces() {
        assert_eq!(text_at("one two\nthree four", Some(10)), ["one two", "three four"]);
        assert_eq!(text_at("one two\nthree four", None), ["one two three four"]);
    }

    #[test]
    fn a_wrapped_list_item_hangs_under_its_text() {
        assert_eq!(text_at("* one two three", Some(10)), ["• one two", "  three"]);
    }

    #[test]
    fn a_line_breaking_at_a_space_starts_on_the_next_word() {
        assert_eq!(text_at("abcd `e f`", Some(4)), ["abcd", "e f"]);
    }

    #[test]
    fn html_is_shown_as_written() {
        assert_eq!(text("Returns Vec<String>."), ["Returns Vec<String>."]);
    }

    #[test]
    fn a_wrapped_quote_keeps_its_bar() {
        assert_eq!(text_at("> one two three", Some(9)), ["│ one two", "│ three"]);
    }

    #[test]
    fn a_numbered_items_lines_hang_under_its_text() {
        assert_eq!(text_at("1. one two three", Some(9)), ["1. one", "   two", "   three"]);
    }

    #[test]
    fn an_empty_code_block_takes_no_lines() {
        assert_eq!(text("Text.\n\n```\n```"), ["Text."]);
    }

    #[test]
    fn a_tab_takes_its_columns_in_code_and_text() {
        assert_eq!(text("```\nstruct T {\n\tA int\n}\n```"), ["struct T {", "    A int", "}"]);
        assert_eq!(text("a\tb"), ["a    b"]);
    }

    #[test]
    fn an_empty_last_item_leaves_its_bullet_behind() {
        assert_eq!(text("- a\n-\n\ntext after"), ["• a", "", "text after"]);
    }

    #[test]
    fn an_item_holding_only_a_list_keeps_its_bullet() {
        assert_eq!(text("- - a\n- b"), ["• ", "  • a", "• b"]);
    }

    #[test]
    fn table_columns_line_up() {
        let table = "| name | type |\n| --- | --- |\n| x | i32 |";

        assert_eq!(text(table), ["name  type", "x     i32 "]);
    }

    #[test]
    fn a_word_wider_than_the_line_is_broken() {
        assert_eq!(text_at("abcdefgh", Some(5)), ["abcde", "fgh"]);
    }

    #[test]
    fn a_word_changing_style_partway_breaks_at_a_space_and_not_inside_it() {
        assert_eq!(text_at("abc `Vec`.", Some(7)), ["abc", "Vec."]);
    }

    /// `code` in a block laid out by `layout`, each char highlighted apart from the next.
    fn highlighted(code: &str, layout: Layout) -> Vec<String> {
        let by_char = |_: Option<&str>, code: &str| {
            let spans = |line: &str| -> Vec<Span<'static>> {
                line.chars().map(|ch| Span::raw(ch.to_string())).collect()
            };
            Some(code.split('\n').map(|line| Line::from(spans(line))).collect())
        };
        let markdown = format!("Text.\n\n```lean\n{code}\n```");
        Prose::from_markdown(
            Header::Absent,
            &markdown,
            layout,
            &MarkdownStyles::default(),
            &by_char,
        )
        .lines
        .iter()
        .skip(2)
        .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
        .collect()
    }

    #[test]
    fn a_long_code_line_wraps_at_spaces_and_hangs_under_its_start() {
        assert_eq!(
            highlighted("⊢ n + 1 + b = b + (n + 1)", Layout::new(Some(20))),
            ["  ⊢ n + 1 + b = b +", "    (n + 1)"]
        );
    }

    #[test]
    fn a_code_token_wider_than_the_line_is_broken_where_it_runs_out() {
        assert_eq!(highlighted("abcdefgh", Layout::new(Some(6))), ["  abcd", "    ef", "    gh"]);
    }

    #[test]
    fn code_blocks_sit_as_far_in_as_the_layout_says() {
        let flush = Layout::new(Some(12)).code_indent(0);

        assert_eq!(highlighted("⊢ n + 1 = 1 + n", flush), ["⊢ n + 1 = 1", "  + n"]);
    }

    #[test]
    fn list_items_take_their_markers() {
        assert_eq!(
            text("Steps:\n\n* first\n* second\n\n1. one\n2. two"),
            ["Steps:", "", "• first", "• second", "", "1. one", "2. two"]
        );
    }

    #[test]
    fn a_heading_sits_on_what_it_heads() {
        assert_eq!(text("Intro.\n\n# Panics\n\nIf empty."), ["Intro.", "", "Panics", "If empty."]);
    }

    #[test]
    fn a_code_block_is_set_off_even_under_a_heading() {
        assert_eq!(text("# Examples\n\n```\nlet a = 1;\n```"), ["Examples", "", "  let a = 1;"]);
    }

    #[test]
    fn an_opening_signature_is_drawn_flush_and_ruled_off() {
        let markdown = "```python\ndef cwd() -> Path\n```\nReturns the directory.";

        assert_eq!(
            text_at(markdown, Some(20)),
            ["def cwd() -> Path", &"─".repeat(20), "Returns the", "directory."]
        );
    }

    #[test]
    fn the_servers_rule_under_the_header_is_the_headers_own() {
        let markdown = "```python\ndef cwd() -> Path\n```\n---\nReturns the directory.";

        assert_eq!(
            text_at(markdown, Some(40)),
            ["def cwd() -> Path", &"─".repeat(40), "Returns the directory."]
        );
        assert_eq!(
            Prose::from_markdown(
                Header::OpeningFences,
                markdown,
                Layout::new(Some(40)),
                &MarkdownStyles::default(),
                &NoHighlight
            )
            .header_rows,
            2
        );
    }

    #[test]
    fn a_given_header_is_ruled_off_and_code_opening_the_markdown_stays_an_example() {
        let header = Header::Code { code: "fn a()", language: None };

        let prose = Prose::from_markdown(
            header,
            "```\nexample();\n```",
            Layout::new(Some(20)),
            &MarkdownStyles::default(),
            &NoHighlight,
        );

        let text: Vec<String> = prose
            .lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
            .collect();
        assert_eq!(text, ["fn a()", &"─".repeat(20), "  example();"]);
        assert_eq!(prose.header_rows, 2);
    }

    #[test]
    fn a_given_header_alone_draws_no_rule() {
        let header = Header::Code { code: "fn a()", language: None };

        assert_eq!(
            Prose::from_markdown(
                header,
                "",
                Layout::new(None),
                &MarkdownStyles::default(),
                &NoHighlight
            )
            .lines
            .len(),
            1
        );
    }

    #[test]
    fn opening_code_is_body_unless_asked_to_be_the_header() {
        let markdown = "```\nexample();\n```\nText.";

        let prose = Prose::from_markdown(
            Header::Absent,
            markdown,
            Layout::new(Some(20)),
            &MarkdownStyles::default(),
            &NoHighlight,
        );

        assert_eq!(prose.header_rows(), 0);
        assert!(
            prose.lines()[0].spans.iter().any(|span| span.content == "  "),
            "indented as an example"
        );
    }

    #[test]
    fn a_blank_header_draws_nothing() {
        let header = Header::Code { code: "  ", language: None };

        let prose = Prose::from_markdown(
            header,
            "Text.",
            Layout::new(None),
            &MarkdownStyles::default(),
            &NoHighlight,
        );

        assert_eq!(prose.lines().len(), 1);
        assert_eq!(prose.header_rows(), 0);
    }

    #[test]
    fn a_header_alone_draws_no_rule() {
        assert_eq!(text("```rust\nfn a()\n```"), ["fn a()"]);
    }

    #[test]
    fn a_code_block_after_prose_is_not_a_header() {
        assert_eq!(text("Text.\n\n```\nlet a = 1;\n```"), ["Text.", "", "  let a = 1;"]);
    }

    #[test]
    fn a_rule_spans_the_width() {
        assert_eq!(text_at("a\n\n---\n\nb", Some(4)), ["a", "────", "b"]);
    }

    #[test]
    fn a_code_block_is_handed_to_the_highlighter_with_its_language() {
        let seen = std::cell::RefCell::new(None);
        let highlight = |language: Option<&str>, code: &str| {
            *seen.borrow_mut() = Some((language.map(str::to_string), code.to_string()));
            None
        };

        Prose::from_markdown(
            Header::OpeningFences,
            "```rust,ignore\nlet a = 1;\n```",
            Layout::new(None),
            &MarkdownStyles::default(),
            &highlight,
        );

        assert_eq!(seen.into_inner(), Some((Some("rust".into()), "let a = 1;".into())));
    }

    #[test]
    fn a_cut_short_view_ends_before_a_heading_and_the_blank_above_it() {
        let prose = Prose::from_markdown(
            Header::OpeningFences,
            "One.\n\n# Examples\n\nTwo.",
            Layout::new(Some(40)),
            &MarkdownStyles::default(),
            &NoHighlight,
        );

        assert_eq!(prose.rows_to_show(3), 1, "One. / blank / Examples");
        assert_eq!(prose.rows_to_show(10), 4, "all of it");
    }
}
