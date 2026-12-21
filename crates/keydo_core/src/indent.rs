//! How text is indented: styles, a buffer's resolved indentation, detecting what a file uses,
//! and [`IndentContext`], which computes the indentation of new and existing lines.
//!
//! Partly derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/indent.rs>

mod edit;
mod engine;
pub(crate) mod query;

use std::num::NonZeroU16;
use std::ops::Range;
use std::str::FromStr;

pub use edit::LineEdge;
pub use edit::Open;
use keydo_stdx::rope::RopeSliceExt;
use ropey::Rope;
use ropey::RopeSlice;
use serde::Deserialize;
use snafu::Snafu;

use crate::Tendril;
use crate::buffer::core::Buffer;
use crate::chars::char_is_line_ending;
use crate::chars::char_is_whitespace;
use crate::config::EditorConfig;
use crate::editorconfig::EditorConfigProperties;
use crate::graphemes::tab_width_at;
use crate::line_ending::LineEnding;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;
use crate::syntax::config::LanguageConfiguration;
use crate::syntax::config::LanguageIndent;
use crate::transaction::Change;

/// What one level of indentation is made of.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub enum IndentStyle {
    Tabs,
    /// `1..=MAX_INDENT` spaces.
    Spaces(u8),
}

// 16 spaces
const INDENTS: &str = "                ";
pub const MAX_INDENT: u8 = 16;

/// A string that is neither one tab nor 1 to [`MAX_INDENT`] spaces.
#[derive(Debug, Snafu)]
#[snafu(display("an indent unit is one tab or 1 to {MAX_INDENT} spaces, not {unit:?}"))]
pub struct InvalidIndentUnit {
    unit: String,
}

impl FromStr for IndentStyle {
    type Err = InvalidIndentUnit;

    /// Reads one level of indentation: `"\t"`, or `"    "` for `Spaces(4)`.
    fn from_str(unit: &str) -> Result<Self, Self::Err> {
        match unit {
            "\t" => Ok(Self::Tabs),
            _ if !unit.is_empty()
                && unit.len() <= usize::from(MAX_INDENT)
                && unit.bytes().all(|b| b == b' ') =>
            {
                Ok(Self::Spaces(unit.len() as u8))
            }
            _ => InvalidIndentUnitSnafu { unit }.fail(),
        }
    }
}

impl TryFrom<String> for IndentStyle {
    type Error = InvalidIndentUnit;

    fn try_from(unit: String) -> Result<Self, Self::Error> {
        unit.parse()
    }
}

impl IndentStyle {
    /// One level of indentation.
    #[inline]
    pub fn as_str(&self) -> &'static str {
        match *self {
            IndentStyle::Tabs => "\t",
            IndentStyle::Spaces(n) => &INDENTS[..usize::from(n.clamp(1, MAX_INDENT))],
        }
    }

    /// The columns one level takes when a tab is `tab_width` columns wide.
    #[inline]
    pub fn indent_width(&self, tab_width: usize) -> usize {
        match *self {
            IndentStyle::Tabs => tab_width,
            IndentStyle::Spaces(width) => usize::from(width),
        }
    }
}

/// How the indentation of a new line is computed. A heuristic the buffer's language cannot
/// support, for want of an indent query, falls back to [`Self::Simple`].
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub enum IndentHeuristic {
    /// As many levels as the line the cursor is on has whole.
    Simple,
    /// The level the language's indent query computes for the new line.
    TreeSitter,
    /// The indentation of a line above, shifted by the levels the indent query computes between
    /// it and the new line, so code indented its own way keeps its indentation.
    #[default]
    Hybrid,
}

/// How a buffer is indented: what a level is made of and how wide a tab is drawn.
///
/// Every indentation computation for a buffer goes through one of these, so they all agree.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Indentation {
    style: IndentStyle,
    tab_width: NonZeroU16,
}

