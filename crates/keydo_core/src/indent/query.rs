//! A language's compiled `indents.scm`.
//!
//! Derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/indent.rs>

use std::collections::HashMap;
use std::collections::HashSet;

use ropey::RopeSlice;
use tree_house::tree_sitter::Capture;
use tree_house::tree_sitter::Grammar;
use tree_house::tree_sitter::Pattern;
use tree_house::tree_sitter::Query;
use tree_house::tree_sitter::QueryMatch;
use tree_house::tree_sitter::query::InvalidPredicateError;
use tree_house::tree_sitter::query::ParseError;
use tree_house::tree_sitter::query::UserPredicate;

use super::engine::node_end_line;
use super::engine::node_start_line;

/// The custom predicates of one pattern, checked against each of its matches.
#[derive(Debug, Default)]
pub(crate) struct IndentQueryPredicates {
    not_kind_eq: Vec<(Capture, Box<str>)>,
    same_line: Vec<(Capture, Capture, bool)>,
    one_line: Vec<(Capture, bool)>,
}

impl IndentQueryPredicates {
    pub(super) fn are_satisfied(
        &self,
        match_: &QueryMatch,
        text: RopeSlice,
        new_line_byte_pos: Option<u32>,
    ) -> bool {
        for (capture, not_expected_kind) in &self.not_kind_eq {
            let node = match_.nodes_for_capture(*capture).next();
            if node.is_some_and(|n| n.kind() == not_expected_kind.as_ref()) {
                return false;
            }
        }

        for &(capture1, capture2, negated) in &self.same_line {
            let n1 = match_.nodes_for_capture(capture1).next();
            let n2 = match_.nodes_for_capture(capture2).next();
            let satisfied = n1.zip(n2).is_some_and(|(n1, n2)| {
                let same_line = node_start_line(text, n1, new_line_byte_pos)
                    == node_start_line(text, n2, new_line_byte_pos);
                same_line != negated
            });
            if !satisfied {
                return false;
            }
        }

        for &(capture, negated) in &self.one_line {
            let node = match_.nodes_for_capture(capture).next();
            let satisfied = node.is_some_and(|node| {
                let one_line = node_start_line(text, node, new_line_byte_pos)
                    == node_end_line(text, node, new_line_byte_pos);
                one_line != negated
            });
            if !satisfied {
                return false;
            }
        }

        true
    }
}

/// A compiled `indents.scm` with its captures and custom predicates resolved.
#[derive(Debug)]
pub(crate) struct IndentQuery {
    pub(super) query: Query,
    /// Patterns carrying `(#set! "scope" "header")`.
    pub(super) header_patterns: HashSet<Pattern>,
    pub(super) predicates: HashMap<Pattern, IndentQueryPredicates>,
    pub(super) indent_capture: Option<Capture>,
    pub(super) indent_always_capture: Option<Capture>,
    pub(super) outdent_capture: Option<Capture>,
    pub(super) outdent_always_capture: Option<Capture>,
    pub(super) align_capture: Option<Capture>,
    pub(super) anchor_capture: Option<Capture>,
    pub(super) extend_capture: Option<Capture>,
    pub(super) extend_prevent_once_capture: Option<Capture>,
    pub(super) opaque_capture: Option<Capture>,
}

impl IndentQuery {
    pub(crate) fn new(grammar: Grammar, source: &str) -> Result<Self, ParseError> {
        let mut header_patterns = HashSet::new();
        let mut predicates: HashMap<Pattern, IndentQueryPredicates> = HashMap::new();
        let query = Query::new(grammar, source, |pattern, predicate| match predicate {
            UserPredicate::SetProperty { key: "scope", val } => match val {
                Some("header") => {
                    header_patterns.insert(pattern);
                    Ok(())
                }
                Some(other) => Err(format!("unknown scope (#set! scope \"{other}\")").into()),
                None => Err("missing scope value (#set! scope ...)".into()),
            },
            UserPredicate::Other(predicate) => {
                let name = predicate.name();
                match name {
                    "not-kind-eq?" => {
                        predicate.check_arg_count(2)?;
                        let capture = predicate.capture_arg(0)?;
                        let not_expected_kind = predicate.str_arg(1)?;
                        predicates
                            .entry(pattern)
                            .or_default()
                            .not_kind_eq
                            .push((capture, not_expected_kind.into()));
                        Ok(())
                    }
                    "same-line?" | "not-same-line?" => {
                        predicate.check_arg_count(2)?;
                        let capture1 = predicate.capture_arg(0)?;
                        let capture2 = predicate.capture_arg(1)?;
                        let negated = name == "not-same-line?";
                        let same_line = &mut predicates.entry(pattern).or_default().same_line;
                        same_line.push((capture1, capture2, negated));
                        Ok(())
                    }
                    "one-line?" | "not-one-line?" => {
                        predicate.check_arg_count(1)?;
                        let capture = predicate.capture_arg(0)?;
                        let negated = name == "not-one-line?";
                        predicates.entry(pattern).or_default().one_line.push((capture, negated));
                        Ok(())
                    }
                    _ => Err(InvalidPredicateError::unknown(UserPredicate::Other(predicate))),
                }
            }
            _ => Err(InvalidPredicateError::unknown(predicate)),
        })?;

        Ok(Self {
            header_patterns,
            predicates,
            indent_capture: query.get_capture("indent"),
            indent_always_capture: query.get_capture("indent.always"),
            outdent_capture: query.get_capture("outdent"),
            outdent_always_capture: query.get_capture("outdent.always"),
            align_capture: query.get_capture("align"),
            anchor_capture: query.get_capture("anchor"),
            extend_capture: query.get_capture("extend"),
            extend_prevent_once_capture: query.get_capture("extend.prevent-once"),
            opaque_capture: query.get_capture("opaque"),
            query,
        })
    }
}
