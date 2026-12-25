//! What an operator takes: from a cursor and a target to the text between.

use keydo_core::comment::CommentStyle;

use crate::block::BlockSize;
use crate::motion::Extent;
use crate::motion::Motion;
use crate::motion::Purpose;
use crate::object::Object;
use crate::object::Span;
use crate::state::LINE_ENDS;
use crate::text::Text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Lower,
    Upper,
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operator {
    Delete,
    Change,
    Yank,
    Indent,
    Unindent,
    Reindent,
    Case(Case),
    /// Every character becomes this one, as `r` does to a selection.
    Replace(char),
    Comment(CommentStyle),
}

impl Operator {
    pub(crate) fn purpose(self) -> Purpose {
        if self == Self::Change { Purpose::Change } else { Purpose::Operate }
    }

    /// Whether the operator takes whole lines whatever it is given.
    pub(crate) fn is_linewise(self) -> bool {
        matches!(self, Self::Indent | Self::Unindent | Self::Reindent | Self::Comment(_))
    }
}

/// What an operator applies to, in a form `.` can apply again elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Motion(Motion),
    Object {
        object: Object,
        around: bool,
    },
    /// `count` lines from the cursor's, as `dd` takes.
    Lines,
    /// As much text as a visual selection had: lines, and characters on the last of them.
    Selected {
        lines: usize,
        chars: usize,
        linewise: bool,
    },
    /// As large a block as a visual one was.
    Block(BlockSize),
}

impl Target {
    /// The text the target takes from a cursor at `from`, or `None` when it cannot.
    pub(crate) fn span(
        self,
        text: Text,
        from: usize,
        count: Option<usize>,
        operator: Operator,
    ) -> Option<Span> {
        let line = text.line_of(from);
        let lines = |first: usize, last: usize| Span {
            start: text.line_start(first),
            end: text.next_line_start(last),
            linewise: true,
        };
        let span = match self {
            Self::Lines => {
                let last = line + count.unwrap_or(1) - 1;
                if last > text.last_line() && line == text.last_line() {
                    return None;
                }
                lines(line, last.min(text.last_line()))
            }
            Self::Object { object, around } => {
                let span = object.span(text, from, count.unwrap_or(1), around)?;
                adjusted(text, span, false, operator)
            }
            Self::Motion(motion) => motion_span(text, from, count, operator, motion)?,
            // One for each line, which `edit::block` finds.
            Self::Block(_) => return None,
            Self::Selected { lines: height, chars, linewise } => {
                let last = (line + height - 1).min(text.last_line());
                if linewise {
                    lines(line, last)
                } else {
                    let first = if height == 1 { from } else { text.line_start(last) };
                    let mut end = first;
                    for _ in 0..chars {
                        // Past the line's last character comes its end, if a line follows.
                        if text.is_line_end(end) {
                            if last < text.last_line() {
                                end = text.next_line_start(last);
                            }
                            break;
                        }
                        end = text.next(end);
                    }
                    // Too few lines left can put the end before the cursor.
                    if end <= from && height > 1 {
                        let start = text.prev(end).max(first);
                        return Some(Span { start, end: text.past(from), linewise: false });
                    }
                    Span { start: from, end, linewise: false }
                }
            }
        };
        Some(widened(text, span, operator))
    }
}

/// The text from `from` to where a motion over drawn rows went.
pub(crate) fn rows_span(text: Text, from: usize, to: usize, operator: Operator) -> Option<Span> {
    let span = Span { start: from.min(to), end: from.max(to), linewise: false };
    (from != to).then(|| widened(text, adjusted(text, span, true, operator), operator))
}

/// `span`, or its lines for an operator that takes whole ones.
fn widened(text: Text, span: Span, operator: Operator) -> Span {
    if !operator.is_linewise() || span.linewise {
        return span;
    }
    let last = if span.end > span.start { text.prev(span.end) } else { span.end };
    Span {
        start: text.line_start(text.line_of(span.start)),
        end: text.next_line_start(text.line_of(last)),
        linewise: true,
    }
}

impl Target {
    /// The column a cursor left on whole lines keeps, `kept` being its own, or `None` when it
    /// goes to their first word.
    pub(crate) fn column(
        self,
        text: Text,
        from: usize,
        count: Option<usize>,
        operator: Operator,
        kept: usize,
    ) -> Option<usize> {
        let motion = match self {
            Self::Motion(motion) => motion,
            _ if operator.is_linewise() => return Some(kept),
            Self::Object { object: Object::Bracketed(..), .. } => return None,
            _ => return Some(kept),
        };
        let landing = motion.landing(text, from, count, operator.purpose());
        let is_shortened = landing.is_some_and(|landing| {
            let (start, last) = (from.min(landing.pos), from.max(landing.pos));
            // A motion to a line's start takes only the lines before it.
            landing.extent == Extent::Exclusive
                && text.line_of(last) > text.line_of(start)
                && text.is_line_start(last)
        });
        match motion {
            _ if is_shortened && !operator.is_linewise() => None,
            Motion::LineEnd | Motion::LastNonBlank if operator.is_linewise() => Some(LINE_ENDS),
            Motion::Column if operator.is_linewise() => Some(count.unwrap_or(1) - 1),
            _ => Some(kept),
        }
    }
}

/// The text a motion takes.
fn motion_span(
    text: Text,
    from: usize,
    count: Option<usize>,
    operator: Operator,
    motion: Motion,
) -> Option<Span> {
    let landing = motion.landing(text, from, count, operator.purpose())?;
    let (start, last) = (from.min(landing.pos), from.max(landing.pos));
    let end = match landing.extent {
        Extent::Linewise => {
            let start = text.line_start(text.line_of(start));
            let end = text.next_line_start(text.line_of(last));
            return Some(Span { start, end, linewise: true });
        }
        Extent::Inclusive => text.past(last),
        Extent::Exclusive => last,
    };
    let span = Span { start, end, linewise: false };
    Some(adjusted(text, span, landing.extent == Extent::Exclusive, operator))
}

/// `span` by the rules of `:help d-special` and, when `exclusive`, `:help exclusive-linewise`.
fn adjusted(text: Text, span: Span, exclusive: bool, operator: Operator) -> Span {
    let Span { start, mut end, .. } = span;
    let (first_line, mut last_line) = (text.line_of(start), text.line_of(end));
    if span.linewise || last_line == first_line {
        return span;
    }
    let in_indent = text.is_in_indent(start);
    let mut linewise = false;
    if exclusive && text.is_line_start(end) {
        last_line -= 1;
        end = text.line_end(last_line);
        linewise = in_indent;
    }
    let ends_line = text.skip_blanks(end) == text.line_end(last_line);
    if operator == Operator::Delete && last_line > first_line && ends_line && in_indent {
        linewise = true;
    }
    if linewise {
        let (start, end) = (text.line_start(first_line), text.next_line_start(last_line));
        return Span { start, end, linewise };
    }
    Span { start, end, linewise }
}
