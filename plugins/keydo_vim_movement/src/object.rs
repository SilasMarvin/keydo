//! Text objects: what `i` and `a` select, as functions of the text alone. They follow Neovim's
//! `textobject.c`, whose corner cases are the behavior.

use keydo_core::movement::bracket::matching_bracket;
use keydo_core::movement::pair::Pair;
use keydo_core::movement::pair::PairSearch;
use keydo_core::selection::Range;

use crate::motion::is_left_open;
use crate::motion::next_word;
use crate::motion::opening_ahead;
use crate::motion::word_end;
use crate::state::Caret;
use crate::text::Class;
use crate::text::Text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Object {
    Word {
        long: bool,
    },
    Paragraph,
    /// A string between two of the character, on one line.
    Quoted(char),
    Bracketed(char, char),
}

/// The text of an object, `end` excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) linewise: bool,
}

impl Span {
    fn within(start: usize, end: usize) -> Option<Self> {
        Some(Self { start, end, linewise: false })
    }
}

impl Object {
    /// The object at `from`, with what surrounds it when `around`.
    pub(crate) fn span(self, text: Text, from: usize, count: usize, around: bool) -> Option<Span> {
        match self {
            Self::Word { long } => word(text, from, count, long, around),
            Self::Paragraph => paragraph(text, from, count, around),
            Self::Quoted(quote) => quoted(text, from, quote, count, around),
            Self::Bracketed(open, close) => {
                bracketed(text, from, None, (open, close), count, around)
            }
        }
    }

    /// The caret of a visual selection once the object is taken into it, and whether it now selects
    /// lines. `lines` when it did before.
    pub(crate) fn grown(
        self,
        text: Text,
        caret: Caret,
        count: usize,
        around: bool,
        lines: bool,
    ) -> Option<(Caret, bool)> {
        let span = self.selected(text, caret, count, around, lines)?;
        let Span { start, end, linewise } = span;
        let last = text.prev(end).max(start);
        let cursor = match self {
            Self::Bracketed(..) if start == end => return None,
            Self::Paragraph if linewise => text.line_start(text.line_of(last)),
            // An empty line at the end is taken whole.
            Self::Word { .. } if text.is_line_start(end) => end,
            _ if linewise => text.line_end(text.line_of(last)),
            _ => last,
        };
        let caret = Caret { anchor: start, cursor, column: None };
        Some((caret, linewise && self == Self::Paragraph))
    }

    /// What a visual selection becomes: the object at a selection of one character, or a longer
    /// one grown by the object. `lines` when it is of whole lines.
    fn selected(
        self,
        text: Text,
        caret: Caret,
        count: usize,
        around: bool,
        lines: bool,
    ) -> Option<Span> {
        let (from, to) = (caret.from(), caret.to());
        if self == Self::Paragraph {
            let (first, last) = (text.line_of(from), text.line_of(to));
            let object = self.span(text, caret.cursor, count, around);
            if first == last && !(lines && object.is_some_and(|it| text.line_of(it.start) == first))
            {
                return object;
            }
            let last = more_paragraphs(text, last, count, around)?;
            let (start, end) = (text.line_start(first), text.next_line_start(last));
            return Some(Span { start, end, linewise: true });
        }
        if from == to {
            return self.span(text, from, count, around);
        }
        match self {
            Self::Bracketed(open, close) => {
                bracketed(text, from, Some(to), (open, close), count, around)
            }
            Self::Quoted(quote) => {
                let is_quote = |pos: usize| text.char(pos) == Some(quote);
                if !text.is_line_start(from) && is_quote(text.prev(from)) && is_quote(to + 1) {
                    return Span::within(from - 1, to + 2);
                }
                self.span(text, caret.cursor, count, around)
            }
            Self::Word { long } => {
                let (_, end) = more_words(text, to, count, long, around)?;
                Span::within(from, end)
            }
            Self::Paragraph => None,
        }
    }
}