impl Indentation {
    pub fn new(style: IndentStyle, tab_width: NonZeroU16) -> Self {
        Self { style, tab_width }
    }

    pub fn style(&self) -> IndentStyle {
        self.style
    }

    /// The columns a tab advances to the next multiple of.
    pub fn tab_width(&self) -> usize {
        usize::from(self.tab_width.get())
    }

    /// The columns one level of indentation takes.
    pub fn level_width(&self) -> usize {
        self.style.indent_width(self.tab_width())
    }

    /// One level of indentation.
    pub fn unit(&self) -> &'static str {
        self.style.as_str()
    }

    /// The indentation for `levels` levels.
    pub fn levels(&self, levels: usize) -> String {
        self.unit().repeat(levels)
    }

    /// The whole levels `line`'s leading whitespace makes up.
    pub fn level_of(&self, line: RopeSlice) -> usize {
        leading_width(line, self.tab_width()) / self.level_width()
    }

    /// Pushes `line`'s leading whitespace onto `dst` rewritten in this style, keeping its width
    /// when it follows `prefix` on the same row. Returns how many chars of `line` it replaced.
    pub fn normalize(&self, prefix: RopeSlice, line: RopeSlice, dst: &mut Tendril) -> usize {
        let tab_width = self.tab_width();
        let offset = visual_width(prefix, tab_width);
        let mut len = 0;
        let mut original_len = 0;
        for ch in line.chars() {
            match ch {
                '\t' => len += tab_width_at(len + offset, self.tab_width.get()),
                ' ' => len += 1,
                _ => break,
            }
            original_len += 1;
        }
        if self.style == IndentStyle::Tabs {
            dst.extend(std::iter::repeat_n('\t', len / tab_width));
            len %= tab_width;
        }
        dst.extend(std::iter::repeat_n(' ', len));
        original_len
    }

    /// `base` with `levels` levels added, or removed when negative, never below no indentation.
    pub fn add_levels(&self, mut base: String, levels: isize) -> String {
        if levels >= 0 {
            base.push_str(&self.levels(levels.unsigned_abs()));
            return base;
        }
        // A tab's width depends on where it starts, so the cut is found walking forward.
        let tab_width = self.tab_width();
        let target = visual_width(RopeSlice::from(base.as_str()), tab_width)
            .saturating_sub(levels.unsigned_abs() * self.level_width());
        let mut col = 0;
        let mut end = base.len();
        for (byte, ch) in base.char_indices() {
            let width = if ch == '\t' { tab_width_at(col, self.tab_width.get()) } else { 1 };
            if col + width > target {
                end = byte;
                break;
            }
            col += width;
        }
        base.truncate(end);
        base
    }
}

/// What a buffer's indentation should be, line by line, for its text as it is now.
///
/// Built from a buffer, it borrows the buffer's text and syntax tree, so the buffer must not
/// change while it lives. Positions are char indices into that text.
#[derive(Clone, Copy)]
pub struct IndentContext<'a> {
    rope: &'a Rope,
    text: RopeSlice<'a>,
    syntax: Option<&'a Syntax>,
    language: Option<&'a LanguageConfiguration>,
    languages: &'a LanguageRegistry,
    indentation: Indentation,
    heuristic: IndentHeuristic,
    line_ending: LineEnding,
    continue_comments: bool,
}

impl<'a> IndentContext<'a> {
    pub fn new(buffer: &'a Buffer, languages: &'a LanguageRegistry, editor: &EditorConfig) -> Self {
        let state = buffer.language.as_ref();
        Self {
            rope: &buffer.rope,
            text: buffer.rope.slice(..),
            syntax: state.and_then(|state| state.syntax.as_ref()),
            language: state.map(|state| &*state.config),
            languages,
            indentation: buffer.indentation(editor),
            heuristic: editor.indent_heuristic,
            line_ending: buffer.line_ending,
            continue_comments: editor.continue_comments,
        }
    }

