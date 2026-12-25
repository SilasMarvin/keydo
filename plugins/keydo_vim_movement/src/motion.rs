//! Where each motion goes, as functions of the text alone. The word motions follow Neovim's
//! `textobject.c`, whose corner cases are the behavior.

use keydo_core::movement::Direction;

use crate::text::Class;
use crate::text::Step;
use crate::text::Text;

pub(crate) fn reversed(direction: Direction) -> Direction {
    match direction {
        Direction::Forward => Direction::Backward,
        Direction::Backward => Direction::Forward,
    }
}

/// What `f`, `F`, `t` or `T` looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Find {
    pub(crate) ch: char,
    pub(crate) direction: Direction,
    /// Stop beside the character, as `t` and `T` do.
    pub(crate) till: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motion {
    Left,
    Right,
    WordStart {
        direction: Direction,
        long: bool,
    },
    WordEnd {
        direction: Direction,
        long: bool,
    },
    LineStart,
    FirstNonBlank,
    LineEnd,
    LastNonBlank,
    Column,
    /// To the first word of the line `count` away.
    LinesFirstNonBlank(Direction),
    /// To the first word of the line `count - 1` below.
    CurrentLine,
    /// Vertical, keeping the column.
    Lines(Direction),
    /// Vertical over the rows soft wrap draws, keeping the column.
    Rows(Direction),
    /// To line `count`, or the first.
    FirstLine,
    /// To line `count`, or the last.
    LastLine,
    /// To the next match; `again` for `;` and `,`, which look past one right beside the cursor.
    Find {
        find: Find,
        again: bool,
    },
    Bracket,
    Paragraph(Direction),
    /// To the next match of the last search, or the previous one when `reversed`.
    Search {
        reversed: bool,
        /// Look from the start of the word at the cursor, as `*` and `#` do.
        from_word: bool,
    },
}

/// How the text from the cursor to a motion's target is taken by an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extent {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Landing {
    pub(crate) pos: usize,
    pub(crate) extent: Extent,
}

/// What a motion is for, which some depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Move,
    Select,
    Operate,
    /// For `c`, for which `w` stops at the end of a word.
    Change,
}

impl Purpose {
    fn operates(self) -> bool {
        matches!(self, Self::Operate | Self::Change)
    }
}

impl Motion {
    /// Whether the motion is a jump, which the jump list remembers.
    pub(crate) fn is_jump(self) -> bool {
        matches!(self, Self::FirstLine | Self::LastLine) || self.uses_numbered_register()
    }

    /// Whether what a delete over the motion takes goes to register 1 however short it is.
    pub(crate) fn uses_numbered_register(self) -> bool {
        matches!(self, Self::Bracket | Self::Paragraph(_) | Self::Search { .. })
    }

    /// The line a motion that keeps the column goes to; `None` for any other motion, or when it
    /// cannot move.
    pub(crate) fn target_line(
        self,
        text: Text,
        from: usize,
        count: Option<usize>,
    ) -> Option<usize> {
        let (line, last) = (text.line_of(from), text.last_line());
        let steps = count.unwrap_or(1);
        match self {
            Self::Lines(Direction::Forward) => (line < last).then(|| (line + steps).min(last)),
            Self::Lines(Direction::Backward) => (line > 0).then(|| line.saturating_sub(steps)),
            Self::FirstLine => Some((steps - 1).min(last)),
            Self::LastLine => Some(count.map_or(last, |count| (count - 1).min(last))),
            _ => None,
        }
    }

