//! Tree-sitter "object" selection transforms: grow, shrink, and step between
//! syntax nodes.
//!
//! These are pure functions over a parsed [`Syntax`] tree and a [`Selection`].
//! The editor wrappers in [`crate::tui::widget::editor`] own the buffer lock and
//! the expansion history; everything here is a stateless map from one selection
//! to the next.

use ropey::RopeSlice;
use tree_house::tree_sitter::Node;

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
