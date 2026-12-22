//! Computing a line's indentation from a syntax tree and an indent query, by scope containment.
//!
//! Derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/indent.rs>

use std::collections::HashMap;
use std::ops::Range;

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;
use tree_house::TREE_SITTER_MATCH_LIMIT;
use tree_house::tree_sitter::InactiveQueryCursor;
use tree_house::tree_sitter::Node;

use super::IndentContext;
use super::Indentation;
use super::query::IndentQuery;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;

/// The indentation computed for a line: `align`'s whitespace, then
/// `indent + indent_always - outdent - outdent_always` levels.
#[derive(Default, Debug, PartialEq, Eq, Clone)]
pub(crate) struct ComputedIndent<'a> {
    pub(super) indent: usize,
    pub(super) indent_always: usize,
    pub(super) outdent: usize,
    pub(super) outdent_always: usize,
    /// Kept as whitespace rather than a width so it survives a change of tab width.
    pub(super) align: Option<RopeSlice<'a>>,
}

impl ComputedIndent<'_> {
    fn net_indent(&self) -> isize {
        (self.indent + self.indent_always) as isize
            - ((self.outdent + self.outdent_always) as isize)
    }

    /// This indentation relative to another line's, which is `other_leading_whitespace` in the
    /// text and computed as `other`. `None` when the two align differently.
    pub(super) fn relative_indent(
        &self,
        other: &Self,
        other_leading_whitespace: RopeSlice,
        indentation: &Indentation,
    ) -> Option<String> {
        (self.align == other.align).then(|| {
            indentation.add_levels(
                String::from(other_leading_whitespace),
                self.net_indent() - other.net_indent(),
            )
        })
    }

    pub(super) fn to_string(&self, indentation: &Indentation) -> String {
        let base = self.align.map_or_else(String::new, whitespace_with_same_width);
        indentation.add_levels(base, self.net_indent())
    }
}

/// Whether an indentation is computed for an existing line or for a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Existing,
    NewLine,
}

/// What the scopes around a position give it.
enum Contained<'a> {
    Indent(ComputedIndent<'a>),
    /// Inside an `@opaque` node that began on an earlier line, whose lines keep their own.
    Opaque,
}

/// Tabs and spaces as wide as `text`, whatever the tab width.
fn whitespace_with_same_width(text: RopeSlice) -> String {
    let mut s = String::new();
    for grapheme in text.graphemes() {
        if grapheme == "\t" {
            s.push('\t');
        } else {
            let width = crate::graphemes::grapheme_width(&std::borrow::Cow::from(grapheme));
            s.extend(std::iter::repeat_n(' ', width));
        }
    }
    s
}

#[derive(Debug)]
struct IndentCapture<'a> {
    capture_type: IndentCaptureType<'a>,
    /// `(#set! "scope" "header")`: the scope opens at the captured node's parent's first line, so
    /// a brace-less body's own first line is inside it.
    header: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum IndentCaptureType<'a> {
    Indent,
    IndentAlways,
    Outdent,
    OutdentAlways,
    /// The whitespace before the match's `@anchor` on its line.
    Align(RopeSlice<'a>),
}

/// A capture that moves where the computation starts rather than adding indentation.
#[derive(Debug)]
enum ExtendCapture {
    Extend,
    PreventOnce,
}

/// The captures of one run of an indent query, by node id, with predicates applied.
#[derive(Debug)]
struct IndentQueryResult<'a> {
    indent_captures: HashMap<usize, Vec<IndentCapture<'a>>>,
    extend_captures: HashMap<usize, Vec<ExtendCapture>>,
    opaque_ranges: Vec<Range<u32>>,
}

/// The line `node` starts on once a line break is inserted at `new_line_byte_pos`.
pub(super) fn node_start_line(
    text: RopeSlice,
    node: &Node,
    new_line_byte_pos: Option<u32>,
) -> usize {
    let line = text.byte_to_line(node.start_byte() as usize);
    line + new_line_byte_pos.is_some_and(|pos| node.start_byte() >= pos) as usize
}

/// The line `node` ends on once a line break is inserted at `new_line_byte_pos`.
pub(super) fn node_end_line(text: RopeSlice, node: &Node, new_line_byte_pos: Option<u32>) -> usize {
    let line = text.byte_to_line(node.end_byte() as usize);
    line + new_line_byte_pos.is_some_and(|pos| node.end_byte() > pos) as usize
}