    /// Where the motion goes from `from`, or `None` when it cannot. Rows depend on how the
    /// text is drawn, so they are the engine's to resolve.
    pub(crate) fn landing(
        self,
        text: Text,
        from: usize,
        count: Option<usize>,
        purpose: Purpose,
    ) -> Option<Landing> {
        let steps = count.unwrap_or(1);
        let line = text.line_of(from);
        let exclusive = |pos| Some(Landing { pos, extent: Extent::Exclusive });
        let inclusive = |pos| Some(Landing { pos, extent: Extent::Inclusive });
        let linewise = |pos| Some(Landing { pos, extent: Extent::Linewise });
        match self {
            Self::Left => {
                let start = text.line_start(line);
                let mut pos = from;
                for _ in 0..steps {
                    if pos <= start {
                        break;
                    }
                    pos = text.prev(pos);
                }
                (pos != from || purpose.operates()).then_some(pos).and_then(exclusive)
            }
            Self::Right => {
                let end = text.line_end(line);
                let limit = if purpose == Purpose::Move { text.on_char(end) } else { end };
                let mut pos = from;
                for _ in 0..steps {
                    if pos >= limit {
                        break;
                    }
                    pos = text.next(pos).min(limit);
                }
                (pos != from || purpose.operates()).then_some(pos).and_then(exclusive)
            }
            Self::WordStart { direction: Direction::Forward, long } => {
                let on_word = text.class(from, long) != Class::Blank;
                if purpose == Purpose::Change && on_word {
                    return inclusive(word_end(text, from, steps, long, true, false).pos());
                }
                exclusive(next_word(text, from, steps, long, purpose.operates()).pos())
            }
            Self::WordStart { direction: Direction::Backward, long } => {
                match prev_word(text, from, steps, long) {
                    None if !purpose.operates() && from > 0 => exclusive(0),
                    pos => exclusive(pos?),
                }
            }
            Self::WordEnd { direction: Direction::Forward, long } => {
                inclusive(word_end(text, from, steps, long, false, false).pos())
            }
            Self::WordEnd { direction: Direction::Backward, long } => {
                match prev_word_end(text, from, steps, long) {
                    None if !purpose.operates() && from > 0 => inclusive(0),
                    pos => inclusive(pos?),
                }
            }
            Self::LineStart => exclusive(text.line_start(line)),
            Self::FirstNonBlank => exclusive(text.first_non_blank(line)),
            Self::LineEnd => {
                if steps > 1 && line == text.last_line() {
                    return None;
                }
                let target = (line + steps - 1).min(text.last_line());
                let end = text.line_end(target);
                match purpose {
                    Purpose::Select => inclusive(end),
                    _ => inclusive(text.on_char(end)),
                }
            }
            Self::LastNonBlank => {
                if steps > 1 && line == text.last_line() {
                    return None;
                }
                let target = (line + steps - 1).min(text.last_line());
                let start = text.line_start(target);
                let mut pos = text.on_char(text.line_end(target));
                while pos > start && text.class(pos, true) == Class::Blank {
                    pos = text.prev(pos);
                }
                inclusive(pos)
            }
            Self::Column => {
                let end = text.line_end(line);
                let end = if purpose == Purpose::Select { end } else { text.on_char(end) };
                let mut pos = text.line_start(line);
                for _ in 1..steps {
                    if pos >= end {
                        break;
                    }
                    pos = text.next(pos);
                }
                exclusive(pos)
            }
            Self::LinesFirstNonBlank(direction) => {
                let target = Self::Lines(direction).target_line(text, from, count)?;
                linewise(text.first_non_blank(target))
            }
            Self::CurrentLine => {
                let target = (line + steps - 1).min(text.last_line());
                if steps > 1 && target == line {
                    return None;
                }
                linewise(text.first_non_blank(target))
            }
            Self::Lines(_) | Self::FirstLine | Self::LastLine => {
                let target = self.target_line(text, from, count)?;
                linewise(text.line_start(target))
            }
            Self::Find { find, again } => find.landing(text, from, steps, again),
            Self::Bracket => match count {
                Some(percent) => {
                    let lines = text.last_line() + 1;
                    let target = (percent.min(100) * lines).div_ceil(100).max(1) - 1;
                    (percent <= 100).then(|| linewise(text.first_non_blank(target)))?
                }
                None => inclusive(matching_bracket(text, text.on_char(from))?),
            },
            Self::Paragraph(direction) => paragraph(text, line, steps, direction),
            Self::Search { reversed: backwards, from_word } => {
                let search = text.search()?;
                let towards = search.direction();
                let towards = if backwards { reversed(towards) } else { towards };
                let word = from_word.then(|| text.word_at(from)).flatten();
                let from = word.map_or(from, |(start, _)| start);
                exclusive(search.nth(text.slice(), from, towards, steps)?.start)
            }
            Self::Rows(_) => None,
        }
    }
}