    /// The buffer's indentation, as [`Buffer::indentation`] resolves it.
    pub fn indentation(&self) -> Indentation {
        self.indentation
    }

    pub(crate) fn rope(&self) -> &'a Rope {
        self.rope
    }

    pub(crate) fn text(&self) -> RopeSlice<'a> {
        self.text
    }

    /// The indentation for a new line made by breaking `line` at `pos`, the text after `pos`
    /// moving down with it. Without an indent query for the buffer's language, or with
    /// [`IndentHeuristic::Simple`], it is `fallback_line`'s indentation.
    ///
    /// Enter passes the cursor's line and position for both. `o` passes the line's end. `O` passes
    /// the end of the line above and the cursor's line as `fallback_line`; on the first line, `0`
    /// for all three.
    pub fn indent_for_new_line(&self, line: usize, pos: usize, fallback_line: usize) -> String {
        if self.heuristic != IndentHeuristic::Simple
            && let Some((syntax, query)) = self.query()
            && let Some(indent) = engine::treesitter_indent_for_pos(
                query,
                syntax,
                self.languages,
                &self.indentation,
                self.text,
                line,
                pos,
                true,
            )
        {
            if self.heuristic == IndentHeuristic::Hybrid
                && let Some(relative) = self.relative_to_line_above(syntax, query, line, &indent)
            {
                return relative;
            }
            return indent.to_string(&self.indentation);
        }
        self.indentation.levels(self.indentation.level_of(self.text.line(fallback_line)))
    }

    /// `indent` shifted from the actual indentation of one of the few non-blank lines at or above
    /// `line` that aligns the same way, so code indented its own way keeps its indentation.
    fn relative_to_line_above(
        &self,
        syntax: &Syntax,
        query: &query::IndentQuery,
        line: usize,
        indent: &engine::ComputedIndent,
    ) -> Option<String> {
        const MAX_ATTEMPTS: usize = 4;
        (0..=line)
            .rev()
            .filter_map(|line_idx| {
                let first = self.text.line(line_idx).first_non_whitespace_char()?;
                Some((line_idx, first))
            })
            .take(MAX_ATTEMPTS)
            .find_map(|(line_idx, first)| {
                let computed = engine::treesitter_indent_for_pos(
                    query,
                    syntax,
                    self.languages,
                    &self.indentation,
                    self.text,
                    line_idx,
                    self.text.line_to_char(line_idx) + first,
                    false,
                )?;
                let leading_whitespace = self.text.line(line_idx).slice(..first);
                indent.relative_indent(&computed, leading_whitespace, &self.indentation)
            })
    }

    /// The indentation the existing `line` should have, or `None` when it is blank or the
    /// buffer's language has no indent query. A line inside a multi-line string or comment keeps
    /// its own.
    pub fn indent_for_line(&self, line: usize) -> Option<String> {
        let (syntax, query) = self.query()?;
        let first = self.text.line(line).first_non_whitespace_char()?;
        engine::treesitter_indent_for_pos(
            query,
            syntax,
            self.languages,
            &self.indentation,
            self.text,
            line,
            self.text.line_to_char(line) + first,
            false,
        )
        .map(|indent| indent.to_string(&self.indentation))
    }

    /// The changes that give each non-blank line in `lines` the indentation
    /// [`Self::indent_for_line`] computes, leaving those it has none for.
    pub fn reindent(&self, lines: Range<usize>) -> Vec<Change> {
        let lines = lines.start.min(self.text.len_lines())..lines.end.min(self.text.len_lines());
        lines
            .filter_map(|line| {
                let indent = self.indent_for_line(line)?;
                let slice = self.text.line(line);
                let first = slice.first_non_whitespace_char()?;
                let start = self.text.line_to_char(line);
                (slice.slice(..first) != indent.as_str())
                    .then(|| (start, start + first, Some(Tendril::from(indent))))
            })
            .collect()
    }

    /// Whether the token at `pos`, first on its line, closes an indent scope, like `}` or `else`.
    pub fn is_outdent_token_at(&self, pos: usize) -> bool {
        self.query().is_some_and(|(syntax, query)| {
            let byte = self.text.char_to_byte(pos) as u32;
            engine::is_outdent_token_at(query, syntax, self.languages, self.text, byte)
        })
    }

    /// Whether `pos` is inside a string or comment that began on an earlier line, where leading
    /// whitespace is content rather than indentation.
    pub fn is_opaque_interior(&self, pos: usize) -> bool {
        self.query().is_some_and(|(syntax, query)| {
            let byte = self.text.char_to_byte(pos) as u32;
            engine::is_opaque_interior(query, syntax, self.languages, self.text, byte)
        })
    }

    /// The line comment token `line` starts with, to start a new line below it with, from the
    /// languages at the line's first character, innermost first. `None` when the token is not
    /// in a comment there, like `#` in a string, or the line is a shebang.
    pub fn continued_comment_token(&self, line: usize) -> Option<&'a str> {
        if line == 0 && self.text.starts_with("#!") {
            return None;
        }
        let first = self.text.line(line).first_non_whitespace_char()?;
        let Some(syntax) = self.syntax else {
            return self.language.and_then(|config| comment_token(self.text, line, config));
        };
        let byte = self.text.char_to_byte(self.text.line_to_char(line) + first) as u32;
        let token = syntax.layers_for_byte_range(byte, byte).fold(None, |token, layer| {
            let config = self.languages.language(syntax.layer_language(layer)).config();
            comment_token(self.text, line, config).or(token)
        });
        // A language that doesn't highlight comments always continues them.
        token.filter(|_| syntax.is_comment_at(self.text, self.languages, byte) != Some(false))
    }

    /// Whether `pos` is in a comment, by the highlights of the languages there; `None` when none
    /// of them highlights comments or there is no syntax tree.
    pub fn is_comment_at(&self, pos: usize) -> Option<bool> {
        let byte = self.text.char_to_byte(pos) as u32;
        self.syntax?.is_comment_at(self.text, self.languages, byte)
    }

    fn query(&self) -> Option<(&'a Syntax, &'a query::IndentQuery)> {
        let syntax = self.syntax?;
        Some((syntax, self.languages.indent_query(syntax.root_language())?))
    }
}