fn query_indents<'a>(
    query: &IndentQuery,
    root: &Node,
    text: RopeSlice<'a>,
    range: Range<u32>,
    new_line_byte_pos: Option<u32>,
) -> IndentQueryResult<'a> {
    let mut indent_captures: HashMap<usize, Vec<IndentCapture>> = HashMap::new();
    let mut extend_captures: HashMap<usize, Vec<ExtendCapture>> = HashMap::new();
    let mut opaque_ranges: Vec<Range<u32>> = Vec::new();

    let mut cursor = InactiveQueryCursor::new(range, TREE_SITTER_MATCH_LIMIT).execute_query(
        &query.query,
        root,
        text,
    );

    while let Some(m) = cursor.next_match() {
        if query
            .predicates
            .get(&m.pattern())
            .is_some_and(|preds| !preds.are_satisfied(&m, text, new_line_byte_pos))
        {
            continue;
        }
        // Held back until the match's `@anchor` is known.
        let mut added_indent_captures: Vec<(usize, IndentCapture)> = Vec::new();
        let mut anchor: Option<&Node> = None;
        for matched_node in m.matched_nodes() {
            let node_id = matched_node.node.id();
            let capture = Some(matched_node.capture);
            let capture_type = if capture == query.indent_capture {
                IndentCaptureType::Indent
            } else if capture == query.indent_always_capture {
                IndentCaptureType::IndentAlways
            } else if capture == query.outdent_capture {
                IndentCaptureType::Outdent
            } else if capture == query.outdent_always_capture {
                IndentCaptureType::OutdentAlways
            } else if capture == query.align_capture {
                IndentCaptureType::Align(RopeSlice::from(""))
            } else if capture == query.anchor_capture {
                if anchor.is_some() {
                    tracing::error!("invalid indent query: more than one @anchor in a match");
                } else {
                    anchor = Some(&matched_node.node);
                }
                continue;
            } else if capture == query.extend_capture {
                extend_captures.entry(node_id).or_default().push(ExtendCapture::Extend);
                continue;
            } else if capture == query.extend_prevent_once_capture {
                extend_captures.entry(node_id).or_default().push(ExtendCapture::PreventOnce);
                continue;
            } else if capture == query.opaque_capture {
                opaque_ranges.push(matched_node.node.start_byte()..matched_node.node.end_byte());
                continue;
            } else {
                // Captures for predicates such as `#match?`.
                continue;
            };

            let header = query.header_patterns.contains(&m.pattern());
            added_indent_captures.push((node_id, IndentCapture { capture_type, header }));
        }
        for (node_id, mut capture) in added_indent_captures {
            if let IndentCaptureType::Align(_) = capture.capture_type {
                let Some(anchor) = anchor else {
                    tracing::error!("invalid indent query: @align without an @anchor");
                    continue;
                };
                let line_start = text.line_to_byte(text.byte_to_line(anchor.start_byte() as usize));
                capture.capture_type = IndentCaptureType::Align(
                    text.byte_slice(line_start..anchor.start_byte() as usize),
                );
            }
            indent_captures.entry(node_id).or_default().push(capture);
        }
    }

    let result = IndentQueryResult { indent_captures, extend_captures, opaque_ranges };
    tracing::trace!("indent result = {result:?}");
    result
}

/// The smallest node spanning `byte_pos`. Unlike tree-sitter's lookup, it isn't stopped by a
/// zero-width token at `byte_pos`, like the newline a layout scanner emits before a keyword.
fn node_at<'a>(root: &Node<'a>, byte_pos: u32) -> Option<Node<'a>> {
    let mut node = root.descendant_for_byte_range(byte_pos, byte_pos)?;
    while let Some(child) =
        node.children().find(|child| child.start_byte() <= byte_pos && byte_pos < child.end_byte())
    {
        node = child;
    }
    Some(node)
}

fn is_extra(node: &Node) -> bool {
    node.is_extra() && node.kind() != "ERROR"
}