impl Find {
    /// Where the `count`th match is. When `again`, a match right beside the cursor does not hold
    /// a single till back.
    pub(crate) fn landing(
        self,
        text: Text,
        from: usize,
        count: usize,
        again: bool,
    ) -> Option<Landing> {
        let line = text.line_of(from);
        let (start, end) = (text.line_start(line), text.line_end(line));
        let mut skips_beside = again && self.till && count == 1;
        let mut left = count;
        let mut pos = from;
        loop {
            pos = match self.direction {
                Direction::Forward => Some(text.next(pos)).filter(|pos| *pos < end)?,
                Direction::Backward => (pos > start).then(|| text.prev(pos))?,
            };
            if text.char(pos) == Some(self.ch) && !skips_beside {
                left -= 1;
                if left == 0 {
                    break;
                }
            }
            skips_beside = false;
        }
        Some(match self.direction {
            Direction::Forward => Landing {
                pos: if self.till { text.prev(pos) } else { pos },
                extent: Extent::Inclusive,
            },
            Direction::Backward => Landing {
                pos: if self.till { text.next(pos) } else { pos },
                extent: Extent::Exclusive,
            },
        })
    }
}

/// Where a word scan stopped, and whether it ran out of text on the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scan {
    Reached(usize),
    RanOut(usize),
}

impl Scan {
    pub(crate) fn pos(self) -> usize {
        match self {
            Self::Reached(pos) | Self::RanOut(pos) => pos,
        }
    }

    pub(crate) fn reached(self) -> Option<usize> {
        match self {
            Self::Reached(pos) => Some(pos),
            Self::RanOut(_) => None,
        }
    }
}

/// The start of the `count`th word after `pos`; `stops_at_line_end` keeps the last word from
/// running over its line's end, for an operator.
pub(crate) fn next_word(
    text: Text,
    mut pos: usize,
    count: usize,
    long: bool,
    stops_at_line_end: bool,
) -> Scan {
    for left in (0..count).rev() {
        let stops = stops_at_line_end && left == 0;
        let class = text.class(pos, long);
        let on_last_line = text.line_of(pos) == text.last_line();
        match text.forward(&mut pos) {
            None => return Scan::RanOut(pos),
            Some(Step::Within) => {}
            Some(_) if on_last_line => return Scan::RanOut(pos),
            Some(_) if stops => return Scan::Reached(pos),
            Some(_) => {}
        }
        if class != Class::Blank {
            while text.class(pos, long) == class {
                match text.forward(&mut pos) {
                    None => return Scan::Reached(pos),
                    Some(Step::LineEnd | Step::NextLine) if stops => return Scan::Reached(pos),
                    Some(_) => {}
                }
            }
        }
        while text.class(pos, long) == Class::Blank {
            if text.on_empty_line(pos) {
                break;
            }
            match text.forward(&mut pos) {
                None => return Scan::Reached(pos),
                Some(Step::LineEnd | Step::NextLine) if stops => return Scan::Reached(pos),
                Some(_) => {}
            }
        }
    }
    Scan::Reached(pos)
}

/// The start of the `count`th word before `pos`, or `None` at the start of the text.
pub(crate) fn prev_word(text: Text, mut pos: usize, count: usize, long: bool) -> Option<usize> {
    'words: for _ in 0..count {
        text.backward(&mut pos)?;
        while text.class(pos, long) == Class::Blank {
            if text.on_empty_line(pos) {
                continue 'words;
            }
            if text.backward(&mut pos).is_none() {
                return Some(pos);
            }
        }
        let class = text.class(pos, long);
        while text.class(pos, long) == class {
            if text.backward(&mut pos).is_none() {
                return Some(pos);
            }
        }
        text.forward(&mut pos);
    }
    Some(pos)
}

