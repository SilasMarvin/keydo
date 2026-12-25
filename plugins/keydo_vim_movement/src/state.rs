//! What Vim remembers between keys: per window, the command being typed and the visual or insert
//! session; per buffer, the undo groups; and for the whole editor, the registers, the last
//! find and the last change.

use keydo_core::buffer::BufferId;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::history::RevisionId;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use crate::carets::Shape;
use crate::edit::repeat::LastChange;
use crate::motion::Find;
use crate::operator::Operator;
use crate::register::Registers;

/// The part of a command typed before the key that finishes it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) operator: Option<Operator>,
    pub(crate) count: Option<usize>,
    pub(crate) register: Option<char>,
}

/// The column that keeps to the ends of lines, as after `$`.
pub(crate) const LINE_ENDS: usize = usize::MAX;

/// One end that stays, one that moves, and the column vertical motions keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Caret {
    pub(crate) anchor: usize,
    pub(crate) cursor: usize,
    /// As drawn, or [`LINE_ENDS`].
    pub(crate) column: Option<usize>,
}

impl Caret {
    pub(crate) fn at(cursor: usize) -> Self {
        Self { anchor: cursor, cursor, column: None }
    }

    pub(crate) fn from(&self) -> usize {
        self.anchor.min(self.cursor)
    }

    pub(crate) fn to(&self) -> usize {
        self.anchor.max(self.cursor)
    }
}

/// The carets of a selection the editor shows otherwise: whole lines, or a block's.
#[derive(Debug, Clone)]
pub(crate) struct ShownSelection {
    /// The selection shown for `carets`, which are stale once it is no longer the editor's.
    pub(crate) shown: Selection,
    pub(crate) carets: Vec<Caret>,
    pub(crate) primary: usize,
}

/// A position that edits elsewhere in the text leave as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) line: usize,
    /// In characters.
    pub(crate) offset: usize,
}

/// A [`Caret`] of a selection that is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LastCaret {
    pub(crate) anchor: Place,
    pub(crate) cursor: Place,
    pub(crate) column: Option<usize>,
}

/// The last visual selection, for `gv`.
#[derive(Debug, Clone)]
pub(crate) struct LastVisual {
    pub(crate) buffer: BufferId,
    pub(crate) carets: Vec<LastCaret>,
    pub(crate) primary: usize,
    pub(crate) shape: Shape,
}

/// How insert mode was entered, for what leaving it does besides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entered {
    Insert,
    /// By `c`, whose indentation goes when nothing is typed after it.
    Change,
    /// With a cursor on each line of a block, of which one is left, at `home` if anything was
    /// typed.
    Block {
        home: Option<usize>,
    },
}

/// Insert mode, from the key that entered it.
#[derive(Debug, Clone)]
pub(crate) struct InsertSession {
    pub(crate) buffer: BufferId,
    /// The revision before the command that entered it, where one undo goes back to.
    pub(crate) undo_to: RevisionId,
    /// The revision typing began at.
    pub(crate) began: RevisionId,
    pub(crate) entered: Entered,
    /// The command that entered it, and what was typed so far, for `.`.
    pub(crate) change: LastChange,
    /// What `.` repeats if nothing is typed, after an arrow key started this.
    pub(crate) before: Option<LastChange>,
}

#[derive(Default)]
pub(crate) struct WindowState {
    pub(crate) pending: Pending,
    pub(crate) shown: Option<ShownSelection>,
    pub(crate) last_visual: Option<LastVisual>,
    pub(crate) insert: Option<InsertSession>,
}

#[derive(Default)]
pub(crate) struct SharedState {
    pub(crate) registers: Registers,
    pub(crate) last_find: Option<Find>,
    pub(crate) last_change: Option<LastChange>,
}

/// The most changes a buffer remembers; older ones undo a revision at a time.
const GROUPS_KEPT: usize = 1000;

/// The revisions a command made.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UndoGroup {
    pub(crate) from: RevisionId,
    pub(crate) to: RevisionId,
    /// A block's change had a cursor on each line, of which one is left.
    pub(crate) blockwise: bool,
}

/// The revisions each command made to a buffer, so undo takes them back together.
#[derive(Default)]
pub(crate) struct UndoGroups {
    groups: Vec<UndoGroup>,
}

impl UndoGroups {
    pub(crate) fn record(&mut self, group: UndoGroup) {
        // A new change from `from` replaces what redo would have done from there.
        self.groups.retain(|kept| kept.from != group.from);
        self.groups.push(group);
        if self.groups.len() > GROUPS_KEPT {
            self.groups.remove(0);
        }
    }

    pub(crate) fn ending_at(&self, to: RevisionId) -> Option<UndoGroup> {
        self.groups.iter().rev().find(|group| group.to == to).copied()
    }

    pub(crate) fn starting_at(&self, from: RevisionId) -> Option<UndoGroup> {
        self.groups.iter().rev().find(|group| group.from == from).copied()
    }
}

/// Runs `f` on the window's state, or gives `R`'s default when the window's extensions are held.
pub(crate) fn window<R: Default>(
    ctx: &mut CtxMut<'_, Of<Editor>>,
    f: impl FnOnce(&mut WindowState) -> R,
) -> R {
    match ctx.write_extensions() {
        Some(mut extensions) => f(extensions.get_or_default::<WindowState>()),
        None => R::default(),
    }
}

/// Runs `f` on the state windows share, or gives `R`'s default when the extensions are held.
pub(crate) fn shared<R: Default>(
    ctx: &mut CtxMut<'_, Of<Editor>>,
    f: impl FnOnce(&mut SharedState) -> R,
) -> R {
    match ctx.write_global_extensions() {
        Some(mut extensions) => f(extensions.get_or_default::<SharedState>()),
        None => R::default(),
    }
}
