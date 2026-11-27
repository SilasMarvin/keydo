//! Reading a server's semantic tokens answer: the relative encoding, and delta edits to the
//! answer before it.

use std::sync::Arc;

use keydo_stdx::range::Range;
use ropey::RopeSlice;
use serde::Deserialize;
use serde_json::Value;

use crate::semantic::rules::Legend;
use crate::semantic::rules::Scope;
use crate::servers::Answer;
use crate::wire::position;

/// One token: the chars it covers and the scope it is drawn as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub range: Range,
    pub scope: Scope,
}

/// Reads the relative encoding against `text`, the exact text the answer describes. A token
/// whose type is not drawn, or that does not lie on its line, is left out.
pub fn decode(data: &[u32], legend: &Legend, text: RopeSlice) -> Vec<Token> {
    let mut tokens = Vec::with_capacity(data.len() / 5);
    let (mut line, mut start) = (0usize, 0usize);
    // The UTF-16 offset the current line starts at and its length, once a token on it is drawn.
    let mut measured: Option<(usize, usize, usize)> = None;
    for [delta_line, delta_start, length, token_type, modifiers] in data.as_chunks::<5>().0 {
        if *delta_line > 0 {
            line += *delta_line as usize;
            start = 0;
        }
        start += *delta_start as usize;
        let Some(scope) = legend.scope(*token_type, *modifiers) else {
            continue;
        };
        if line >= text.len_lines() {
            break;
        }
        let (line_start, line_units) = match measured {
            Some((measured_line, line_start, line_units)) if measured_line == line => {
                (line_start, line_units)
            }
            _ => {
                let line_start = text.char_to_utf16_cu(text.line_to_char(line));
                let line_units = position::line_len_utf16(text, line);
                measured = Some((line, line_start, line_units));
                (line_start, line_units)
            }
        };
        let end = start + *length as usize;
        if *length == 0 || end > line_units {
            continue;
        }
        tokens.push(Token {
            range: Range {
                start: text.utf16_cu_to_char(line_start + start),
                end: text.utf16_cu_to_char(line_start + end),
            },
            scope,
        });
    }
    tokens
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Edit {
    start: u32,
    delete_count: u32,
    #[serde(default)]
    data: Vec<u32>,
}

/// `previous` with a delta's edits applied, or `None` if they do not fit it.
fn apply_edits(previous: &[u32], mut edits: Vec<Edit>) -> Option<Vec<u32>> {
    edits.sort_by_key(|edit| edit.start);
    let mut floor = 0;
    for edit in &edits {
        let end = edit.start.checked_add(edit.delete_count)? as usize;
        if (edit.start as usize) < floor || end > previous.len() {
            return None;
        }
        floor = end;
    }
    let mut data = previous.to_vec();
    // From the back, so each edit's indices still describe `previous`.
    for edit in edits.iter().rev() {
        let start = edit.start as usize;
        data.splice(start..start + edit.delete_count as usize, edit.data.iter().copied());
    }
    Some(data)
}

/// What a semantic tokens answer amounts to, read on the server's task.
pub enum Outcome {
    Tokens {
        /// What the next delta is asked against, when the server gave it a name.
        result_id: Option<String>,
        data: Arc<Vec<u32>>,
        tokens: Vec<Token>,
    },
    /// Edits that do not fit the answer they were said to be edits to.
    Unfit,
    Failed {
        retry: bool,
    },
}

/// Reads `answer`, a delta against `previous` when one was asked for and a whole answer
/// otherwise.
pub fn outcome_of(
    answer: Answer,
    previous: Option<&[u32]>,
    legend: &Legend,
    text: RopeSlice,
) -> Outcome {
    let mut result = match answer {
        Ok(result) => result,
        Err(failed) => return Outcome::Failed { retry: failed.worth_asking_again() },
    };
    if result.is_null() {
        return Outcome::Tokens { result_id: None, data: Arc::default(), tokens: Vec::new() };
    }
    let result_id = result.get("resultId").and_then(Value::as_str).map(str::to_string);
    let data = if let Some(edits) = result.get_mut("edits").map(Value::take) {
        // Edits to nothing: asking again would only get the same answer.
        let Some(previous) = previous else {
            return Outcome::Failed { retry: false };
        };
        match Vec::<Edit>::deserialize(edits).ok().and_then(|edits| apply_edits(previous, edits)) {
            Some(data) => data,
            None => return Outcome::Unfit,
        }
    } else {
        match result.get_mut("data").map(Value::take).map(Vec::<u32>::deserialize) {
            Some(Ok(data)) => data,
            _ => return Outcome::Failed { retry: false },
        }
    };
    let tokens = decode(&data, legend, text);
    Outcome::Tokens { result_id, data: Arc::new(data), tokens }
}

#[cfg(test)]
pub(crate) mod tests {
    use gen_lsp_types::SemanticTokensLegend;
    use ropey::Rope;
    use serde_json::json;

    use super::*;
    use crate::semantic::rules::TokenRules;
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
        let Outcome::Tokens { result_id, data, tokens } = outcome(Ok(delta), Some(&previous))
        else {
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

        assert_eq!(
            decoded("ab\n", &[0, 0, 1, 0, 0, 0, 1], &legend),
            [("a".to_string(), "variable")]
        );
    }

    #[test]
    fn a_failure_is_worth_retrying_only_when_the_protocol_says_so() {
        let modified = RequestFailed::Server {
            method: "textDocument/semanticTokens/full".into(),
            code: -32801,
            message: String::new(),
        };
        assert!(matches!(outcome(Err(modified), None), Outcome::Failed { retry: true }));
        let gone =
            RequestFailed::Disconnected { method: "textDocument/semanticTokens/full".into() };
        assert!(matches!(outcome(Err(gone), None), Outcome::Failed { retry: false }));
    }
}