/// The end of the `count`th word from `pos`. `stays` lets the first be the word `pos` ends, and
/// `stops_at_empty` lets an empty line end the search.
pub(crate) fn word_end(
    text: Text,
    mut pos: usize,
    count: usize,
    long: bool,
    mut stays: bool,
    stops_at_empty: bool,
) -> Scan {
    let skip_class = |pos: &mut usize, class: Class| {
        while text.class(*pos, long) == class {
            if text.forward(pos).is_none() {
                return false;
            }
        }
        true
    };
    'words: for _ in 0..count {
        let class = text.class(pos, long);
        if text.forward(&mut pos).is_none() {
            return Scan::RanOut(pos);
        }
        if text.class(pos, long) == class && class != Class::Blank {
            if !skip_class(&mut pos, class) {
                return Scan::RanOut(pos);
            }
        } else if !stays || class == Class::Blank {
            while text.class(pos, long) == Class::Blank {
                if stops_at_empty && text.on_empty_line(pos) {
                    stays = false;
                    continue 'words;
                }
                if text.forward(&mut pos).is_none() {
                    return Scan::RanOut(pos);
                }
            }
            let class = text.class(pos, long);
            if !skip_class(&mut pos, class) {
                return Scan::RanOut(pos);
            }
        }
        text.backward(&mut pos);
        stays = false;
    }
    Scan::Reached(pos)
}

/// The end of the `count`th word before `pos`, or `None` at the start of the text.
fn prev_word_end(text: Text, mut pos: usize, count: usize, long: bool) -> Option<usize> {
    for _ in 0..count {
        let class = text.class(pos, long);
        text.backward(&mut pos)?;
        if class != Class::Blank {
            while text.class(pos, long) == class {
                if text.backward(&mut pos).is_none() {
                    return Some(pos);
                }
            }
        }
        while text.class(pos, long) == Class::Blank && !text.on_empty_line(pos) {
            if text.backward(&mut pos).is_none() {
                return Some(pos);
            }
        }
    }
    Some(pos)
}

fn paragraph(text: Text, line: usize, count: usize, direction: Direction) -> Option<Landing> {
    let last = text.last_line();
    let mut line = line;
    for left in (0..count).rev() {
        let mut in_paragraph = !text.is_empty_line(line);
        loop {
            let next = match direction {
                Direction::Forward => Some(line + 1).filter(|next| *next <= last),
                Direction::Backward => line.checked_sub(1),
            };
            let Some(next) = next else {
                if left > 0 {
                    return None;
                }
                break;
            };
            line = next;
            if !text.is_empty_line(line) {
                in_paragraph = true;
            } else if in_paragraph {
                break;
            }
        }
    }
    if line == last && direction == Direction::Forward && !text.is_empty_line(line) {
        let pos = text.on_char(text.line_end(line));
        return Some(Landing { pos, extent: Extent::Inclusive });
    }
    Some(Landing { pos: text.line_start(line), extent: Extent::Exclusive })
}

const BRACKETS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// The bracket matching the first one at or after `from` on its line.
fn matching_bracket(text: Text, from: usize) -> Option<usize> {
    let end = text.line_end(text.line_of(from));
    let (at, ch) = (from..end)
        .filter_map(|pos| Some((pos, text.char(pos)?)))
        .find(|(_, ch)| BRACKETS.iter().any(|(open, close)| ch == open || ch == close))?;
    let (open, close) = *BRACKETS.iter().find(|(open, close)| ch == *open || ch == *close)?;
    if ch == open {
        closing(text, at + 1, open, close, 1)
    } else {
        opening(text, at, open, close, 1)
    }
}

/// The `close` that ends the `depth`th pair open at `from`.
pub(crate) fn closing(
    text: Text,
    from: usize,
    open: char,
    close: char,
    mut depth: usize,
) -> Option<usize> {
    for (offset, ch) in text.slice().chars_at(from).enumerate() {
        if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(from + offset);
            }
        } else if ch == open {
            depth += 1;
        }
    }
    None
}

/// The `open` that starts the `depth`th pair around the text just before `from`.
pub(crate) fn opening(
    text: Text,
    from: usize,
    open: char,
    close: char,
    mut depth: usize,
) -> Option<usize> {
    let mut chars = text.slice().chars_at(from);
    let mut pos = from;
    while let Some(ch) = chars.prev() {
        pos -= 1;
        if ch == open {
            depth -= 1;
            if depth == 0 {
                return Some(pos);
            }
        } else if ch == close {
            depth += 1;
        }
    }
    None
}

/// The next `open` after `from` that the text between does not close.
pub(crate) fn opening_ahead(text: Text, from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (offset, ch) in text.slice().get_chars_at(from + 1)?.enumerate() {
        if ch == open {
            if depth == 0 {
                return Some(from + 1 + offset);
            }
            depth -= 1;
        } else if ch == close {
            depth += 1;
        }
    }
    None
}
