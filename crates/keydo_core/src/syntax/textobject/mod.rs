//! Finding the functions, types and other parts of code that a language's `textobjects.scm` marks.
//!
//! Derived from Helix's `helix-core/src/syntax.rs` and `helix-core/src/movement.rs`.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;

use ropey::RopeSlice;
use smallvec::SmallVec;
use tree_house::Layer;
use tree_house::TREE_SITTER_MATCH_LIMIT;
use tree_house::tree_sitter::Capture;
use tree_house::tree_sitter::Grammar;
use tree_house::tree_sitter::InactiveQueryCursor;
use tree_house::tree_sitter::Query;
use tree_house::tree_sitter::query::InvalidPredicateError;
use tree_house::tree_sitter::query::ParseError;

use crate::movement::Direction;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;

/// A part of code that a language's [`textobjects`](super::config::Queries::textobjects) query
/// marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SyntaxObject {
    Function,
    /// A class, struct, enum, interface or other definition of a type.
    Type,
    /// A parameter of a function, or an argument to one.
    Parameter,
    Comment,
    Test,
    /// An item of an array, a map or another collection.
    Entry,
    /// An XML, HTML or JSX element.
    Element,
}

impl SyntaxObject {
    /// What its captures start with.
    fn capture(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Type => "class",
            Self::Parameter => "parameter",
            Self::Comment => "comment",
            Self::Test => "test",
            Self::Entry => "entry",
            Self::Element => "xml-element",
        }
    }
}

/// How much of an object to look for, as the query marks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ObjectPart {
    /// Its body, or the object alone.
    Inside,
    /// The whole of it, or the object with what sets it apart, such as the comma after a parameter.
    Around,
    /// What a jump stops at: `movement` where the query has it, or else `around`, or `inside`.
    Movement,
}

impl ObjectPart {
    fn suffixes(self) -> &'static [&'static str] {
        match self {
            Self::Inside => &["inside"],
            Self::Around => &["around"],
            Self::Movement => &["movement", "around", "inside"],
        }
    }
}

/// A compiled `textobjects.scm`.
#[derive(Debug)]
pub(crate) struct TextObjectQuery {
    query: Query,
}

impl TextObjectQuery {
    pub(crate) fn new(grammar: Grammar, source: &str) -> Result<Self, ParseError> {
        let query = Query::new(grammar, source, |_, predicate| {
            Err(InvalidPredicateError::unknown(predicate))
        })?;
        Ok(Self { query })
    }

    fn capture(&self, object: SyntaxObject, part: ObjectPart) -> Option<Capture> {
        part.suffixes()
            .iter()
            .find_map(|suffix| self.query.get_capture(&format!("{}.{suffix}", object.capture())))
    }
}

/// Finds one kind of object around or beside places in a text. Places and what is found are in
/// chars, and nothing is found past the end of the text.
///
/// Each language embedded at a place is tried from the innermost out, so a function around a macro
/// or a comment is found from within it. Every tree is searched once, however many places are
/// asked about.
pub struct ObjectSearch<'a> {
    text: RopeSlice<'a>,
    syntax: &'a Syntax,
    languages: &'a LanguageRegistry,
    object: SyntaxObject,
    part: ObjectPart,
    found: HashMap<Layer, Objects>,
    is_marked: bool,
}

/// The objects in one tree, in bytes, outer ones before those that start or end with them.
#[derive(Default)]
struct Objects {
    by_start: Vec<Range<usize>>,
    by_end: Vec<Range<usize>>,
}

impl<'a> ObjectSearch<'a> {
    /// A search of `text` for a `part` of each `object`. `syntax` is the text's tree, and
    /// `languages` has the queries of the languages in it.
    pub fn new(
        text: RopeSlice<'a>,
        syntax: &'a Syntax,
        languages: &'a LanguageRegistry,
        object: SyntaxObject,
        part: ObjectPart,
    ) -> Self {
        Self { text, syntax, languages, object, part, found: HashMap::new(), is_marked: false }
    }

