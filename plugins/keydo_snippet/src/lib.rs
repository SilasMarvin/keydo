//! Snippets in the LSP grammar: text with tabstops to fill in, Tab moving between them.

mod parse;
pub mod session;

use std::collections::HashMap;
use std::mem;

use keydo_core::indent::Indentation;
use keydo_stdx::range::Range;

/// The most elements a snippet's expansion visits: mirrors of mirrors double it at every level.
const MAX_ELEMENTS: usize = 1 << 16;

/// A snippet, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    elements: Vec<Element>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Element {
    Text(String),
    /// `$1`, `${1:placeholder}`, or a choice, which goes in as its first option.
    Tabstop {
        number: u32,
        placeholder: Vec<Element>,
    },
    /// `$NAME` or `${NAME:default}`.
    Variable {
        name: String,
        default: Option<Vec<Element>>,
    },
}

/// What a snippet's variable stands for where it goes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Variable {
    Set(String),
    /// A variable this editor knows, with nothing to stand for here.
    Unset,
    /// A variable this editor does not know, which goes in as its name.
    Unknown,
}

/// A snippet's text as it goes in, and where its tabstops landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    pub text: String,
    /// In the order Tab visits them, `$0` last; char offsets into `text`.
    pub tabstops: Vec<Tabstop>,
}

/// Every place one tabstop number landed; more than one is a mirror.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tabstop {
    pub number: u32,
    pub ranges: Vec<Range>,
}

/// How a snippet's lines after its first are indented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent<'a> {
    /// As the snippet writes them.
    AsIs,
    /// After `line_indent`, the indentation of the line the snippet goes in on, with the
    /// snippet's own leading whitespace in `indentation`'s style, each tab a level.
    Adjusted { line_indent: &'a str, indentation: Indentation },
}

impl Snippet {
    /// Reads `text` in the LSP snippet grammar; whatever does not parse goes in as text.
    pub fn parse(text: &str) -> Self {
        Self { elements: parse::snippet(text) }
    }

    /// The text, its lines after the first indented as `indent` says and ended with
    /// `line_ending`.
    pub fn expand(
        &self,
        indent: Indent<'_>,
        line_ending: &str,
        variable: impl Fn(&str) -> Variable,
    ) -> Expansion {
        let mut placeholders = HashMap::new();
        first_placeholders(&self.elements, &mut placeholders);
        let mut expanding = Expanding {
            placeholders,
            indent,
            line_ending,
            variable: &variable,
            text: String::new(),
            chars: 0,
            landed: Vec::new(),
            line_start: None,
            filling: Vec::new(),
            visited: 0,
        };
        expanding.elements(&self.elements);
        let Expanding { text, chars, landed, .. } = expanding;

        let mut tabstops: Vec<Tabstop> = Vec::new();
        for (number, range) in landed {
            match tabstops.iter_mut().find(|tabstop| tabstop.number == number) {
                Some(tabstop) => tabstop.ranges.push(range),
                None => tabstops.push(Tabstop { number, ranges: vec![range] }),
            }
        }
        if !tabstops.iter().any(|tabstop| tabstop.number == 0) {
            tabstops.push(Tabstop { number: 0, ranges: vec![Range { start: chars, end: chars }] });
        }
        // Ascending, with `$0` after the rest.
        tabstops.sort_by_key(|tabstop| (tabstop.number == 0, tabstop.number));
        Expansion { text, tabstops }
    }
}

/// The first non-empty placeholder each tabstop number has, which its mirrors repeat.
fn first_placeholders<'a>(elements: &'a [Element], found: &mut HashMap<u32, &'a [Element]>) {
    for element in elements {
        match element {
            Element::Tabstop { number, placeholder } => {
                if !placeholder.is_empty() {
                    found.entry(*number).or_insert(placeholder);
                }
                first_placeholders(placeholder, found);
            }
            Element::Variable { default: Some(default), .. } => first_placeholders(default, found),
            Element::Text(_) | Element::Variable { default: None, .. } => {}
        }
    }
}

struct Expanding<'a, 's> {
    placeholders: HashMap<u32, &'s [Element]>,
    indent: Indent<'a>,
    line_ending: &'a str,
    variable: &'a dyn Fn(&str) -> Variable,
    text: String,
    /// `text`'s length in chars.
    chars: usize,
    landed: Vec<(u32, Range)>,
    /// Where the line being written starts in `text`, while all it has after the line's own
    /// indentation is whitespace; `None` on the first line, which follows the cursor, and when
    /// lines go in as written.
    line_start: Option<usize>,
    /// The tabstops being filled in, so a placeholder that names its own tabstop stops there.
    filling: Vec<u32>,
    visited: usize,
}

impl<'s> Expanding<'_, 's> {
    fn elements(&mut self, elements: &'s [Element]) {
        for element in elements {
            self.visited += 1;
            if self.visited > MAX_ELEMENTS {
                return;
            }
            match element {
                Element::Text(text) => self.push(text),
                Element::Tabstop { number, placeholder } => {
                    let start = self.chars;
                    if !self.filling.contains(number) {
                        let fill = if placeholder.is_empty() {
                            self.placeholders.get(number).copied().unwrap_or(&[])
                        } else {
                            placeholder.as_slice()
                        };
                        self.filling.push(*number);
                        self.elements(fill);
                        self.filling.pop();
                    }
                    self.landed.push((*number, Range { start, end: self.chars }));
                }
                Element::Variable { name, default } => match ((self.variable)(name), default) {
                    (Variable::Set(value), _) => self.push(&value),
                    (Variable::Unset | Variable::Unknown, Some(default)) => self.elements(default),
                    (Variable::Unset, None) => {}
                    (Variable::Unknown, None) => self.push(name),
                },
            }
        }
    }

    fn push(&mut self, text: &str) {
        let mut lines = text.split('\n').peekable();
        let mut first = true;
        while let Some(line) = lines.next() {
            // A server's own `\r\n` goes in as the buffer's line ending.
            let mut line =
                if lines.peek().is_some() { line.strip_suffix('\r').unwrap_or(line) } else { line };
            if !mem::take(&mut first) {
                self.push_raw(self.line_ending);
                if let Indent::Adjusted { line_indent, .. } = self.indent {
                    // From the line's own indent, so the snippet's levels land on tab stops.
                    self.line_start = Some(self.text.len());
                    self.push_raw(line_indent);
                }
            }
            if let Some(line_start) = self.line_start {
                line = self.push_indentation(line_start, line);
            }
            self.push_raw(line);
        }
    }

    /// Puts in the leading whitespace of `line`, which starts the snippet's own indentation of
    /// the line begun at byte `line_start`, in the buffer's style, and returns the rest. A tab
    /// is one level. Once the line has more than whitespace, its indentation is done.
    fn push_indentation<'l>(&mut self, line_start: usize, line: &'l str) -> &'l str {
        let Indent::Adjusted { indentation, .. } = self.indent else { return line };
        let (indent, rest) = indentation.reindent_leading(&self.text[line_start..], line);
        self.push_raw(&indent);
        if !rest.is_empty() {
            self.line_start = None;
        }
        rest
    }

    fn push_raw(&mut self, text: &str) {
        self.text.push_str(text);
        self.chars += text.chars().count();
    }
}

#[cfg(test)]
mod tests;