/// The longest of `config`'s line comment tokens that `line` starts with.
fn comment_token<'c>(
    text: RopeSlice,
    line: usize,
    config: &'c LanguageConfiguration,
) -> Option<&'c str> {
    let line = text.line(line);
    let start = line.first_non_whitespace_char()?;
    config
        .comment_tokens
        .iter()
        .map(String::as_str)
        .filter(|token| line.slice(start..).starts_with(token))
        .max_by_key(|token| token.len())
}

/// What each source says about a buffer's indentation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndentSources {
    /// Set by the user for this buffer; outlives reloads.
    pub(crate) manual: Option<IndentStyle>,
    pub(crate) editorconfig_style: Option<IndentStyle>,
    pub(crate) editorconfig_tab_width: Option<NonZeroU16>,
    /// What the text used when it was last opened or reloaded.
    pub(crate) detected: Option<IndentStyle>,
}

impl IndentSources {
    pub(crate) fn new(text: &Rope, editorconfig: &EditorConfigProperties) -> Self {
        let mut sources = Self::default();
        sources.detect(text, editorconfig);
        sources
    }

    /// Takes in what `.editorconfig` and `text` say now, keeping the manual style.
    pub(crate) fn detect(&mut self, text: &Rope, editorconfig: &EditorConfigProperties) {
        self.editorconfig_style = editorconfig.indent_style;
        self.editorconfig_tab_width = editorconfig.tab_width;
        self.detected = auto_detect_indent_style(text);
    }