/// Moves `node` to the innermost ancestor of `deepest_preceding` below it that an `@extend`
/// capture extends over `line`. Returns whether it moved.
fn extend_nodes<'a>(
    node: &mut Node<'a>,
    mut deepest_preceding: Node<'a>,
    extend_captures: &HashMap<usize, Vec<ExtendCapture>>,
    text: RopeSlice,
    line: usize,
    indentation: &Indentation,
) -> bool {
    let mut stop_extend = false;
    // Ancestors may also span trailing comments.
    let content_end_line = text.byte_to_line(deepest_preceding.end_byte() as usize);

    while deepest_preceding != *node {
        let mut extend_node = false;
        // Set when captured, whether or not the node ends up extended.
        let mut node_captured = false;
        if let Some(captures) = extend_captures.get(&deepest_preceding.id()) {
            for capture in captures {
                match capture {
                    ExtendCapture::PreventOnce => stop_extend = true,
                    ExtendCapture::Extend => {
                        node_captured = true;
                        // On the node's last line, or indented deeper than its first.
                        if content_end_line == line {
                            extend_node = true;
                        } else {
                            let start = text.byte_to_line(deepest_preceding.start_byte() as usize);
                            let cursor_indent = indentation.level_of(text.line(line));
                            let node_indent = indentation.level_of(text.line(start));
                            extend_node |= cursor_indent > node_indent;
                        }
                    }
                }
            }
        }
        if node_captured && stop_extend {
            stop_extend = false;
        } else if extend_node && !stop_extend {
            *node = deepest_preceding;
            return true;
        }
        // In a tree with a syntax error a descendant of `node` may have no parent.
        deepest_preceding = match deepest_preceding.parent() {
            Some(parent) => parent,
            None => return false,
        }
    }
    false
}

/// The last child of `node` before `byte_pos`, skipping extras. If the parser closed both `node`
/// and the child before it with MISSING tokens, that child is the innermost open node instead.
fn last_child<'a>(node: &Node<'a>, byte_pos: u32) -> Option<Node<'a>> {
    let mut children =
        node.children().filter(|child| child.end_byte() <= byte_pos && !is_extra(child));
    let mut last = children.next()?;
    let mut prev = None;
    for child in children {
        prev = Some(std::mem::replace(&mut last, child));
    }
    match prev {
        Some(prev)
            if last.is_missing() && prev.end_byte() == last.start_byte() && is_unclosed(&prev) =>
        {
            Some(prev)
        }
        _ => Some(last),
    }
}

/// Whether `node` is an ERROR or its last token is MISSING.
fn is_unclosed(node: &Node) -> bool {
    let mut node = node.clone();
    loop {
        if node.is_missing() || node.kind() == "ERROR" {
            return true;
        }
        match node.children().filter(|child| !is_extra(child)).last() {
            Some(child) => node = child,
            None => return false,
        }
    }
}