fn word(text: Text, from: usize, count: usize, long: bool, around: bool) -> Option<Span> {
    let is_blank = |pos| text.class(pos, long) == Class::Blank;
    let line_start = |pos| text.line_start(text.line_of(pos));

    let class = text.class(from, long);
    let mut start = from;
    while start > line_start(from) && text.class(text.prev(start), long) == class {
        start = text.prev(start);
    }

    // The last character taken, or a line's end when nothing on the line is.
    let mut last;
    let mut takes_blanks_before = false;
    if is_blank(start) == around {
        last = word_end(text, start, 1, long, true, true).reached()?;
    } else {
        last = before_word(text, next_word(text, start, 1, long, true).pos());
        takes_blanks_before = around;
    }
    let mut end = text.past(last).max(start);
    if count > 1 {
        (last, end) = more_words(text, last, count - 1, long, around)?;
    }
    let stops_before_line = end == last && text.is_line_start(end) && !text.on_empty_line(end);

    if takes_blanks_before && (!is_blank(last) || (text.is_line_start(last) && end == last)) {
        let mut before = start;
        while before > line_start(start) && is_blank(text.prev(before)) {
            before = text.prev(before);
        }
        // Not the line's indentation.
        if before > line_start(start) {
            start = before;
        }
    }
    if stops_before_line && end > start {
        // As an exclusive motion there would.
        if text.is_in_indent(start) {
            let start = text.line_start(text.line_of(start));
            return Some(Span { start, end, linewise: true });
        }
        end = text.line_end(text.line_of(end) - 1);
    }
    Span::within(start, end)
}

/// Takes `count` more words after `last`, giving the new last character and the end past it.
fn more_words(
    text: Text,
    mut last: usize,
    count: usize,
    long: bool,
    around: bool,
) -> Option<(usize, usize)> {
    let mut end = last;
    for left in (0..count).rev() {
        let mut pos = last;
        text.forward(&mut pos)?;
        if text.is_line_end(pos) && !text.on_empty_line(pos) {
            text.forward(&mut pos)?;
        }
        if around == (text.class(pos, long) == Class::Blank) {
            last = word_end(text, pos, 1, long, true, true).reached()?;
            end = text.past(last);
            continue;
        }
        let next = next_word(text, pos, 1, long, true);
        if next.reached().is_none() && left > 0 {
            return None;
        }
        // Just past a line's end, the line's first character is not taken.
        let is_past_line = text.is_line_start(next.pos());
        last = if is_past_line { next.pos() } else { text.prev(next.pos()) };
        end = if is_past_line { last } else { text.past(last) };
    }
    Some((last, end))
}

/// The last character before the word scan stopped at `pos`.
fn before_word(text: Text, mut pos: usize) -> usize {
    if text.is_line_start(pos) {
        text.backward(&mut pos);
        return text.on_char(pos);
    }
    text.prev(pos)
}

fn is_blank_line(text: Text, line: usize) -> bool {
    text.indent_end(line) == text.line_end(line)
}

fn paragraph(text: Text, from: usize, count: usize, around: bool) -> Option<Span> {
    let last = text.last_line();
    let is_blank = |line| is_blank_line(text, line);
    // The first line from `line` on that is not `blank`.
    let skip = |line: usize, blank: bool| {
        (line..=last).find(|line| is_blank(*line) != blank).unwrap_or(last + 1)
    };

    let line = text.line_of(from);
    let starts_blank = is_blank(line);
    let run = (0..=line).rev().take_while(|line| is_blank(*line) == starts_blank);
    let mut start = run.last().unwrap_or(line);
    // The line after those taken.
    let mut end = skip(start, true);
    let runs = if starts_blank && !around { count - 1 } else { count };
    for left in (0..runs).rev() {
        if end > last {
            return None;
        }
        let takes_blanks = around || is_blank(end);
        if around || !takes_blanks {
            end = skip(end + 1, false);
        }
        if left == 0 && starts_blank && around {
            break;
        }
        if takes_blanks {
            end = skip(end, true);
        }
    }
    // With no blank lines after it, the last paragraph takes those before it.
    if around && !starts_blank && !is_blank(end - 1) {
        start = (0..start).rev().take_while(|line| is_blank(*line)).last().unwrap_or(start);
    }
    Some(Span { start: text.line_start(start), end: text.line_start(end), linewise: true })
}

/// The last line once `count` more paragraphs, or runs of blank lines, follow `line`.
fn more_paragraphs(text: Text, mut line: usize, count: usize, around: bool) -> Option<usize> {
    let last = text.last_line();
    let runs = if around { 2 } else { 1 };
    for _ in 0..count {
        if line == last {
            return None;
        }
        for _ in 0..runs {
            if line == last {
                break;
            }
            let blank = is_blank_line(text, line + 1);
            let run = (line + 1..=last).take_while(|line| is_blank_line(text, *line) == blank);
            line = run.last().unwrap_or(line + 1);
        }
    }
    Some(line)
}

