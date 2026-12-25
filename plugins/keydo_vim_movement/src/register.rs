//! Vim's registers. `"+` and `"*` are read from the system clipboard; what is written to them is
//! also kept here, for `""` to stand for.

use std::collections::HashMap;

/// Text taken by a yank or a delete: one value per cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Yanked {
    pub(crate) values: Vec<String>,
    /// Whole lines, which paste above or below the cursor's.
    pub(crate) linewise: bool,
    /// The lines of a block, one value each.
    pub(crate) blockwise: bool,
}

impl Yanked {
    /// All of it as one text.
    pub(crate) fn text(&self) -> String {
        self.values.join(if self.blockwise { "\n" } else { "" })
    }

    /// What the cursor at `index` of `cursors` pastes: its own value when each has one.
    pub(crate) fn for_cursor(&self, index: usize, cursors: usize) -> String {
        if self.values.len() == cursors { self.values[index].clone() } else { self.text() }
    }

    fn append(&mut self, more: Self) {
        let linewise = self.linewise || more.linewise;
        let end_line = |value: &mut String| {
            if linewise && !value.is_empty() && !value.ends_with('\n') {
                value.push('\n');
            }
        };
        if self.values.len() != more.values.len() {
            self.values = vec![self.text()];
            self.blockwise = false;
        }
        let added =
            if self.values.len() == more.values.len() { more.values } else { vec![more.text()] };
        for (value, added) in self.values.iter_mut().zip(added) {
            end_line(value);
            value.push_str(&added);
            end_line(value);
        }
        self.linewise = linewise;
    }
}

/// How a delete chooses among the registers it fills by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deleted {
    /// Less than a line: the small delete register, `"-`.
    Small,
    /// Lines, or over a motion that counts as such: `"1`, moving the others down.
    Numbered,
}

const UNNAMED: char = '"';

#[derive(Debug, Default)]
pub(crate) struct Registers {
    slots: HashMap<char, Yanked>,
    /// The register `""` stands for: the one last written.
    last: Option<char>,
}

impl Registers {
    pub(crate) fn get(&self, name: Option<char>) -> Option<&Yanked> {
        let name = match name {
            None | Some(UNNAMED) => self.last?,
            Some(name) => name.to_ascii_lowercase(),
        };
        self.slots.get(&name)
    }

    /// Stores a yank into `name`, or into `"0`.
    pub(crate) fn yank(&mut self, name: Option<char>, yanked: Yanked) {
        self.write(name.filter(|name| *name != UNNAMED).unwrap_or('0'), yanked);
    }

    /// Stores a delete into `name` when given, and into the registers `deleted` says.
    pub(crate) fn delete(&mut self, name: Option<char>, yanked: Yanked, deleted: Deleted) {
        let name = name.filter(|name| *name != UNNAMED);
        if deleted == Deleted::Numbered {
            for number in ('2'..='9').rev() {
                let above = char::from(number as u8 - 1);
                if let Some(moved) = self.slots.remove(&above) {
                    self.slots.insert(number, moved);
                }
            }
            self.write('1', yanked.clone());
        } else if name.is_none() {
            self.write('-', yanked.clone());
        }
        if let Some(name) = name {
            self.write(name, yanked);
        }
    }

    fn write(&mut self, name: char, yanked: Yanked) {
        let slot = name.to_ascii_lowercase();
        if name.is_ascii_uppercase() {
            self.slots.entry(slot).or_default().append(yanked);
        } else {
            self.slots.insert(slot, yanked);
        }
        self.last = Some(slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unnamed_register_is_the_system_clipboards_once_that_is_written() {
        let yanked = |text: &str| Yanked { values: vec![text.to_owned()], ..Yanked::default() };
        let mut registers = Registers::default();

        registers.yank(None, yanked("old"));
        registers.yank(Some('+'), yanked("new"));

        assert_eq!(registers.get(None), Some(&yanked("new")));
        assert_eq!(registers.get(Some('0')), Some(&yanked("old")));
    }
}
