//! Checks the corpus in `tests/indent/`, one `<language>.<ext>` file per language, three ways:
//! every line re-indents to the indentation it has, Enter at the end of a line indents the new
//! line like the next one, and Enter at each caret indents as the caret says. Enter is checked
//! under both heuristics that read the indent query, except at `eof` carets: their text stops
//! mid-construct, as while typing, where only the hybrid heuristic is meant to be right.
//!
//! A caret line, written like a highlight test's assertion, is a `^` with only a comment leader
//! before it, then the indent in columns and an optional `eof`. Enter at the caret gives a line
//! indented that many columns; a caret at or past the end of the line above stands for Enter at
//! its end, and `eof` cuts the file after that line, as when it is typed top to bottom without
//! auto-pairs. Caret lines are taken out before parsing. Lines starting with a comment token are
//! not checked, so they can document cases the queries get wrong.
//!
//! Derived from Helix's `xtask indent-check`.

use std::path::Path;

use keydo_stdx::rope::RopeSliceExt;
use ropey::Rope;
use ropey::RopeSlice;

use super::IndentContext;
use super::IndentHeuristic;
use super::TabWidth;
use crate::buffer::core::Buffer;
use crate::catalog::Entry;
use crate::config::EditorConfig;
use crate::indent::skip_without_grammar;
use crate::syntax::Language;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;

const TAB_WIDTH: usize = 4;

struct Caret {
    /// The line above, counting only lines that aren't carets.
    line: usize,
    col: usize,
    indent: usize,
    eof: bool,
    /// The caret's own line in the file, for messages.
    file_line: usize,
}

/// Reads a caret line into its column, indent and `eof`: `None` for a line that isn't one, and an
/// error for one that tries to be, so a mistyped caret fails instead of becoming a comment.
fn parse_caret(line: &str) -> Option<Result<(usize, usize, bool), String>> {
    let col = line.find('^')?;
    let leader = line[..col].trim();
    if leader.is_empty() || leader.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    // Words without an alphanumeric are the comment's closing token.
    let mut words = line[col + 1..]
        .split_whitespace()
        .filter(|word| word.bytes().any(|b| b.is_ascii_alphanumeric()));
    let malformed = || Err(format!("a caret is `^ <columns>` or `^ <columns> eof`, not {line:?}"));
    let Some(Ok(indent)) = words.next().map(str::parse) else { return Some(malformed()) };
    let eof = match words.next() {
        None => false,
        Some("eof") => true,
        Some(_) => return Some(malformed()),
    };
    if words.next().is_some() {
        return Some(malformed());
    }
    Some(Ok((columns(&line[..col]), indent, eof)))
}

fn columns(text: &str) -> usize {
    text.chars().map(|c| if c == '\t' { TAB_WIDTH } else { 1 }).sum()
}

/// How many checks ran for one corpus file, and the failures among them.
#[derive(Default)]
struct Tally {
    checked: usize,
    failures: Vec<String>,
}

impl Tally {
    fn check(&mut self, ok: bool, failure: impl FnOnce() -> String) {
        self.checked += 1;
        if !ok {
            self.failures.push(failure());
        }
    }
}

struct Corpus<'a> {
    languages: &'a LanguageRegistry,
    language: Language,
    editor: EditorConfig,
}

impl Corpus<'_> {
    /// A buffer of `text` in the corpus language, or `None` when its grammar isn't built.
    fn buffer(&self, text: &str) -> Option<Buffer> {
        let mut buffer = Buffer::builder()
            .from_rope("corpus", Rope::from(text))
            .with_language(self.language)
            .with_languages(self.languages)
            .build()
            .expect("a memory buffer builds");
        buffer.language().and_then(|state| state.syntax.as_ref())?;
        let indent = self.languages.language(self.language).config().indent;
        buffer.set_indent_override(Some(indent.over(self.editor.indentation).style()));
        Some(buffer)
    }

    fn context<'b>(&'b self, buffer: &'b Buffer) -> IndentContext<'b> {
        IndentContext::new(buffer, self.languages, &self.editor)
    }
}

/// The columns Enter at `pos` on `line` indents the new line by.
fn typed(context: &IndentContext, line: usize, pos: usize) -> usize {
    columns(&context.indent_for_new_line(line, pos, line))
}

fn line_end(text: RopeSlice, line: usize) -> usize {
    crate::line_ending::line_end_char_index(&text, line)
}

