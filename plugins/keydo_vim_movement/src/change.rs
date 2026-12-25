//! Changes as data, so `.` can make the last one again.

use crate::block::BlockSize;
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
    /// Typing beside a block, on all of its lines.
    InsertBlock {
        size: BlockSize,
        append: bool,
    },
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
        matches!(self, Self::InsertBlock { .. } | Self::Operate { target: Target::Block(_), .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) kind: ChangeKind,
    pub(crate) count: Option<usize>,
    pub(crate) register: Option<char>,
    /// What was typed, for a change that ended in insert mode.
    pub(crate) typed: Option<Typed>,
}

/// What typing did around where it began.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Typed {
    pub(crate) text: String,
    /// The characters deleted on the line before where typing began, and after it.
    pub(crate) deleted_before: usize,
    pub(crate) deleted_after: usize,
}

impl Typed {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