/// The sibling right after the first ancestor of `deepest_preceding` that ends before
/// `byte_pos`: the body a new line typed after a header (`while (c)`, `if x:`) opens. Whether it
/// is a body is the query's call, through `(#set! "scope" "header")`.
fn candidate_body_for_new_line<'a>(
    deepest_preceding: &Node<'a>,
    byte_pos: u32,
) -> Option<Node<'a>> {
    let mut node = deepest_preceding.clone();
    while let Some(parent) = node.parent() {
        // An ancestor past the cursor contains the new line, which the containment walk handles.
        if node.end_byte() > byte_pos {
            break;
        }
        // Only the immediate next sibling, so an `else` arm is never mistaken for the body.
        let mut cursor = parent.walk();
        if cursor.goto_first_child() {
            loop {
                if cursor.node().id() == node.id() {
                    if cursor.goto_next_sibling() {
                        // Step over a trailing comment on the header line.
                        while is_extra(&cursor.node())
                            && cursor.node().end_byte() <= byte_pos
                            && cursor.goto_next_sibling()
                        {}
                        let child = cursor.node();
                        if child.start_byte() >= byte_pos {
                            return Some(child);
                        }
                    }
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        node = parent;
    }
    None
}

/// Where the computation starts and what it needs.
struct IndentStart<'a, 'b> {
    node: Node<'a>,
    captures: HashMap<usize, Vec<IndentCapture<'b>>>,
    opaque_ranges: Vec<Range<u32>>,
    /// The node was extended past its end and no delimiter closes it.
    open_ended: bool,
}

fn init_indent_query<'a, 'b>(
    query: &IndentQuery,
    root: &Node<'a>,
    text: RopeSlice<'b>,
    indentation: &Indentation,
    line: usize,
    byte_pos: u32,
    new_line_byte_pos: Option<u32>,
) -> Option<IndentStart<'a, 'b>> {
    let mut node = node_at(root, byte_pos)?;

    // The query range must reach every node right before the position, in case one is extended.
    let mut deepest_preceding = last_child(&node, byte_pos);
    while let Some(last) = deepest_preceding.as_ref().and_then(|prec| last_child(prec, byte_pos)) {
        deepest_preceding = Some(last);
    }
    // Reaching the body a new line opens brings in its `header` annotation.
    let candidate_body = new_line_byte_pos
        .and(deepest_preceding.as_ref())
        .and_then(|dp| candidate_body_for_new_line(dp, byte_pos));
    let upper = candidate_body
        .as_ref()
        .map_or(byte_pos + 1, |body| (body.start_byte() + 1).max(byte_pos + 1));
    let query_range =
        deepest_preceding.as_ref().map_or(byte_pos..upper, |prec| prec.byte_range().end - 1..upper);
    let query_result = query_indents(query, root, text, query_range, new_line_byte_pos);
    let extend_captures = query_result.extend_captures;
    let opaque_ranges = query_result.opaque_ranges;

    // A new line opening a header-scoped body is indented by that body's scope.
    let descended = candidate_body
        .as_ref()
        .filter(|body| {
            query_result
                .indent_captures
                .get(&body.id())
                .is_some_and(|defs| defs.iter().any(|c| c.header))
        })
        .map(|body| node = body.clone())
        .is_some();

    // A node the parser closed with a zero-width MISSING token, like `struct S {`, is still open.
    if let Some(missing) = deepest_preceding
        .as_ref()
        .filter(|node| !descended && new_line_byte_pos.is_some() && node.is_missing())
    {
        // The token may be wrapped in a node of its own.
        let mut open = missing.parent();
        while let Some(parent) = open
            .as_ref()
            .filter(|node| node.start_byte() == missing.start_byte())
            .and_then(|node| node.parent())
        {
            open = Some(parent);
        }
        if let Some(open) = open {
            return Some(IndentStart {
                node: open,
                captures: query_result.indent_captures,
                opaque_ranges,
                open_ended: true,
            });
        }
    }

    // An unclosed `{`, `(` or `[` typed without auto-pairs sits in an ERROR; indent as if closed.
    if let Some(open) = deepest_preceding.as_ref().filter(|node| {
        !descended
            && new_line_byte_pos.is_some()
            && matches!(node.kind(), "{" | "(" | "[")
            && text.byte_to_line(node.start_byte() as usize) == line
            && node.parent().is_some_and(|parent| parent.kind() == "ERROR")
    }) {
        let mut captures = query_result.indent_captures;
        captures
            .entry(open.id())
            .or_default()
            .push(IndentCapture { capture_type: IndentCaptureType::Indent, header: false });
        return Some(IndentStart { node: open.clone(), captures, opaque_ranges, open_ended: true });
    }

    let mut extended = false;
    if let Some(deepest_preceding) = deepest_preceding
        && !descended
    {
        extended =
            extend_nodes(&mut node, deepest_preceding, &extend_captures, text, line, indentation);
    }
    let delimited = {
        let mut children = node.children().filter(|child| !is_extra(child));
        match (children.next(), children.last()) {
            (Some(first), Some(last)) => !first.is_named() && !last.is_named(),
            _ => false,
        }
    };
    Some(IndentStart {
        node,
        captures: query_result.indent_captures,
        opaque_ranges,
        open_ended: extended && !delimited,
    })
}

/// Whether `byte_pos` is inside an `@opaque` node `start..end` that began on an earlier line.
fn opaque_hit(start: u32, end: u32, byte_pos: u32, text: RopeSlice) -> bool {
    start <= byte_pos
        && byte_pos < end
        && text.byte_to_line(start as usize) < text.byte_to_line(byte_pos as usize)
}

/// The indent query and tree for `byte_pos`, and whether they are an injected language's: those
/// of [`Syntax::indent_layer`], or the document's when that layer's language has no indent query.
fn layer_at<'q, 't>(
    query: &'q IndentQuery,
    syntax: &'t Syntax,
    languages: &'q LanguageRegistry,
    byte_pos: u32,
) -> (&'q IndentQuery, Node<'t>, bool) {
    let layer = syntax.indent_layer(byte_pos);
    let injected = (layer != syntax.root_layer())
        .then(|| languages.indent_query(syntax.layer_language(layer)).zip(syntax.layer_tree(layer)))
        .flatten();
    match injected {
        Some((query, tree)) => (query, tree.root_node(), true),
        None => (query, syntax.tree().root_node(), false),
    }
}

/// Whether `byte_pos` is inside an `@opaque` node, like a string or block comment, that began on
/// an earlier line, so its leading whitespace is content.
#[cfg(test)]
pub(super) fn is_opaque_interior(
    query: &IndentQuery,
    syntax: &Syntax,
    languages: &LanguageRegistry,
    text: RopeSlice,
    byte_pos: u32,
) -> bool {
    let (query, root, _) = layer_at(query, syntax, languages, byte_pos);
    query_indents(query, &root, text, byte_pos..byte_pos + 1, None)
        .opaque_ranges
        .iter()
        .any(|range| opaque_hit(range.start, range.end, byte_pos, text))
}

/// The indentation of `line` from the syntax tree.
///
/// For [`Target::Existing`], `pos` is in the first node on `line`, and the result is what that
/// line should have. For [`Target::NewLine`], it is what a line would have if the text after
/// `pos` moved onto a new line below.
pub(super) fn treesitter_indent_for_pos<'a>(
    context: &IndentContext<'a>,
    query: &IndentQuery,
    syntax: &Syntax,
    line: usize,
    pos: usize,
    target: Target,
) -> Option<ComputedIndent<'a>> {
    let (languages, indentation, text) = (context.languages, &context.indentation, context.text);
    let new_line = target == Target::NewLine;
    let mut byte_pos = text.char_to_byte(pos) as u32;
    if new_line && text.get_byte(byte_pos as usize) == Some(b'\r') {
        byte_pos += 1;
    }
    let (query, root, injected) = layer_at(query, syntax, languages, byte_pos);

    let contained =
        containment_accounting(query, &root, text, indentation, line, byte_pos, new_line)?;
    let Contained::Indent(mut result) = contained else {
        let line_slice = text.line(line);
        let first =
            line_slice.first_non_whitespace_char().unwrap_or_else(|| line_slice.len_chars());
        return Some(ComputedIndent {
            align: Some(line_slice.slice(..first)),
            ..Default::default()
        });
    };
    // An injection's tree starts at column 0; shift it to where the host placed the block. An
    // alignment is already measured in the host's text.
    if injected && result.align.is_none() {
        result.align = Some(injection_base(syntax, text, byte_pos));
    }
    Some(result)
}

