//! How text is indented: styles, a buffer's resolved indentation, and detecting what a file uses.
//!
//! Partly derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/indent.rs>

use std::num::NonZeroU16;
use std::str::FromStr;

use keydo_stdx::rope::RopeSliceExt;
use ropey::Rope;
use ropey::RopeSlice;
use serde::Deserialize;
use snafu::Snafu;

use crate::Tendril;
use crate::chars::char_is_line_ending;
use crate::chars::char_is_whitespace;
use crate::config::EditorConfig;
use crate::editorconfig::EditorConfigProperties;
use crate::graphemes::tab_width_at;
use crate::syntax::config::LanguageIndent;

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
    /// Copy the indentation of the line the cursor is on.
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
mod tests;
