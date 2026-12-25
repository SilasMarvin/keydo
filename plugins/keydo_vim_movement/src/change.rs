//! The changes that commands make.

use crate::operator::Operator;
use crate::operator::Target;

/// Where insert mode starts typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InsertAt {
    Cursor,
    AfterCursor,
    FirstNonBlank,
    LineEnd,
    NewLineBelow,
    NewLineAbove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangeKind {
    Operate {
        operator: Operator,
        target: Target,
    },
    Insert(InsertAt),
    Paste {
        before: bool,
    },
    Join {
        with_space: bool,
    },
    ReplaceChar(char),
    /// `~` in normal mode.
    ToggleChars,
    Add {
        negative: bool,
    },
}

impl ChangeKind {
    /// Whether it changes a block, which leaves one cursor whatever it took.
    pub(crate) fn is_blockwise(self) -> bool {
        matches!(self, Self::Operate { target: Target::Block, .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) kind: ChangeKind,
    pub(crate) count: Option<usize>,
    pub(crate) register: Option<char>,
}
