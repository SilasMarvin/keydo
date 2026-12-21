//! Tree-sitter "object" selection transforms: grow, shrink, and step between
//! syntax nodes.
//!
//! These are pure functions over a parsed [`Syntax`] tree and a [`Selection`].
//! The editor wrappers in [`crate::tui::widget::editor`] own the buffer lock and
//! the expansion history; everything here is a stateless map from one selection
//! to the next.

use ropey::RopeSlice;
use tree_house::tree_sitter::Node;

use crate::movement::Direction;
use crate::movement::Movement;
use crate::selection::Range;
use crate::selection::Selection;
use crate::syntax::Syntax;

/// Grow every range to the smallest syntax node strictly larger than it.
///
/// A range that already spans a node exactly grows to that node's parent, so
/// repeating the motion walks steadily up the tree rather than re-selecting the
/// same span.
pub fn expand_selection(syntax: &Syntax, text: RopeSlice, selection: Selection) -> Selection {
    selection.transform(|range| {
        let from = text.char_to_byte(range.from());
        let to = text.char_to_byte(range.to());
        let Some(mut node) = syntax.node_for_byte_range(from..to) else {
            return range;
        };
        while node.start_byte() as usize == from && node.end_byte() as usize == to {
            match node.parent() {
                Some(parent) => node = parent,
                None => return range,
            }
        }
        Range::from_node(node, text, range.direction())
    })
}

/// Shrink every range to its first child node, leaving it on the current node
/// when that node is a leaf.
pub fn shrink_selection(syntax: &Syntax, text: RopeSlice, selection: Selection) -> Selection {
    selection.transform(|range| {
        let from = text.char_to_byte(range.from());
        let to = text.char_to_byte(range.to());
        let Some(node) = syntax.node_for_byte_range(from..to) else {
            return range;
        };
        let target = node.child(0).unwrap_or(node);
        Range::from_node(target, text, range.direction())
    })
}

/// Move every range to its next sibling node, climbing to an ancestor's sibling
/// when the current node is the last child.
pub fn select_next_sibling(syntax: &Syntax, text: RopeSlice, selection: Selection) -> Selection {
    select_sibling(syntax, text, selection, true)
}

/// Move every range to its previous sibling node, climbing to an ancestor's
/// sibling when the current node is the first child.
pub fn select_prev_sibling(syntax: &Syntax, text: RopeSlice, selection: Selection) -> Selection {
    select_sibling(syntax, text, selection, false)
}

fn select_sibling(
    syntax: &Syntax,
    text: RopeSlice,
    selection: Selection,
    forward: bool,
) -> Selection {
    selection.transform(|range| {
        let from = text.char_to_byte(range.from());
        let to = text.char_to_byte(range.to());
        let Some(node) = syntax.node_for_byte_range(from..to) else {
            return range;
        };
        match sibling_in_direction(node, forward) {
            Some(sibling) => Range::from_node(sibling, text, range.direction()),
            None => range,
        }
    })
}

/// The nearest sibling on the requested side, walking up through parents until
/// an ancestor has a sibling there.
fn sibling_in_direction<'tree>(mut node: Node<'tree>, forward: bool) -> Option<Node<'tree>> {
    loop {
        let sibling = if forward { node.next_sibling() } else { node.prev_sibling() };
        if let Some(sibling) = sibling {
            return Some(sibling);
        }
        node = node.parent()?;
    }
}

/// Move every range past the end of the named node it is in, or onto that node's start when
/// `direction` is backward, climbing to the parent's start from a node's own start. Extends
/// instead with [`Movement::Extend`].
///
/// Partly derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/movement.rs>
pub fn move_to_node_boundary(
    syntax: &Syntax,
    text: RopeSlice,
    selection: Selection,
    direction: Direction,
    movement: Movement,
) -> Selection {
    selection.transform(|range| {
        let from = text.char_to_byte(range.from()) as u32;
        let to = text.char_to_byte(range.to()) as u32;
        let Some(node) = syntax.named_descendant_for_byte_range(from, to) else {
            return range;
        };
        let mut head = match direction {
            Direction::Forward => text.byte_to_char(node.end_byte() as usize),
            Direction::Backward => {
                let start = text.byte_to_char(node.start_byte() as usize);
                if start == range.cursor(text) {
                    let parent = parent_starting_before(&node).unwrap_or(node);
                    text.byte_to_char(parent.start_byte() as usize)
                } else {
                    start
                }
            }
        };
        let after = (head + 1).min(text.len_chars());
        match movement {
            Movement::Move if range.direction() == Direction::Forward => Range::new(head, after),
            Movement::Move => Range::new(after, head),
            Movement::Extend => {
                if head >= range.anchor {
                    head = after;
                }
                Range::new(range.anchor, head)
            }
        }
    })
}

/// The nearest named ancestor of `node` that starts before it.
fn parent_starting_before<'tree>(node: &Node<'tree>) -> Option<Node<'tree>> {
    let start = node.start_byte();
    let mut node = node.parent()?;
    while node.start_byte() >= start || !node.is_named() {
        node = node.parent()?;
    }
    Some(node)
}