    /// The first source with an answer wins: manual, `.editorconfig`, detected, language, editor.
    pub(crate) fn resolve(
        &self,
        language: Option<&LanguageIndent>,
        editor: &EditorConfig,
    ) -> Indentation {
        let style = self
            .manual
            .or(self.editorconfig_style)
            .or(self.detected)
            .or(language.map(|indent| indent.unit))
            .unwrap_or(editor.indent_style);
        let tab_width = self
            .editorconfig_tab_width
            .or(language.map(|indent| indent.tab_width))
            .unwrap_or(editor.tab_width);
        Indentation::new(style, tab_width)
    }
}

/// The columns `line`'s leading spaces and tabs take.
fn leading_width(line: RopeSlice, tab_width: usize) -> usize {
    let mut len = 0;
    for ch in line.chars() {
        match ch {
            '\t' => len += tab_width_at(len, tab_width as u16),
            ' ' => len += 1,
            _ => break,
        }
    }
    len
}

/// The columns `text`, one row without line breaks, takes.
fn visual_width(text: RopeSlice, tab_width: usize) -> usize {
    let mut col = 0;
    for grapheme in text.graphemes() {
        if grapheme == "\t" {
            col += tab_width_at(col, tab_width as u16);
        } else {
            col += crate::graphemes::grapheme_width(&std::borrow::Cow::from(grapheme));
        }
    }
    col
}

/// The indent style most of `text`'s first 1000 lines step by, or `None` when no style is clearly
/// ahead of the others.
pub fn auto_detect_indent_style(text: &Rope) -> Option<IndentStyle> {
    // Index 0 counts tab increases, index n counts increases of n spaces.
    let histogram: [usize; MAX_INDENT as usize + 1] = {
        let mut histogram = [0; MAX_INDENT as usize + 1];
        let mut prev_line_is_tabs = false;
        let mut prev_line_leading_count = 0usize;

        'outer: for line in text.lines().take(1000) {
            let mut c_iter = line.chars();

            let is_tabs = match c_iter.next() {
                Some('\t') => true,
                Some(' ') => false,
                Some(c) if char_is_line_ending(c) => continue,
                _ => {
                    prev_line_is_tabs = false;
                    prev_line_leading_count = 0;
                    continue;
                }
            };

            let mut leading_count = 1;
            let mut count_is_done = false;
            for c in c_iter {
                match c {
                    '\t' if is_tabs && !count_is_done => leading_count += 1,
                    ' ' if !is_tabs && !count_is_done => leading_count += 1,
                    // Other whitespace ends the indent, but the line may still be blank.
                    c if char_is_whitespace(c) => count_is_done = true,
                    c if char_is_line_ending(c) => continue 'outer,
                    _ => break,
                }

                if leading_count > 256 {
                    continue 'outer;
                }
            }

            if (prev_line_is_tabs == is_tabs || prev_line_leading_count == 0)
                && prev_line_leading_count < leading_count
            {
                if is_tabs {
                    histogram[0] += 1;
                } else {
                    let amount = leading_count - prev_line_leading_count;
                    if amount <= MAX_INDENT as usize {
                        histogram[amount] += 1;
                    }
                }
            }

            prev_line_is_tabs = is_tabs;
            prev_line_leading_count = leading_count;
        }

        // Tabs are a strong signal; single spaces are mostly comment alignment.
        histogram[0] *= 2;
        if histogram[1] > 1 {
            histogram[1] /= 2;
        }

        histogram
    };

    let (indent, &indent_freq) = histogram.iter().enumerate().max_by_key(|(_, freq)| **freq)?;
    let runner_up = histogram
        .iter()
        .enumerate()
        .filter(|(idx, _)| *idx != indent)
        .map(|(_, freq)| *freq)
        .max()
        .unwrap_or(0);

    if indent_freq >= 1 && (runner_up as f64 / indent_freq as f64) < 0.66 {
        Some(match indent {
            0 => IndentStyle::Tabs,
            _ => IndentStyle::Spaces(indent as u8),
        })
    } else {
        None
    }
}

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod tests;
