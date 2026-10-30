//! Server prose, written in markdown, as the lines a panel draws.

use keydo_core::plugin::deps::ratatui::style::Modifier;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::theme::Theme;
use pulldown_cmark::CodeBlockKind;
use pulldown_cmark::CowStr;
use pulldown_cmark::Event;
use pulldown_cmark::Options;
use pulldown_cmark::Parser;
use pulldown_cmark::Tag;
use pulldown_cmark::TagEnd;

/// How far a code block sits in from the prose around it.
const CODE_INDENT: &str = "  ";
/// How far the header's wrapped lines sit in under its first.
const HEADER_HANG: usize = 4;

/// How each part of the prose is drawn, over the panel's own style.
#[derive(Debug, Clone, Copy, Default)]
pub struct Styles {
    pub heading: Style,
    pub code: Style,
    pub quote: Style,
    pub rule: Style,
}

impl Styles {
    pub fn of(theme: &Theme) -> Self {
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

/// Code that opens prose, as the signature over an item's documentation does.
#[derive(Debug, Clone, Copy)]
pub struct Header<'a> {
    pub code: &'a str,
    /// The language it is written in, as a fence names one.
    pub language: Option<&'a str>,
}

/// Highlights `code` written in `language` a line per line, or `None` to draw it plain.
pub type Highlight<'a> = dyn Fn(Option<&str>, &str) -> Option<Vec<Line<'static>>> + 'a;

/// Draws nothing highlighted, for measuring.
pub fn plain(_: Option<&str>, _: &str) -> Option<Vec<Line<'static>>> {
    None
}

/// Prose laid out in lines.
#[derive(Debug, Default)]
pub struct Prose {
    pub lines: Vec<Line<'static>>,
    /// Which lines belong with the line after them, as a heading does with what it heads.
    pub leads: Vec<bool>,
    /// How many lines the header and the rule under it take, `0` with no header.
    pub header: usize,
}

impl Prose {
    pub fn push(&mut self, line: Line<'static>, leads: bool) {
        self.lines.push(line);
        self.leads.push(leads);
    }

    /// How many of the first `rows` lines to show so the last shown neither is blank nor leads
    /// into one left out.
    pub fn fitting(&self, rows: usize) -> usize {
        if rows >= self.lines.len() {
            return self.lines.len();
        }
        let ends_well = |shown: usize| {
            let last = shown - 1;
            self.lines[last].width() > 0 && !self.leads[last]
        };
        (1..=rows).rev().find(|&shown| ends_well(shown)).unwrap_or(rows)
    }
}

/// `header` over `markdown`, as lines wrapped to `width`, or left whole when it is `None`, with
/// blocks a blank line apart.
///
/// The header is drawn flush and ruled off from what follows, a rule of the server's own there
/// taking its place. With none given, the fenced code blocks opening the markdown are its header,
/// as servers write a signature there.
pub fn lines(
    header: Option<Header>,
    markdown: &str,
    width: Option<u16>,
    styles: &Styles,
    highlight: &Highlight,
) -> Prose {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    // A reference link whose target is never defined, such as `[`Vec`]`, is drawn as its text.
    let unresolved = |_| Some((CowStr::Borrowed(""), CowStr::Borrowed("")));
    let parser = Parser::new_with_broken_link_callback(markdown, options, Some(unresolved));
    let mut writer = Writer {
        width,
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
        opening: header.is_none(),
        ruled: 0,
    };
    if let Some(header) = header {
        writer.code_block(header.language, header.code, true);
        if !markdown.trim().is_empty() && !writer.prose.lines.is_empty() {
            writer.rule();
            writer.prose.header = writer.prose.lines.len();
        }
    }
    for event in parser {
        writer.event(event);
    }
    writer.finish()
}

