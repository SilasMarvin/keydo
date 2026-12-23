//! How text is indented: styles, a buffer's resolved indentation, detecting what a file uses,
//! and the context that computes the indentation of new and existing lines.
//!
//! Partly derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/indent.rs>

mod comment;
mod edit;
mod engine;
pub(crate) mod query;
mod sources;

use std::num::NonZeroU8;
use std::ops::Range;

pub use comment::CommentStyle;
pub use comment::NoCommentTokens;
pub use edit::LineEdge;
pub(crate) use edit::Open;
use engine::Target;
use keydo_stdx::rope::RopeSliceExt;
use ropey::Rope;
use ropey::RopeSlice;
use serde::Deserialize;
use serde::Serialize;
use smallvec::SmallVec;
pub use sources::IndentKind;
pub use sources::IndentSettings;
pub(crate) use sources::IndentSources;

use crate::Tendril;
use crate::buffer::core::Buffer;
use crate::chars::char_is_line_ending;
use crate::chars::char_is_whitespace;
use crate::config::EditorConfig;
use crate::graphemes::tab_width_at;
use crate::line_ending::LineEnding;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;
use crate::syntax::config::LanguageConfig;
use crate::transaction::Change;

/// Columns, 1 to `MAX`: how wide one level of space indentation is, or how far a tab advances.
macro_rules! columns {
    ($(#[$meta:meta])* $name:ident, $what:literal) => {
        $(#[$meta])*
        #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(NonZeroU8);

        impl $name {
            /// The most columns there can be.
            pub const MAX: u8 = 16;

            /// `None` unless `columns` is 1 to [`Self::MAX`].
            pub const fn new(columns: u8) -> Option<Self> {
                match NonZeroU8::new(columns) {
                    Some(columns) if columns.get() <= Self::MAX => Some(Self(columns)),
                    _ => None,
                }
            }

            /// The columns, 1 to [`Self::MAX`].
            pub const fn get(self) -> u8 {
                self.0.get()
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u8(self.get())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let columns = i64::deserialize(deserializer)?;
                u8::try_from(columns).ok().and_then(Self::new).ok_or_else(|| {
                    serde::de::Error::custom(format_args!(
                        concat!($what, " is 1 to {} columns, not {}"),
                        Self::MAX,
                        columns
                    ))
                })
            }
        }
    };
}

columns!(
    /// The columns one level of space indentation takes.
    IndentWidth,
    "an indent width"
);
columns!(
    /// The columns a tab advances to the next multiple of.
    TabWidth,
    "a tab width"
);

impl IndentWidth {
    /// A tab width as wide, for a level of spaces as wide as a tab.
    pub const fn to_tab_width(self) -> TabWidth {
        TabWidth(self.0)
    }
}

impl TabWidth {
    /// An indent width as wide, for a level of tabs counted in columns.
    pub const fn to_indent_width(self) -> IndentWidth {
        IndentWidth(self.0)
    }
}

// 16 spaces
const INDENTS: &str = "                ";

/// What one level of indentation is made of.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum IndentStyle {
    /// One tab.
    Tabs,
    /// That many spaces.
    Spaces(IndentWidth),
}

impl IndentStyle {
    /// Levels of `width` spaces, for tests that know `width` is 1 to 16.
    #[cfg(test)]
    pub(crate) fn spaces(width: u8) -> Self {
        Self::Spaces(IndentWidth::new(width).expect("1 to 16"))
    }

    pub(crate) fn kind(self) -> IndentKind {
        match self {
            IndentStyle::Tabs => IndentKind::Tabs,
            IndentStyle::Spaces(_) => IndentKind::Spaces,
        }
    }
}

/// How the indentation of a new line is computed. A heuristic the buffer's language cannot
/// support, for want of an indent query, falls back to [`Self::Simple`].
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum IndentHeuristic {
    /// The indentation of the line the cursor is on.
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
pub struct Indentation {
    style: IndentStyle,
    tab_width: TabWidth,
}

impl Indentation {
    /// Levels of `style`, with tabs drawn `tab_width` columns wide.
    pub const fn new(style: IndentStyle, tab_width: TabWidth) -> Self {
        Self { style, tab_width }
    }

    /// Levels of `width` spaces, with tabs drawn as wide as a level.
    pub const fn spaces(width: IndentWidth) -> Self {
        Self::new(IndentStyle::Spaces(width), width.to_tab_width())
    }

    /// Levels of one tab, each `tab_width` columns wide.
    pub const fn tabs(tab_width: TabWidth) -> Self {
        Self::new(IndentStyle::Tabs, tab_width)
    }

    /// The same levels, with tabs drawn `tab_width` columns wide.
    pub const fn with_tab_width(self, tab_width: TabWidth) -> Self {
        Self::new(self.style, tab_width)
    }

    /// What one level is made of.
    pub const fn style(&self) -> IndentStyle {
        self.style
    }

    /// The columns a tab advances to the next multiple of.
    pub const fn tab_width(&self) -> TabWidth {
        self.tab_width
    }

    /// The columns one level of indentation takes: a tab's with tabs.
    pub const fn level_width(&self) -> IndentWidth {
        match self.style {
            IndentStyle::Tabs => self.tab_width.to_indent_width(),
            IndentStyle::Spaces(width) => width,
        }
    }

    pub(crate) fn tab_columns(&self) -> usize {
        usize::from(self.tab_width.get())
    }

    pub(crate) fn level_columns(&self) -> usize {
        usize::from(self.level_width().get())
    }

    /// One level of indentation.
    pub fn unit(&self) -> &'static str {
        match self.style {
            IndentStyle::Tabs => "\t",
            IndentStyle::Spaces(width) => &INDENTS[..usize::from(width.get())],
        }
    }

    /// The indentation for `levels` levels.
    pub fn levels(&self, levels: usize) -> String {
        self.unit().repeat(levels)
    }

    /// The whole levels `line`'s leading whitespace makes up.
    pub(crate) fn level_of(&self, line: RopeSlice) -> usize {
        leading_width(line, 0, self.tab_columns()) / self.level_columns()
    }

    /// `line`, a line of text inserted after `prefix` on its row, split into its leading
    /// whitespace rewritten in this style and the rest. Each leading tab is one level and each
    /// space one column, as a snippet or a completion means them, so the text keeps its shape in
    /// the buffer's indentation.
    pub fn reindent_leading<'l>(&self, prefix: &str, line: &'l str) -> (String, &'l str) {
        let rest = line.trim_start_matches([' ', '\t']);
        let level = &INDENTS[..self.level_columns()];
        let columns = line[..line.len() - rest.len()].replace('\t', level);
        (self.leading_in_style(RopeSlice::from(prefix), RopeSlice::from(columns.as_str())), rest)
    }

    /// `line`'s leading whitespace rewritten in this style, ending at the column it ends at when
    /// it follows `prefix` on the same row.
    pub(crate) fn leading_in_style(&self, prefix: RopeSlice, line: RopeSlice) -> String {
        let tab_width = self.tab_columns();
        let start = visual_width(prefix, tab_width);
        let end = leading_width(line, start, tab_width);
        let mut leading = String::new();
        let mut column = start;
        if self.style == IndentStyle::Tabs {
            while column + tab_width_at(column, tab_width) <= end {
                leading.push('\t');
                column += tab_width_at(column, tab_width);
            }
        }
        leading.extend(std::iter::repeat_n(' ', end - column));
        leading
    }

    /// `base` with `levels` levels added, or removed when negative, never below no indentation.
    pub(crate) fn add_levels(&self, mut base: String, levels: isize) -> String {
        if levels >= 0 {
            base.push_str(&self.levels(levels.unsigned_abs()));
            return base;
        }
        // A tab's width depends on where it starts, so the cut is found walking forward.
        let tab_width = self.tab_columns();
        let target = visual_width(RopeSlice::from(base.as_str()), tab_width)
            .saturating_sub(levels.unsigned_abs() * self.level_columns());
        let mut col = 0;
        let mut end = base.len();
        for (byte, ch) in base.char_indices() {
            let width = if ch == '\t' { tab_width_at(col, tab_width) } else { 1 };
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
pub(crate) struct IndentContext<'a> {
    rope: &'a Rope,
    text: RopeSlice<'a>,
    syntax: Option<&'a Syntax>,
    language: Option<&'a LanguageConfig>,
    languages: &'a LanguageRegistry,
    indentation: Indentation,
    heuristic: IndentHeuristic,
    line_ending: LineEnding,
    continue_comments: bool,
}

impl<'a> IndentContext<'a> {
    pub(crate) fn new(
        buffer: &'a Buffer,
        languages: &'a LanguageRegistry,
        editor: &EditorConfig,
    ) -> Self {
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

    pub(crate) fn rope(&self) -> &'a Rope {
        self.rope
    }

    pub(crate) fn text(&self) -> RopeSlice<'a> {
        self.text
    }

    /// The indentation for a new line made by breaking `line` at `pos`, the text after `pos`
    /// moving down with it. Without an indent query for the buffer's language, or with
    /// [`IndentHeuristic::Simple`], it is `fallback_line`'s indentation, as wide, in the buffer's
    /// style. `fallback_line` is the line the new one should copy: `line` itself, or the line
    /// below when the new line opens above it.
    pub(crate) fn indent_for_new_line(
        &self,
        line: usize,
        pos: usize,
        fallback_line: usize,
    ) -> String {
        if self.heuristic != IndentHeuristic::Simple
            && let Some((indent, query)) =
                engine::treesitter_indent_for_pos(self, line, pos, Target::NewLine)
        {
            if self.heuristic == IndentHeuristic::Hybrid
                && let Some(relative) = self.relative_to_line_above(query, line, &indent)
            {
                return relative;
            }
            return indent.to_string(&self.indentation);
        }
        self.indentation.leading_in_style(RopeSlice::from(""), self.text.line(fallback_line))
    }

    /// `indent` shifted from the actual indentation of one of the few non-blank lines at or above
    /// `line` that aligns the same way, so code indented its own way keeps its indentation. The
    /// search stops at a line another indent query indents, like a Markdown fence above Rust.
    fn relative_to_line_above(
        &self,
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
            .take_while(|&(line_idx, first)| {
                let byte = self.text.char_to_byte(self.text.line_to_char(line_idx) + first) as u32;
                self.indent_tree_at(byte).is_some_and(|tree| std::ptr::eq(tree.query, query))
            })
            .take(MAX_ATTEMPTS)
            .find_map(|(line_idx, first)| {
                let pos = self.text.line_to_char(line_idx) + first;
                let (computed, _) =
                    engine::treesitter_indent_for_pos(self, line_idx, pos, Target::Existing)?;
                let leading_whitespace = self.text.line(line_idx).slice(..first);
                indent.relative_indent(&computed, leading_whitespace, &self.indentation)
            })
    }

    /// The indentation the existing `line` should have, or `None` when it is blank or the
    /// buffer's language has no indent query. A line inside a multi-line string or comment keeps
    /// its own.
    pub(crate) fn indent_for_line(&self, line: usize) -> Option<String> {
        let first = self.text.line(line).first_non_whitespace_char()?;
        let pos = self.text.line_to_char(line) + first;
        engine::treesitter_indent_for_pos(self, line, pos, Target::Existing)
            .map(|(indent, _)| indent.to_string(&self.indentation))
    }

    /// The changes that give each non-blank line in `lines` the indentation
    /// [`Self::indent_for_line`] computes, leaving those it has none for.
    pub(crate) fn reindent(&self, lines: Range<usize>) -> Vec<Change> {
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
    #[cfg(test)]
    pub(crate) fn is_outdent_token_at(&self, pos: usize) -> bool {
        let byte = self.text.char_to_byte(pos) as u32;
        self.indent_tree_at(byte)
            .is_some_and(|tree| engine::is_outdent_token_at(&tree, self.text, byte))
    }

    /// Whether `pos` is inside a string or comment that began on an earlier line, where leading
    /// whitespace is content rather than indentation.
    #[cfg(test)]
    pub(crate) fn is_opaque_interior(&self, pos: usize) -> bool {
        let byte = self.text.char_to_byte(pos) as u32;
        self.indent_tree_at(byte)
            .is_some_and(|tree| engine::is_opaque_interior(&tree, self.text, byte))
    }

    /// The line comment token `line` starts with, to start a new line below it with, from the
    /// languages at the line's first character, innermost first. `None` when the token is not
    /// in a comment there, like `#` in a string, or the line is a shebang.
    pub(crate) fn continued_comment_token(&self, line: usize) -> Option<&'a str> {
        if line == 0 && self.text.starts_with("#!") {
            return None;
        }
        let first = self.text.line(line).first_non_whitespace_char()?;
        let Some(syntax) = self.syntax else {
            return self.language.and_then(|config| comment_token(self.text, line, config));
        };
        let byte = self.text.char_to_byte(self.text.line_to_char(line) + first) as u32;
        let token = self
            .languages_at(byte)
            .into_iter()
            .find_map(|config| comment_token(self.text, line, config));
        // A language that doesn't highlight comments always continues them.
        token.filter(|_| {
            syntax.highlights_as(self.text, self.languages, byte, "comment") != Some(false)
        })
    }

    /// What a new line below `line` starts with after its indentation to stay in the comment
    /// or block quote `line` is in: a comment token, or the quote markers `line` starts with,
    /// like `> > ` in Markdown, each followed by a space; only the markers before `until`, the
    /// char where the line breaks. `None` without either, or when
    /// [`EditorConfig::continue_comments`](crate::config::EditorConfig) is off.
    pub(crate) fn continued_prefix(&self, line: usize, until: usize) -> Option<String> {
        if !self.continue_comments {
            return None;
        }
        if let Some(token) = self.continued_comment_token(line) {
            // A run of the token, like Lisp's `;;`, continues as the same run.
            let slice = self.text.line(line);
            let rest = slice.slice(slice.first_non_whitespace_char()?..);
            let len = token.chars().count();
            let run = (1..)
                .take_while(|n| rest.get_slice(n * len - len..n * len).is_some_and(|s| s == token))
                .count();
            return Some(format!("{} ", token.repeat(run)));
        }
        let slice = self.text.line(line);
        let first = slice.first_non_whitespace_char()?;
        let byte = self.text.char_to_byte(self.text.line_to_char(line) + first) as u32;
        let config = self.languages_at(byte).into_iter().find(|c| !c.quote_tokens.is_empty())?;
        let rest = slice.slice(first..);
        let limit = until.saturating_sub(self.text.line_to_char(line) + first);
        let (mut end, mut at) = (0, 0);
        loop {
            let blank = rest.chars_at(at).take_while(|ch| *ch == ' ' || *ch == '\t').count();
            let after = rest.slice(at + blank..);
            let Some(token) = config.quote_tokens.iter().find(|token| after.starts_with(token))
            else {
                break;
            };
            at += blank + token.chars().count();
            if at > limit {
                break;
            }
            end = at;
        }
        if end == 0 {
            return None;
        }
        let quoted = self.syntax.is_none_or(|syntax| {
            syntax.highlights_as(self.text, self.languages, byte, "markup.quote") != Some(false)
        });
        quoted.then(|| format!("{} ", rest.slice(..end)))
    }

    /// The indent query for `byte` and the tree it runs over: those of [`Syntax::indent_layer`],
    /// so a Rust block in Markdown indents though Markdown has none, when that layer's language
    /// has a query and the layer is parsed; else the document's. `None` when neither has a query.
    fn indent_tree_at(&self, byte: u32) -> Option<engine::IndentTree<'a>> {
        let syntax = self.syntax?;
        let layer = syntax.indent_layer(byte);
        if layer != syntax.root_layer()
            && let Some(query) = self.languages.indent_query(syntax.layer_language(layer))
            && let Some(tree) = syntax.layer_tree(layer)
        {
            return Some(engine::IndentTree {
                syntax,
                query,
                root: tree.root_node(),
                injected: true,
            });
        }
        let query = self.languages.indent_query(syntax.root_language())?;
        Some(engine::IndentTree { syntax, query, root: syntax.tree().root_node(), injected: false })
    }

    /// The languages whose layers include `byte`, innermost first; without a syntax tree, the
    /// buffer's.
    pub(crate) fn languages_at(&self, byte: u32) -> SmallVec<[&'a LanguageConfig; 2]> {
        let Some(syntax) = self.syntax else { return self.language.into_iter().collect() };
        let mut configs: SmallVec<[&'a LanguageConfig; 2]> = syntax
            .layers_for_byte_range(byte, byte)
            .map(|layer| &**self.languages.language(syntax.layer_language(layer)).config())
            .collect();
        configs.reverse();
        configs
    }
}

/// The longest of `config`'s line comment tokens that `line` starts with.
fn comment_token<'c>(text: RopeSlice, line: usize, config: &'c LanguageConfig) -> Option<&'c str> {
    let line = text.line(line);
    let start = line.first_non_whitespace_char()?;
    config
        .comment_tokens
        .iter()
        .map(String::as_str)
        .filter(|token| line.slice(start..).starts_with(token))
        .max_by_key(|token| token.len())
}

