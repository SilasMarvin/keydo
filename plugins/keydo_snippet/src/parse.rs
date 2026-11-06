//! The LSP snippet grammar, read leniently: whatever does not parse is text.

use std::collections::HashMap;
use std::mem;

use super::Element;

pub(super) fn snippet(text: &str) -> Vec<Element> {
    let chars: Vec<char> = text.chars().collect();
    let mut parser = Parser { chars: &chars, at: 0, read: HashMap::new() };
    parser.elements(false)
}

struct Parser<'a> {
    chars: &'a [char],
    at: usize,
    /// What each `$` read as and where it ended, so a rewind reads none of them twice.
    read: HashMap<usize, Option<(Element, usize)>>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Elements up to the end, or up to an unescaped `}` when `nested`, which is left unread.
    fn elements(&mut self, nested: bool) -> Vec<Element> {
        let mut elements = Vec::new();
        let mut text = String::new();
        while let Some(next) = self.peek() {
            match next {
                '}' if nested => break,
                '\\' if matches!(self.peek_at(1), Some('$' | '}' | '\\')) => {
                    text.extend(self.peek_at(1));
                    self.at += 2;
                }
                '$' => match self.dollar() {
                    Some(element) => {
                        if !text.is_empty() {
                            elements.push(Element::Text(mem::take(&mut text)));
                        }
                        elements.push(element);
                    }
                    None => {
                        text.push('$');
                        self.at += 1;
                    }
                },
                _ => {
                    text.push(next);
                    self.at += 1;
                }
            }
        }
        if !text.is_empty() {
            elements.push(Element::Text(text));
        }
        elements
    }

    /// What the `$` at the cursor starts, read past; `None`, reading nothing, if nothing whole.
    fn dollar(&mut self) -> Option<Element> {
        let start = self.at;
        if let Some(read) = self.read.get(&start) {
            let (element, end) = read.clone()?;
            self.at = end;
            return Some(element);
        }
        let element = self.after_dollar();
        let read = element.clone().map(|element| (element, self.at));
        self.read.insert(start, read);
        if element.is_none() {
            self.at = start;
        }
        element
    }

    fn after_dollar(&mut self) -> Option<Element> {
        match self.peek_at(1)? {
            digit if digit.is_ascii_digit() => {
                self.at += 1;
                let number = self.number()?;
                Some(Element::Tabstop { number, placeholder: Vec::new() })
            }
            first if is_name_start(first) => {
                self.at += 1;
                Some(Element::Variable { name: self.name(), default: None })
            }
            '{' => {
                self.at += 2;
                match self.peek()? {
                    digit if digit.is_ascii_digit() => self.tabstop(),
                    first if is_name_start(first) => self.variable(),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The rest of `${N…}`, from the number on.
    fn tabstop(&mut self) -> Option<Element> {
        let number = self.number()?;
        let placeholder = match self.peek()? {
            ':' => {
                self.at += 1;
                self.elements(true)
            }
            '|' => {
                self.at += 1;
                vec![Element::Text(self.choice()?)]
            }
            '/' => {
                self.transform()?;
                Vec::new()
            }
            _ => Vec::new(),
        };
        self.close()?;
        Some(Element::Tabstop { number, placeholder })
    }

    /// The rest of `${NAME…}`, from the name on.
    fn variable(&mut self) -> Option<Element> {
        let name = self.name();
        let default = match self.peek()? {
            ':' => {
                self.at += 1;
                Some(self.elements(true))
            }
            '/' => {
                self.transform()?;
                None
            }
            _ => None,
        };
        self.close()?;
        Some(Element::Variable { name, default })
    }

    /// A choice's first option, read past its closing `|`; nothing here offers the others.
    fn choice(&mut self) -> Option<String> {
        let mut options = vec![String::new()];
        loop {
            match self.peek()? {
                '\\' if matches!(self.peek_at(1), Some('$' | '}' | '\\' | ',' | '|')) => {
                    options.last_mut()?.extend(self.peek_at(1));
                    self.at += 2;
                }
                ',' => {
                    options.push(String::new());
                    self.at += 1;
                }
                '|' => {
                    self.at += 1;
                    return Some(options.swap_remove(0));
                }
                next => {
                    options.last_mut()?.push(next);
                    self.at += 1;
                }
            }
        }
    }

    /// Reads past a `/regex/format/options` transform, which is not applied.
    fn transform(&mut self) -> Option<()> {
        let mut slashes = 0;
        // A format's `${1:/upcase}` holds slashes of its own.
        let mut groups = 0;
        while slashes < 3 {
            match self.peek()? {
                '\\' => self.at += 2,
                '$' if self.peek_at(1) == Some('{') => {
                    groups += 1;
                    self.at += 2;
                }
                '}' if groups > 0 => {
                    groups -= 1;
                    self.at += 1;
                }
                '/' if groups == 0 => {
                    slashes += 1;
                    self.at += 1;
                }
                _ => self.at += 1,
            }
        }
        while self.peek().is_some_and(|option| option.is_ascii_alphabetic()) {
            self.at += 1;
        }
        Some(())
    }

    fn close(&mut self) -> Option<()> {
        (self.peek()? == '}').then(|| self.at += 1)
    }

    fn number(&mut self) -> Option<u32> {
        let mut number: u32 = 0;
        while let Some(digit) = self.peek().and_then(|next| next.to_digit(10)) {
            number = number.checked_mul(10)?.checked_add(digit)?;
            self.at += 1;
        }
        Some(number)
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        while let Some(next) =
            self.peek().filter(|next| next.is_ascii_alphanumeric() || *next == '_')
        {
            name.push(next);
            self.at += 1;
        }
        name
    }
}

fn is_name_start(first: char) -> bool {
    first.is_ascii_alphabetic() || first == '_'
}
