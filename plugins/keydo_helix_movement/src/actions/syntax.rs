//! Tree-sitter selection actions: grow/shrink the selection to syntax nodes
//! and step between siblings.
//!
//! These compose two core primitives — the pure `keydo_core::object` transforms
//! and the per-widget extension bag — with no syntax-specific state in core. The
//! expand/shrink history lives in `ExpandHistory`, which this plugin stashes in
//! the document's [`Extensions`](keydo_core::extensions::Extensions) keyed by its
//! own type.
//!
//! Each is a single action used in both normal and select mode — selecting a
//! node replaces the selection outright, so there is no separate extend variant
//! the way the cursor motions have.

use keydo_core::extensions::Extensible;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::object;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::last_motion::make_motion;

editor_action!(
    MoveToParentNodeEnd,
    "keydo_helix_movement.move_to_parent_node_end",
    "Move to Parent Node End",
    "Move each cursor past the end of the syntax node it is in.",
    "Movement",
    |editor, ctx| make_motion(editor, ctx, Movement::Move, |editor, behaviour, _ctx| {
        move_to_node_boundary(editor, Direction::Forward, behaviour)
    })
);

editor_action!(
    MoveToParentNodeStart,
    "keydo_helix_movement.move_to_parent_node_start",
    "Move to Parent Node Start",
    "Move each cursor to the start of the syntax node it is in.",
    "Movement",
    |editor, ctx| make_motion(editor, ctx, Movement::Move, |editor, behaviour, _ctx| {
        move_to_node_boundary(editor, Direction::Backward, behaviour)
    })
);

editor_action!(
    ExtendToParentNodeEnd,
    "keydo_helix_movement.extend_to_parent_node_end",
    "Extend to Parent Node End",
    "Extend each selection past the end of the syntax node it is in.",
    "Selection",
    |editor, ctx| make_motion(editor, ctx, Movement::Extend, |editor, behaviour, _ctx| {
        move_to_node_boundary(editor, Direction::Forward, behaviour)
    })
);

editor_action!(
    ExtendToParentNodeStart,
    "keydo_helix_movement.extend_to_parent_node_start",
    "Extend to Parent Node Start",
    "Extend each selection to the start of the syntax node it is in.",
    "Selection",
    |editor, ctx| make_motion(editor, ctx, Movement::Extend, |editor, behaviour, _ctx| {
        move_to_node_boundary(editor, Direction::Backward, behaviour)
    })
);

/// Moves every range past the end of the syntax node it is in, or to its start; extends instead
/// with [`Movement::Extend`]. Without a syntax tree, nothing moves.
fn move_to_node_boundary(editor: &mut Editor, direction: Direction, movement: Movement) {
    let moved = {
        let buffer = editor.document().buffer().read();
        let Some(syntax) = buffer.syntax() else {
            return;
        };
        let selection = editor.document().selection().clone();
        object::move_to_node_boundary(
            syntax,
            buffer.rope().slice(..),
            selection,
            direction,
            movement,
        )
    };
    editor.set_selection(moved);
}

/// Per-editor stack of selections grown past by [`ExpandSelection`], so
/// [`ShrinkSelection`] can retrace the exact path back down. Stored in the
/// editor's extension bag — core has no knowledge of it.
#[derive(Default)]
struct ExpandHistory {
    stack: Vec<Selection>,
}

editor_action!(
    ExpandSelection,
    "keydo_helix_movement.expand_selection",
    "Expand Selection",
    "Grow the selection to the surrounding syntax node.",
    "Selection",
    |editor, ctx| make_motion(editor, ctx, Movement::Move, |editor, _behaviour, _ctx| {
        expand_selection(editor)
    })
);

editor_action!(
    ShrinkSelection,
    "keydo_helix_movement.shrink_selection",
    "Shrink Selection",
    "Shrink the selection back toward the cursor along the expansion path.",
    "Selection",
    |editor, ctx| make_motion(editor, ctx, Movement::Move, |editor, _behaviour, _ctx| {
        shrink_selection(editor)
    })
);

editor_action!(
    SelectNextSibling,
    "keydo_helix_movement.select_next_sibling",
    "Select Next Sibling",
    "Move the selection to the next sibling syntax node.",
    "Selection",
    |editor, ctx| make_motion(editor, ctx, Movement::Move, |editor, _behaviour, _ctx| {
        select_sibling(editor, true)
    })
);

editor_action!(
    SelectPrevSibling,
    "keydo_helix_movement.select_prev_sibling",
    "Select Previous Sibling",
    "Move the selection to the previous sibling syntax node.",
    "Selection",
    |editor, ctx| make_motion(editor, ctx, Movement::Move, |editor, _behaviour, _ctx| {
        select_sibling(editor, false)
    })
);

/// Grow the selection to the surrounding node, remembering the prior selection
/// for [`shrink_selection`]. No-op without a parsed syntax tree.
fn expand_selection(editor: &mut Editor) {
    let current = editor.document().selection().clone();
    let expanded = {
        let buffer = editor.document().buffer().read();
        let Some(syntax) = buffer.syntax() else {
            return;
        };
        object::expand_selection(syntax, buffer.rope().slice(..), current.clone())
    };

    if expanded != current {
        editor
            .document_mut()
            .extensions_mut()
            .get_or_default::<ExpandHistory>()
            .stack
            .push(current);
        editor.set_selection(expanded);
    }
}

/// Shrink the selection back toward the cursor. Retraces the expansion history
/// while the remembered selection still sits inside the current one; once the
/// user has moved off that path, falls back to selecting the first child.
fn shrink_selection(editor: &mut Editor) {
    let current = editor.document().selection().clone();

    let restored = {
        let history = editor.document_mut().extensions_mut().get_or_default::<ExpandHistory>();
        match history.stack.last() {
            Some(prev) if current.contains(prev) => history.stack.pop(),
            // The current selection left the expansion path: the history is stale.
            Some(_) => {
                history.stack.clear();
                None
            }
            None => None,
        }
    };
    if let Some(prev) = restored {
        editor.set_selection(prev);
        return;
    }

    let shrunk = {
        let buffer = editor.document().buffer().read();
        let Some(syntax) = buffer.syntax() else {
            return;
        };
        object::shrink_selection(syntax, buffer.rope().slice(..), current)
    };
    editor.set_selection(shrunk);
}

/// Move the selection to its next/previous sibling node. No-op without a parsed
/// syntax tree.
fn select_sibling(editor: &mut Editor, forward: bool) {
    let current = editor.document().selection().clone();
    let sibling = {
        let buffer = editor.document().buffer().read();
        let Some(syntax) = buffer.syntax() else {
            return;
        };
        let slice = buffer.rope().slice(..);
        if forward {
            object::select_next_sibling(syntax, slice, current)
        } else {
            object::select_prev_sibling(syntax, slice, current)
        }
    };
    editor.set_selection(sibling);
}
