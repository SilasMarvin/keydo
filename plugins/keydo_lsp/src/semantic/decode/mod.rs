//! Reading a server's semantic tokens answer: the relative encoding, and delta edits to the
//! answer before it.

use std::sync::Arc;

use keydo_stdx::range::Range;
use ropey::RopeSlice;
use serde::Deserialize;
use serde_json::Value;

use crate::config::tokens::Legend;
use crate::config::tokens::Scope;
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
pub(crate) mod tests;