    /// Whether a language at any place asked about so far marks this part of this kind of object.
    pub fn is_marked(&self) -> bool {
        self.is_marked
    }

    /// The smallest object the character at `pos` is in.
    pub fn around(&mut self, pos: usize) -> Option<Range<usize>> {
        self.find(pos, |objects, byte| {
            let started = objects.by_start.partition_point(|object| object.start <= byte);
            let holding = objects.by_start[..started].iter().filter(|object| byte < object.end);
            holding.min_by_key(|object| object.len()).cloned()
        })
    }

    /// The next object that starts after `pos`, or the last that ends at or before it.
    pub fn beside(&mut self, pos: usize, direction: Direction) -> Option<Range<usize>> {
        self.find(pos, |objects, byte| match direction {
            Direction::Forward => {
                let next = objects.by_start.partition_point(|object| object.start <= byte);
                objects.by_start.get(next).cloned()
            }
            Direction::Backward => {
                let ended = objects.by_end.partition_point(|object| object.end <= byte);
                let end = objects.by_end[..ended].last()?.end;
                let outermost = objects.by_end.partition_point(|object| object.end < end);
                objects.by_end.get(outermost).cloned()
            }
        })
    }

    /// What `choose` picks for the byte at `pos` from the innermost tree there that has any.
    fn find(
        &mut self,
        pos: usize,
        choose: impl Fn(&Objects, usize) -> Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        if pos > self.text.len_chars() {
            return None;
        }
        let byte = self.text.char_to_byte(pos);
        let found = self.layers_at(byte).into_iter().find_map(|layer| {
            if !self.found.contains_key(&layer) {
                let objects = self.objects_in(layer);
                self.found.insert(layer, objects);
            }
            choose(&self.found[&layer], byte)
        })?;
        Some(self.text.byte_to_char(found.start)..self.text.byte_to_char(found.end))
    }

    /// The layers at `byte`, innermost first.
    fn layers_at(&self, byte: usize) -> SmallVec<[Layer; 4]> {
        let mut layers: SmallVec<[Layer; 4]> =
            self.syntax.layers_for_byte_range(byte as u32, byte as u32).collect();
        layers.reverse();
        layers
    }

    fn capture_in(&self, layer: Layer) -> Option<(&'a TextObjectQuery, Capture)> {
        let query = self.languages.textobject_query(self.syntax.layer_language(layer))?;
        Some((query, query.capture(self.object, self.part)?))
    }

    fn objects_in(&mut self, layer: Layer) -> Objects {
        let Some((query, capture)) = self.capture_in(layer) else { return Objects::default() };
        self.is_marked = true;
        let Some(tree) = self.syntax.layer_tree(layer) else { return Objects::default() };
        let root = tree.root_node();
        // A tree that could not be updated in time may be of a longer text.
        if root.end_byte() as usize > self.text.len_bytes() {
            return Objects::default();
        }
        let mut cursor = InactiveQueryCursor::new(0..u32::MAX, TREE_SITTER_MATCH_LIMIT)
            .execute_query(&query.query, &root, self.text);
        let mut by_start = Vec::new();
        while let Some(found) = cursor.next_match() {
            // Several nodes under one capture are one object, as a run of line comments is.
            let nodes = found.nodes_for_capture(capture).map(|node| node.byte_range());
            let Some(object) = nodes.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end)) else {
                continue;
            };
            let (start, mut end) = (object.start as usize, object.end as usize);
            // Many grammars end a line comment between the two characters of a CRLF.
            if end > start
                && self.text.get_byte(end) == Some(b'\n')
                && self.text.byte(end - 1) == b'\r'
            {
                end -= 1;
            }
            if start < end {
                by_start.push(start..end);
            }
        }
        by_start.sort_unstable_by_key(|object| (object.start, Reverse(object.end)));
        by_start.dedup();
        let mut by_end = by_start.clone();
        by_end.sort_unstable_by_key(|object| (object.end, object.start));
        Objects { by_start, by_end }
    }
}

#[cfg(test)]
mod tests;
