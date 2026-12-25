//! The changes that commands make.

use crate::operator::Operator;
use crate::operator::Target;
use crate::state::Entered;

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

/// What a visual mode's command does to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisualCommand {
    Operate(Operator),
    /// `I`, or to `append` `A`, over a block.
    Insert {
        append: bool,
    },
    /// Pastes over the text, which goes to the unnamed register unless `keeps` it.
    Paste {
        keeps: bool,
    },
    Join {
        with_space: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VisualChange {
    pub(crate) command: VisualCommand,
    pub(crate) count: Option<usize>,
    pub(crate) register: Option<char>,
}

/// What making a change came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Made {
    /// Not one that `.` repeats: it failed, or only yanked.
    Nothing,
    Changed,
    /// The cursors are where typing goes.
    Inserting(Entered),
}
