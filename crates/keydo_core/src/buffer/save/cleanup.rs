//! The whitespace cleanups a save applies before it takes the text to write, and how the format
//! settings resolve.

use ropey::Rope;
use ropey::RopeSlice;

use crate::buffer::core::Buffer;
use crate::config::FormatConfig;
use crate::editorconfig::WhitespaceProperties;
use crate::line_ending::LineEnding;
use crate::line_ending::get_line_ending;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;
use crate::transaction::Change;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

/// Each setting from the first source that gives it: `.editorconfig`, the language, the editor.
/// `.editorconfig` says nothing about formatters.
pub(crate) fn resolve(
    editorconfig: WhitespaceProperties,
    language: Option<&LanguageConfig>,
    editor: &FormatConfig,
) -> FormatConfig {
    let language = language.map(|config| &config.editor.format);
    let mut format = editor.clone();
    format.on_save = language.and_then(|format| format.on_save).unwrap_or(editor.on_save);
    format.timeout = language.and_then(|format| format.timeout).unwrap_or(editor.timeout);
    format.trim_trailing_whitespace = editorconfig
        .trim_trailing_whitespace
        .or(language.and_then(|format| format.trim_trailing_whitespace))
        .unwrap_or(editor.trim_trailing_whitespace);
    format.insert_final_newline = editorconfig
        .insert_final_newline
        .or(language.and_then(|format| format.insert_final_newline))
        .unwrap_or(editor.insert_final_newline);
    format
}

/// Applies the cleanups `format` asks for as one undo step that no window made, ending the text
/// with `line_ending` where it adds a line break. Leaves the history alone when nothing changes.
pub(crate) fn clean_up(
    buffer: &mut Buffer,
    format: &FormatConfig,
    line_ending: LineEnding,
    languages: &LanguageRegistry,
) {
    if let Some(changes) = changes(&buffer.rope, format, line_ending) {
        let epoch = buffer.history.mutation_epoch();
        commit(buffer, &changes, epoch, languages);
    }
}

/// Applies `changes`, measured at `epoch`, as one undo step that no window made.
pub(crate) fn commit(
    buffer: &mut Buffer,
    changes: &ChangeSet,
    epoch: u64,
    languages: &LanguageRegistry,
) {
    if let Err(err) = buffer.apply(changes, epoch, languages) {
        tracing::error!("Could not edit the buffer before saving: {err}");
    }
}

/// The changes that clean up `text` as `format` asks, or `None` when there are none.
pub(crate) fn changes(
    text: &Rope,
    format: &FormatConfig,
    line_ending: LineEnding,
) -> Option<ChangeSet> {
    let mut changes: Vec<Change> = Vec::new();
    let mut start = 0;
    let mut last_line_kept = 0;
    let mut previous_ending = None;
    for line in text.lines() {
        let ending = get_line_ending(&line);
        let content = line.len_chars() - ending.map_or(0, |ending| ending.len_chars());
        let mut kept =
            if format.trim_trailing_whitespace { kept_len(line, content) } else { content };
        // Emptying the line would join the bare CR before it and its LF into one CRLF.
        if kept == 0 && previous_ending == Some(LineEnding::CR) && ending == Some(LineEnding::LF) {
            kept = content;
        }
        if kept < content {
            changes.push((start + kept, start + content, None));
        }
        start += line.len_chars();
        last_line_kept = kept;
        previous_ending = ending;
    }
    // The last line is the text after the final line break, empty when the text ends with one.
    if format.insert_final_newline && last_line_kept > 0 {
        let end = text.len_chars();
        changes.push((end, end, Some(line_ending.as_str().into())));
    }
    if changes.is_empty() {
        return None;
    }
    Some(Transaction::change(text, changes.into_iter()).changes().clone())
}

/// How much of `line`'s first `content` chars is left without its trailing whitespace.
fn kept_len(line: RopeSlice, content: usize) -> usize {
    let mut chars = line.chars_at(content);
    let mut kept = content;
    while let Some(ch) = chars.prev()
        && is_trailing_space(ch)
    {
        kept -= 1;
    }
    kept
}

/// Horizontal whitespace. Form feeds and other breaks that ropey does not split lines at stay.
fn is_trailing_space(ch: char) -> bool {
    ch.is_whitespace()
        && !matches!(ch, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

#[cfg(test)]
mod tests;
