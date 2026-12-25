use gen_lsp_types::SemanticTokensLegend;
use ropey::Rope;
use serde_json::json;

use super::*;
use crate::config::tokens::TokenRules;
use crate::servers::RequestFailed;

pub(crate) fn legend(types: &[&str]) -> Legend {
    let legend = SemanticTokensLegend {
        token_types: types.iter().map(|name| (*name).to_string()).collect(),
        token_modifiers: Vec::new(),
    };
    Legend::read(&legend, &TokenRules::default())
}

/// `(text, scope)` for each token decoded from `data` against `text`.
fn decoded(text: &str, data: &[u32], legend: &Legend) -> Vec<(String, &'static str)> {
    let rope = Rope::from_str(text);
    decode(data, legend, rope.slice(..))
        .into_iter()
        .map(|token| {
            (rope.slice(token.range.start..token.range.end).to_string(), token.scope.id.name())
        })
        .collect()
}

#[test]
fn tokens_are_read_relative_to_the_one_before() {
    let legend = legend(&["keyword", "variable"]);
    let text = "def x := y\n  for i in z\n";
    let data = [0, 0, 3, 0, 0, 0, 4, 1, 1, 0, 1, 2, 3, 0, 0, 0, 4, 1, 1, 0];

    assert_eq!(
        decoded(text, &data, &legend),
        [
            ("def".to_string(), "keyword"),
            ("x".to_string(), "variable"),
            ("for".to_string(), "keyword"),
            ("i".to_string(), "variable"),
        ]
    );
}

#[test]
fn columns_are_utf16_so_a_name_after_an_astral_char_lands_on_it() {
    let legend = legend(&["variable"]);
    // `𝔸` is two UTF-16 units and one char; `α` is one of each.
    let text = "𝔸 α := β\n";
    let data = [0, 3, 1, 0, 0, 0, 5, 1, 0, 0];

    assert_eq!(
        decoded(text, &data, &legend),
        [("α".to_string(), "variable"), ("β".to_string(), "variable")]
    );
}

#[test]
fn a_token_the_grammar_keeps_still_moves_the_ones_after_it() {
    let legend = legend(&["comment", "variable"]);
    let text = "-- c\nx\n";
    let data = [0, 0, 4, 0, 0, 1, 0, 1, 1, 0];

    assert_eq!(decoded(text, &data, &legend), [("x".to_string(), "variable")]);
}

#[test]
fn a_token_off_the_end_of_its_line_or_the_file_is_left_out() {
    let legend = legend(&["variable"]);
    let text = "ab\ncd\n";
    let data = [0, 1, 5, 0, 0, 1, 0, 2, 0, 0, 9, 0, 1, 0, 0];

    assert_eq!(decoded(text, &data, &legend), [("cd".to_string(), "variable")]);
}

fn edit(start: u32, delete_count: u32, data: &[u32]) -> Edit {
    Edit { start, delete_count, data: data.to_vec() }
}

#[test]
fn edits_apply_in_any_order_against_the_answer_they_edit() {
    let previous = [1, 2, 3, 4, 5, 6];
    let edits = vec![edit(4, 1, &[50, 51]), edit(0, 2, &[])];

    assert_eq!(apply_edits(&previous, edits), Some(vec![3, 4, 50, 51, 6]));
}

#[test]
fn edits_that_overlap_or_run_past_the_answer_do_not_apply() {
    let previous = [1, 2, 3, 4];

    assert_eq!(apply_edits(&previous, vec![edit(3, 2, &[])]), None);
    assert_eq!(apply_edits(&previous, vec![edit(0, 2, &[]), edit(1, 1, &[])]), None);
    assert_eq!(apply_edits(&previous, vec![edit(4, 0, &[9])]), Some(vec![1, 2, 3, 4, 9]));
}

fn outcome(answer: Answer, previous: Option<&[u32]>) -> Outcome {
    let rope = Rope::from_str("x y\n");
    outcome_of(answer, previous, &legend(&["variable"]), rope.slice(..))
}

#[test]
fn a_delta_answer_is_read_as_edits_and_a_full_one_as_tokens() {
    let previous = [0, 0, 1, 0, 0];
    let delta = json!({ "resultId": "2", "edits": [{ "start": 5, "deleteCount": 0, "data": [0, 2, 1, 0, 0] }] });
    let Outcome::Tokens { result_id, data, tokens } = outcome(Ok(delta), Some(&previous)) else {
        panic!("the edits fit");
    };
    assert_eq!(result_id.as_deref(), Some("2"));
    assert_eq!(*data, vec![0, 0, 1, 0, 0, 0, 2, 1, 0, 0]);
    assert_eq!(tokens.len(), 2);

    let full = json!({ "data": [0, 2, 1, 0, 0] });
    let Outcome::Tokens { result_id, tokens, .. } = outcome(Ok(full), Some(&previous)) else {
        panic!("a full answer to a delta question is still an answer");
    };
    assert_eq!(result_id, None);
    assert_eq!(tokens.len(), 1);
}

#[test]
fn edits_answering_a_whole_question_are_a_failure_not_worth_retrying() {
    let delta = json!({ "edits": [] });
    assert!(matches!(outcome(Ok(delta), None), Outcome::Failed { retry: false }));
}

#[test]
fn edits_that_do_not_fit_are_unfit() {
    let delta = json!({ "edits": [{ "start": 9, "deleteCount": 1 }] });
    assert!(matches!(outcome(Ok(delta), Some(&[0, 0, 1, 0, 0])), Outcome::Unfit));
}

#[test]
fn a_trailing_partial_token_is_left_out() {
    let legend = legend(&["variable"]);

    assert_eq!(decoded("ab\n", &[0, 0, 1, 0, 0, 0, 1], &legend), [("a".to_string(), "variable")]);
}

#[test]
fn a_failure_is_worth_retrying_only_when_the_protocol_says_so() {
    let modified = RequestFailed::Server {
        method: "textDocument/semanticTokens/full".into(),
        code: -32801,
        message: String::new(),
    };
    assert!(matches!(outcome(Err(modified), None), Outcome::Failed { retry: true }));
    let gone = RequestFailed::Disconnected { method: "textDocument/semanticTokens/full".into() };
    assert!(matches!(outcome(Err(gone), None), Outcome::Failed { retry: false }));
}