/// `line` broken at spaces to fit `width`, each line after the first behind `hang` columns.
pub fn wrap(line: Line<'static>, width: Option<u16>, hang: usize) -> Vec<Line<'static>> {
    let Some(width) = width.map(usize::from).filter(|&width| width > hang) else {
        return vec![line];
    };
    let mut lines = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut used = 0;
    for (word, style) in words(&line) {
        let word_width = Line::raw(word.as_str()).width();
        let blank = word.trim().is_empty();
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
            // A word wider than the line is broken wherever it runs out.
            for ch in word.chars() {
                let ch_width = Line::raw(ch.to_string()).width();
                if used + ch_width > width && used > hang {
                    lines.push(ended(&mut current));
                    current.push(Span::raw(" ".repeat(hang)));
                    used = hang;
                }
                current.push(Span::styled(ch.to_string(), style));
                used += ch_width;
            }
            continue;
        }
        current.push(Span::styled(word, style));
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

/// `line`'s text cut into words and the runs of spaces between them, each with its style.
fn words(line: &Line<'static>) -> Vec<(String, Style)> {
    let mut words = Vec::new();
    for span in &line.spans {
        let style = line.style.patch(span.style);
        let mut word = String::new();
        let mut in_space = None;
        for ch in span.content.chars() {
            let space = ch == ' ';
            if in_space.is_some_and(|was| was != space) {
                words.push((std::mem::take(&mut word), style));
            }
            in_space = Some(space);
            word.push(ch);
        }
        if !word.is_empty() {
            words.push((word, style));
        }
    }
    words
}

struct Writer<'a> {
    width: Option<u16>,
    styles: &'a Styles,
    highlight: &'a Highlight<'a>,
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
                None => self.push(text.into_string(), Style::new()),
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
            Tag::TableCell => {
                if !self.spans.is_empty() {
                    self.push("  ".to_string(), Style::new());
                }
            }
            Tag::HtmlBlock
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Table(_)
            | Tag::TableHead
            | Tag::TableRow
            | Tag::Superscript
            | Tag::Subscript
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Item | TagEnd::TableHead | TagEnd::TableRow => self.flush(),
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

    fn code_block(&mut self, language: Option<&str>, code: &str, header: bool) {
        let code = code.trim_end_matches(['\n', '\r']);
        if code.is_empty() {
            return;
        }
        // Split as the highlighter splits, so measuring and drawing agree on the lines.
        let lines = (self.highlight)(language, code).unwrap_or_else(|| {
            code.split('\n')
                .map(|line| Line::styled(line.trim_end_matches('\r').to_string(), self.styles.code))
                .collect()
        });
        for line in lines {
            if header {
                for wrapped in wrap(line, self.width, HEADER_HANG) {
                    self.prose.push(wrapped, false);
                }
                continue;
            }
            self.spans = line.spans;
            self.spans.insert(0, Span::raw(CODE_INDENT));
            self.flush();
        }
    }

    fn rule(&mut self) {
        while self.prose.lines.last().is_some_and(|line| line.width() == 0) {
            self.prose.lines.pop();
            self.prose.leads.pop();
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
        self.prose.header = self.prose.lines.len();
        true
    }

    fn push(&mut self, text: String, style: Style) {
        let style =
            self.inline.iter().fold(Style::new(), |acc, &open| acc.patch(open)).patch(style);
        self.spans.push(Span::styled(text, style));
    }

    /// Ends the line being written, behind its quote bars and list marker, wrapped under them.
    fn flush(&mut self) {
        if self.spans.is_empty() {
            return;
        }
        let bars = Span::styled("│ ".repeat(self.quotes), self.styles.quote);
        let mut line = vec![bars.clone()];
        let indent = self.lists.last().map_or(0, |&(_, hang)| hang);
        line.push(Span::raw(self.marker.take().unwrap_or_else(|| " ".repeat(indent))));
        let hang = line.iter().map(Span::width).sum();
        line.append(&mut self.spans);
        for (at, mut wrapped) in wrap(Line::from(line), self.width, hang).into_iter().enumerate() {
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
        if after_text && !after_rule && !self.prose.leads.last().copied().unwrap_or(false) {
            self.prose.push(Line::default(), false);
        }
    }

    fn finish(mut self) -> Prose {
        self.flush();
        while self.prose.lines.last().is_some_and(|line| line.width() == 0) {
            self.prose.lines.pop();
            self.prose.leads.pop();
        }
        self.prose
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_at(markdown: &str, width: Option<u16>) -> Vec<String> {
        lines(None, markdown, width, &Styles::default(), &plain)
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
    fn a_word_wider_than_the_line_is_broken() {
        assert_eq!(text_at("abcdefgh", Some(5)), ["abcde", "fgh"]);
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
        assert_eq!(lines(None, markdown, Some(40), &Styles::default(), &plain).header, 2);
    }

    #[test]
    fn a_given_header_is_ruled_off_and_code_opening_the_markdown_stays_an_example() {
        let header = Header { code: "fn a()", language: None };

        let prose =
            lines(Some(header), "```\nexample();\n```", Some(20), &Styles::default(), &plain);

        let text: Vec<String> = prose
            .lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
            .collect();
        assert_eq!(text, ["fn a()", &"─".repeat(20), "  example();"]);
        assert_eq!(prose.header, 2);
    }

    #[test]
    fn a_given_header_alone_draws_no_rule() {
        let header = Header { code: "fn a()", language: None };

        assert_eq!(lines(Some(header), "", None, &Styles::default(), &plain).lines.len(), 1);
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

        lines(None, "```rust,ignore\nlet a = 1;\n```", None, &Styles::default(), &highlight);

        assert_eq!(seen.into_inner(), Some((Some("rust".into()), "let a = 1;".into())));
    }

    #[test]
    fn a_cut_short_view_ends_before_a_heading_and_the_blank_above_it() {
        let prose = lines(None, "One.\n\n# Examples\n\nTwo.", Some(40), &Styles::default(), &plain);

        assert_eq!(prose.fitting(3), 1, "One. / blank / Examples");
        assert_eq!(prose.fitting(10), 4, "all of it");
    }
}