/// The level of a line is the number of `@indent` scopes containing it, scopes opening on the
/// same line counting once, minus the `@outdent`s whose token begins it. `@align`, `@extend` and
/// `@opaque` apply on top.
fn containment_accounting<'a>(
    query: &IndentQuery,
    root: &Node,
    text: RopeSlice<'a>,
    indentation: &Indentation,
    line: usize,
    byte_pos: u32,
    new_line: bool,
) -> Option<Contained<'a>> {
    let new_line_byte_pos = new_line.then_some(byte_pos);
    let IndentStart { node: start_node, captures, opaque_ranges, open_ended } =
        init_indent_query(query, root, text, indentation, line, byte_pos, new_line_byte_pos)?;

    if opaque_ranges.iter().any(|r| opaque_hit(r.start, r.end, byte_pos, text)) {
        return Some(Contained::Opaque);
    }

    // In the text as it is once the new line is inserted.
    let target_line = line + new_line as usize;

    let mut indent_levels: usize = 0;
    let mut indent_always: usize = 0;
    let mut outdent: usize = 0;
    let mut outdent_always: usize = 0;
    let mut align: Option<RopeSlice<'a>> = None;
    let mut counted_start_lines: Vec<usize> = Vec::new();
    // The aligned node's start line, and the scopes and `indent.always` counted inside it.
    let mut inside_align: Option<(usize, usize, usize)> = None;

    let mut node = start_node;
    loop {
        if let Some(defs) = captures.get(&node.id()) {
            let mut has_indent = false;
            let mut has_indent_always = false;
            let mut has_outdent = false;
            let mut has_outdent_always = false;
            let mut header_scoped = false;
            let mut node_align: Option<RopeSlice<'a>> = None;
            for def in defs {
                match def.capture_type {
                    IndentCaptureType::Indent => {
                        has_indent = true;
                        header_scoped |= def.header;
                    }
                    IndentCaptureType::IndentAlways => {
                        has_indent_always = true;
                        header_scoped |= def.header;
                    }
                    IndentCaptureType::Outdent => has_outdent = true,
                    IndentCaptureType::OutdentAlways => has_outdent_always = true,
                    IndentCaptureType::Align(a) => node_align = Some(a),
                }
            }

            let node_start = node_start_line(text, &node, new_line_byte_pos);
            let mut end = node_end_line(text, &node, new_line_byte_pos);
            if open_ended && new_line {
                end = end.max(target_line);
            }
            let start = if header_scoped {
                node.parent().map_or(node_start, |p| node_start_line(text, &p, new_line_byte_pos))
            } else {
                node_start
            };
            let contains = start < target_line && target_line <= end;
            // A token-style outdent (`}`, `else`) sits on the line it dedents.
            let opens_target = node_start == target_line;

            // The innermost alignment wins, and it is met first going up.
            if let Some(a) = node_align
                && contains
                && align.is_none()
            {
                align = Some(a);
                inside_align = Some((start, counted_start_lines.len(), indent_always));
            }

            // A node both indented and outdented, like swift's nested else-if, cancels out.
            if !((has_indent || has_indent_always) && (has_outdent || has_outdent_always)) {
                if has_indent && contains && !counted_start_lines.contains(&start) {
                    counted_start_lines.push(start);
                    indent_levels += 1;
                }
                if has_indent_always && contains {
                    indent_always += 1;
                }
                if has_outdent && opens_target {
                    outdent += 1;
                }
                if has_outdent_always && opens_target {
                    outdent_always += 1;
                }
            }
        }
        match node.parent() {
            Some(parent) => node = parent,
            None => break,
        }
    }

    // Only scopes inside the aligned node add to its anchor column, except one opening on the
    // node's first line.
    if let Some((align_start, inner, inner_always)) = inside_align {
        indent_levels =
            counted_start_lines[..inner].iter().filter(|&&start| start != align_start).count();
        indent_always = inner_always;
    }
    Some(Contained::Indent(ComputedIndent {
        indent: indent_levels,
        indent_always,
        outdent,
        outdent_always,
        align,
    }))
}