fn quoted(text: Text, from: usize, quote: char, count: usize, around: bool) -> Option<Span> {
    let line = text.line_of(from);
    let (line_start, line_end) = (text.line_start(line), text.line_end(line));
    let next_quote = |mut pos: usize, escapes: bool| {
        while pos < line_end {
            match text.char(pos)? {
                '\\' if escapes => pos += 1,
                ch if ch == quote => return Some(pos),
                _ => {}
            }
            pos += 1;
        }
        None
    };

    let (open, close) = if text.char(from) == Some(quote) {
        // On a quote, which side it is follows from pairing the line's quotes.
        let mut pos = line_start;
        loop {
            let open = next_quote(pos, false)?;
            let close = next_quote(open + 1, true)?;
            if open <= from && from <= close {
                break (open, close);
            }
            pos = close + 1;
        }
    } else {
        let is_escaped = |pos: usize| {
            (line_start..pos).rev().take_while(|pos| text.char(*pos) == Some('\\')).count() % 2 == 1
        };
        let before = (line_start..from)
            .rev()
            .find(|pos| text.char(*pos) == Some(quote) && !is_escaped(*pos));
        let open = match before {
            Some(open) => open,
            None => next_quote(from, false)?,
        };
        (open, next_quote(open + 1, true)?)
    };

    if !around {
        // A count takes the quotes without the space around them.
        return if count > 1 {
            Span::within(open, close + 1)
        } else {
            Span::within(open + 1, close)
        };
    }
    let after = text.skip_blanks(close + 1);
    if after > close + 1 {
        return Span::within(open, after);
    }
    let blanks = (line_start..open).rev().take_while(|pos| text.class(*pos, true) == Class::Blank);
    Span::within(blanks.last().unwrap_or(open), close + 1)
}

/// The block around `from`, or the next one ahead when there is none. A visual selection from
/// there to the character at `selected_to` grows until it takes something more.
fn bracketed(
    text: Text,
    from: usize,
    selected_to: Option<usize>,
    (open, close): (char, char),
    count: usize,
    around: bool,
) -> Option<Span> {
    let mut inside = from;
    if selected_to.is_none() && open == '{' && text.is_in_indent(from) {
        inside = text.indent_end(text.line_of(from));
    }
    let around_nth = |count| {
        let mut search = PairSearch::new(text.slice(), text.syntax(), Pair::Of(open), count);
        search.around(Range::point(inside))
    };
    let Some(innermost) = around_nth(1) else {
        // One still open around the cursor is what the object is about, not a pair ahead.
        if is_left_open(text, inside, open, close) {
            return None;
        }
        let start = (0..count).try_fold(inside, |pos, _| opening_ahead(text, pos, open, close))?;
        let end = matching_bracket(text.slice(), text.syntax(), start)?;
        return within(text, start, end, around);
    };
    // A selection that starts on the bracket looks around it.
    let skipped = usize::from(selected_to.is_some() && innermost.open == from);
    for count in count + skipped.. {
        let pair = around_nth(count)?;
        let span = within(text, pair.open, pair.close, around)?;
        let grows = |to| span.start < from || span.end > to + 1;
        if around || selected_to.is_none_or(grows) {
            return Some(span);
        }
    }
    None
}

/// The brackets at `open` and `close` and the text between them, or only that text.
fn within(text: Text, open: usize, close: usize, around: bool) -> Option<Span> {
    if around { Span::within(open, close + 1) } else { Some(inside_brackets(text, open, close)) }
}

/// The text between brackets at `open` and `close`. A closing bracket first on its line keeps it,
/// so with the opening one last on its own only the lines between are inside.
fn inside_brackets(text: Text, open: usize, close: usize) -> Span {
    let mut start = open + 1;
    if text.is_line_end(start) {
        text.forward(&mut start);
    }
    let mut line = text.line_of(close);
    if !text.is_in_indent(close) {
        return Span { start, end: close, linewise: false };
    }
    if text.line_start(line) <= start {
        return Span { start, end: start, linewise: false };
    }
    // Lines of only whitespace above the closing bracket count as its indentation.
    while text.line_start(line - 1) > start
        && is_blank_line(text, line - 1)
        && !text.is_empty_line(line - 1)
    {
        line -= 1;
    }
    if text.is_in_indent(start) {
        return Span { start, end: text.line_start(line), linewise: true };
    }
    Span { start, end: text.line_end(line - 1), linewise: false }
}