/// The column `line`'s leading whitespace ends at, when the line starts at column `from`.
pub(crate) fn leading_width(line: RopeSlice, from: usize, tab_width: usize) -> usize {
    let mut len = from;
    for ch in line.chars() {
        match ch {
            '\t' => len += tab_width_at(len, tab_width),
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
            col += tab_width_at(col, tab_width);
        } else {
            col += crate::graphemes::grapheme_width(&std::borrow::Cow::from(grapheme));
        }
    }
    col
}

/// The indent style most of `text`'s first 1000 lines step by, or `None` when no style is clearly
/// ahead of the others.
pub(crate) fn auto_detect_indent_style(text: &Rope) -> Option<IndentStyle> {
    // Index 0 counts tab increases, index n counts increases of n spaces.
    let histogram: [usize; IndentWidth::MAX as usize + 1] = {
        let mut histogram = [0; IndentWidth::MAX as usize + 1];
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
                    if amount <= usize::from(IndentWidth::MAX) {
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
            _ => IndentStyle::Spaces(IndentWidth::new(indent as u8)?),
        })
    } else {
        None
    }
}

/// Says a test is skipped because `what`'s grammar isn't built, or fails it when
/// `KEYDO_REQUIRE_GRAMMARS` is set, so a run that means to test with grammars cannot skip.
#[cfg(test)]
pub(crate) fn skip_without_grammar(what: &str) {
    assert!(
        std::env::var_os("KEYDO_REQUIRE_GRAMMARS").is_none(),
        "the {what} grammar isn't built, and KEYDO_REQUIRE_GRAMMARS is set"
    );
    eprintln!("skipping: the {what} grammar isn't built; `kdc --grammar --build` builds it");
}

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod tests;