/// The leading whitespace of the first content line of the injection at `byte_pos`.
fn injection_base<'a>(syntax: &Syntax, text: RopeSlice<'a>, byte_pos: u32) -> RopeSlice<'a> {
    let layer = syntax.indent_layer(byte_pos);
    // A line whose first token is in the layer or one inside it, unlike an opening `<script>`
    // line.
    let in_layer = |line: usize| match text.line(line).first_non_whitespace_char() {
        Some(fnw) => {
            let b = text.char_to_byte(text.line_to_char(line) + fnw) as u32;
            syntax.layers_for_byte_range(b, b).any(|outer| outer == layer)
        }
        None => false,
    };
    let bl = text.byte_to_line(byte_pos as usize);
    let first = if in_layer(bl) {
        // Back to the injection's first content line, over blank lines.
        let mut f = bl;
        for prev in (0..bl).rev() {
            if in_layer(prev) {
                f = prev;
            } else if text.line(prev).first_non_whitespace_char().is_some() {
                break;
            }
        }
        f
    } else {
        // On the host line that opens the injection, which begins below.
        let total = text.len_lines();
        let mut f = bl + 1;
        while f + 1 < total && !in_layer(f) {
            f += 1;
        }
        f
    };
    let line = text.line(first);
    line.slice(..line.first_non_whitespace_char().unwrap_or(0))
}

/// Whether the token at `byte_pos`, first on its line, is captured `@outdent` or
/// `@outdent.always`, like a closing bracket or an `else`.
#[cfg(test)]
pub(super) fn is_outdent_token_at(
    query: &IndentQuery,
    syntax: &Syntax,
    languages: &LanguageRegistry,
    text: RopeSlice,
    byte_pos: u32,
) -> bool {
    let (query, root, _) = layer_at(query, syntax, languages, byte_pos);
    let Some(mut node) = node_at(&root, byte_pos) else {
        return false;
    };
    let result = query_indents(query, &root, text, byte_pos..byte_pos + 1, None);
    // The capture may be on the token or on a node it opens, like `(access_specifier) @outdent`.
    loop {
        if result.indent_captures.get(&node.id()).is_some_and(|caps| {
            caps.iter().any(|c| {
                matches!(
                    c.capture_type,
                    IndentCaptureType::Outdent | IndentCaptureType::OutdentAlways
                )
            })
        }) {
            return true;
        }
        match node.parent() {
            Some(parent) if parent.start_byte() == node.start_byte() => node = parent,
            _ => return false,
        }
    }
}
