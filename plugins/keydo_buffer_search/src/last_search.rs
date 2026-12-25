//! What a buffer was last searched for.

use std::ops::Range;

use keydo_core::buffer::core::Buffer;
use keydo_core::extensions::Extensible;
use keydo_core::movement::Direction;
use keydo_stdx::rope::RopeRegex;
use ropey::RopeSlice;

use crate::engine::build_regex;

/// A buffer's last search, which `n` and `N` repeat and other plugins can move by.
#[derive(Debug, Clone)]
pub struct LastSearch {
    pub(crate) regex: RopeRegex,
    pub(crate) direction: Direction,
}

impl LastSearch {
    /// A search for `pattern`, which ignores case when it has no uppercase. `None` when it is
    /// empty or not a regular expression.
    pub fn new(pattern: &str, direction: Direction) -> Option<Self> {
        Some(Self { regex: build_regex(pattern)?, direction })
    }

    pub fn of(buffer: &Buffer) -> Option<&Self> {
        buffer.extensions().get()
    }

    /// Makes this the last search of `buffer`.
    pub fn remember(self, buffer: &mut Buffer) {
        buffer.extensions_mut().insert(self);
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// The `count`th match from `from`, not counting one that starts there. Goes around the ends of
    /// the text. A `count` of 0 is taken as 1.
    pub fn nth(
        &self,
        text: RopeSlice<'_>,
        from: usize,
        direction: Direction,
        count: usize,
    ) -> Option<Range<usize>> {
        let count = count.max(1);
        let len = text.len_bytes();
        let from = text.char_to_byte(from.min(text.len_chars()));
        // Another match can start inside one that starts at `from`.
        let after = text.char_to_byte((text.byte_to_char(from) + 1).min(text.len_chars()));
        let all = || self.regex.find_iter(text, 0..len).collect::<Vec<_>>();
        let found = match direction {
            Direction::Forward => {
                let mut passed = 0;
                let ahead = self.regex.find_iter(text, after..len);
                let ahead = ahead
                    .filter(|found| found.start > from)
                    .inspect(|_| passed += 1)
                    .nth(count - 1);
                ahead.or_else(|| {
                    let all = all();
                    let left = (count - 1 - passed).checked_rem(all.len())?;
                    all.into_iter().nth(left)
                })
            }
            Direction::Backward => {
                let all = all();
                let behind = all.partition_point(|found| found.start < from);
                let back = count.checked_rem(all.len())?;
                let nth = (behind + all.len() - back) % all.len();
                all.into_iter().nth(nth)
            }
        }?;
        Some(text.byte_to_char(found.start)..text.byte_to_char(found.end))
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    fn start(from: usize, direction: Direction, count: usize) -> Option<usize> {
        let text = Rope::from_str("ab ab ab\n");
        let search = LastSearch::new("ab", Direction::Forward).expect("a search");
        search.nth(text.slice(..), from, direction, count).map(|found| found.start)
    }

    #[test]
    fn a_match_at_the_cursor_is_passed_over() {
        assert_eq!(start(0, Direction::Forward, 1), Some(3));
        assert_eq!(start(6, Direction::Backward, 1), Some(3));
    }

    #[test]
    fn a_match_the_cursor_is_inside_of_is_behind_it() {
        assert_eq!(start(4, Direction::Backward, 1), Some(3));
    }

    #[test]
    fn counts_go_around_the_ends() {
        assert_eq!(start(0, Direction::Forward, 3), Some(0));
        assert_eq!(start(3, Direction::Forward, 5), Some(0));
        assert_eq!(start(0, Direction::Backward, 1), Some(6));
        assert_eq!(start(3, Direction::Backward, 5), Some(6));
        assert_eq!(start(0, Direction::Forward, 0), Some(3));
    }

    #[test]
    fn a_pattern_that_is_no_regex_is_no_search() {
        assert!(LastSearch::new("(", Direction::Forward).is_none());
        assert!(LastSearch::new("", Direction::Forward).is_none());
    }
}