/// Checks one corpus file, or returns `None` when its language's grammar isn't built.
fn check_file(
    languages: &LanguageRegistry,
    path: &Path,
    indent_heuristic: IndentHeuristic,
) -> Option<Tally> {
    let name = path.file_name().and_then(|s| s.to_str()).expect("a UTF-8 file name");
    let file = format!("{name} ({indent_heuristic:?})");
    let stem = path.file_stem().and_then(|s| s.to_str()).expect("a UTF-8 file name");
    let language = languages
        .language_for_name(stem)
        .unwrap_or_else(|| panic!("{file}: no language named '{stem}'"));
    let config = languages.language(language).config();
    let comment_tokens = config.comment_tokens.clone();
    let tab_width = TabWidth::new(TAB_WIDTH as u8).expect("1 to 16");
    let indentation = EditorConfig::default().indentation.with_tab_width(tab_width);
    let editor = EditorConfig { indentation, indent_heuristic, ..EditorConfig::default() };
    let corpus = Corpus { languages, language, editor };

    let mut source = String::new();
    let mut file_lines = Vec::new();
    let mut carets = Vec::new();
    let contents = std::fs::read_to_string(path).expect("the corpus file reads");
    for (file_line, line) in contents.split_inclusive('\n').enumerate() {
        match parse_caret(line) {
            Some(Err(err)) => panic!("{file}:{}: {err}", file_line + 1),
            Some(Ok((col, indent, eof))) => {
                let line = file_lines.len().checked_sub(1).unwrap_or_else(|| {
                    panic!("{file}:{}: a caret needs a line above", file_line + 1)
                });
                carets.push(Caret { line, col, indent, eof, file_line });
            }
            None => {
                source.push_str(line);
                file_lines.push(file_line);
            }
        }
    }

    let buffer = corpus.buffer(&source)?;
    let context = corpus.context(&buffer);
    assert!(
        languages.indent_query(language).is_some(),
        "{file}: language '{stem}' has no indents.scm"
    );
    let text = buffer.rope().slice(..);
    let mut tally = Tally::default();

    // (at or past the line's end, the char position)
    let caret_pos = |caret: &Caret| {
        let start = text.line_to_char(caret.line);
        let mut col = 0;
        for (i, c) in text.slice(start..line_end(text, caret.line)).chars().enumerate() {
            if col >= caret.col {
                return (false, start + i);
            }
            col += if c == '\t' { TAB_WIDTH } else { 1 };
        }
        (true, line_end(text, caret.line))
    };

    for caret in
        carets.iter().filter(|caret| !caret.eof || indent_heuristic == IndentHeuristic::Hybrid)
    {
        let (_, pos) = caret_pos(caret);
        let computed = if caret.eof {
            let prefix = text.slice(..line_end(text, caret.line)).to_string();
            let prefix = corpus.buffer(&prefix).expect("the grammar built for the whole file");
            typed(&corpus.context(&prefix), caret.line, pos)
        } else {
            typed(&context, caret.line, pos)
        };
        tally.check(computed == caret.indent, || {
            format!(
                "{file}:{}: enter at the caret computed {computed} columns, expected {}",
                caret.file_line + 1,
                caret.indent
            )
        });
    }

    let is_comment = |slice: RopeSlice| {
        let trimmed = slice.to_string();
        comment_tokens.iter().any(|token| trimmed.starts_with(token.as_str()))
    };
    for i in 0..text.len_lines() {
        let line = text.line(i);
        let Some(pos) = line.first_non_whitespace_char() else { continue };
        let file_line = file_lines.get(i).map_or(i, |l| *l) + 1;
        if is_comment(line.slice(pos..)) {
            continue;
        }

        let suggested = context.indent_for_line(i).expect("a non-blank line has an indent");
        let actual = line.slice(..pos).to_string();
        tally.check(actual == suggested, || {
            format!(
                "{file}:{file_line}: reindent expected {} columns, computed {}",
                actual.chars().count(),
                suggested.chars().count()
            )
        });

        // Where the next line leaves a scope the new line may continue, or follows an empty one,
        // a caret gives the indent instead. Before a closing token the new line may be deeper.
        if carets.iter().any(|c| c.line == i && caret_pos(c).0) {
            continue;
        }
        let Some(next_pos) = (i + 1 < text.len_lines())
            .then(|| text.line(i + 1).first_non_whitespace_char())
            .flatten()
        else {
            continue;
        };
        let next = text.line(i + 1);
        let next_char = text.line_to_char(i + 1) + next_pos;
        if context.is_opaque_interior(next_char) || is_comment(next.slice(next_pos..)) {
            continue;
        }
        let computed = typed(&context, i, line_end(text, i));
        let want = columns(&next.slice(..next_pos).to_string());
        let ok = computed == want || (computed > want && context.is_outdent_token_at(next_char));
        tally.check(ok, || {
            format!(
                "{file}:{file_line}: enter at the end computed {computed} columns, the next line \
                 has {want} | {}",
                next.slice(next_pos..).to_string().trim_end()
            )
        });
    }
    Some(tally)
}

#[test]
fn the_indent_corpus_indents_as_written() {
    let languages =
        LanguageRegistry::new(LanguageConfig::bundled()).expect("the bundled languages load");
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/indent");
    let mut paths: Vec<_> = std::fs::read_dir(&corpus)
        .expect("the corpus directory reads")
        .map(|entry| entry.expect("a corpus entry").path())
        .filter(|path| path.is_file())
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no corpus files in {corpus:?}");

    let mut failures = Vec::new();
    for path in &paths {
        let file = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        for heuristic in [IndentHeuristic::TreeSitter, IndentHeuristic::Hybrid] {
            match check_file(&languages, path, heuristic) {
                Some(tally) => {
                    let failed = tally.failures.len();
                    eprintln!("{file} ({heuristic:?}): {} checks, {failed} failed", tally.checked);
                    failures.extend(tally.failures);
                }
                None => skip_without_grammar(file),
            }
        }
    }
    assert!(failures.is_empty(), "{} wrong indent(s):\n{}", failures.len(), failures.join("\n"));
}
