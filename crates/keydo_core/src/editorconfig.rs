//! What [EditorConfig](https://editorconfig.org) files say about a path, following the
//! [spec](https://spec.editorconfig.org/) at version 0.17.2.
//!
//! Derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/editor_config.rs>

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use encoding_rs::Encoding;
use globset::GlobBuilder;
use globset::GlobMatcher;
use keydo_stdx::error::with_causes;

use crate::indent::IndentKind;
use crate::indent::IndentSettings;
use crate::indent::IndentWidth;
use crate::indent::TabWidth;
use crate::line_ending::LineEnding;

/// The properties keydo reads from the `.editorconfig` files that apply to a path; `None` where
/// none of them says.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditorConfigProperties {
    pub(crate) indent: IndentSettings,
    /// `indent_size = tab` with no `tab_width`: a level of spaces is as wide as a tab is drawn,
    /// whichever source gives the tab width.
    pub(crate) indent_size_is_tab_width: bool,
    pub(crate) line_ending: Option<LineEnding>,
    pub(crate) encoding: Option<&'static Encoding>,
    pub(crate) whitespace: WhitespaceProperties,
}

/// What `.editorconfig` says a save does to whitespace; `None` where it does not say.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WhitespaceProperties {
    pub(crate) trim_trailing_whitespace: Option<bool>,
    pub(crate) insert_final_newline: Option<bool>,
}

impl EditorConfigProperties {
    /// Reads every `.editorconfig` from `path`'s directory up to one with `root = true`. A file
    /// that cannot be read is skipped, and so is a section whose glob cannot compile.
    pub(crate) fn find(path: &Path) -> Self {
        let Ok(path) = std::path::absolute(path) else { return Self::default() };
        let mut configs = Vec::new();
        for dir in path.ancestors().skip(1) {
            let file = dir.join(".editorconfig");
            let contents = match fs::read_to_string(&file) {
                Ok(contents) => contents,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => {
                    tracing::warn!(
                        "Could not read {file:?}, so it is ignored: {}",
                        with_causes(&err)
                    );
                    continue;
                }
            };
            let ini = Ini::parse(&contents, &file);
            let is_root = ini.pairs.get("root").map(AsRef::as_ref) == Some("true");
            configs.push((ini, dir));
            if is_root {
                break;
            }
        }

        // Closer files are applied last, so their pairs win.
        let mut pairs = Pairs::new();
        for (ini, dir) in configs.into_iter().rev() {
            let relative = path.strip_prefix(dir).expect("dir is an ancestor of path");
            for section in ini.sections {
                if section.glob.is_some_and(|glob| glob.is_match(relative)) {
                    pairs.extend(section.pairs);
                }
            }
        }
        Self::from_pairs(&pairs)
    }

    fn from_pairs(pairs: &Pairs) -> Self {
        let columns = |key: &str| pairs.get(key).and_then(|value| value.parse::<u8>().ok());
        let tab_width = columns("tab_width").and_then(TabWidth::new);
        let size = pairs.get("indent_size").map(AsRef::as_ref);
        let indent_width = match size {
            Some("tab") => tab_width.map(TabWidth::to_indent_width),
            _ => columns("indent_size").and_then(IndentWidth::new),
        };
        let kind = pairs.get("indent_style").and_then(|value| match value.as_ref() {
            "tab" => Some(IndentKind::Tabs),
            "space" => Some(IndentKind::Spaces),
            _ => None,
        });
        let indent = IndentSettings {
            kind,
            indent_width,
            // The spec defaults `tab_width` to a numeric `indent_size`.
            tab_width: tab_width
                .or(indent_width.filter(|_| size != Some("tab")).map(IndentWidth::to_tab_width)),
        };
        let line_ending = pairs.get("end_of_line").and_then(|value| match value.as_ref() {
            "lf" => Some(LineEnding::LF),
            "crlf" => Some(LineEnding::Crlf),
            "cr" => Some(LineEnding::CR),
            _ => None,
        });
        // `utf-8-bom` is discouraged by the spec and left to detection.
        let encoding = pairs.get("charset").and_then(|value| match value.as_ref() {
            "latin1" => Some(encoding_rs::WINDOWS_1252),
            "utf-8" => Some(encoding_rs::UTF_8),
            "utf-16le" => Some(encoding_rs::UTF_16LE),
            "utf-16be" => Some(encoding_rs::UTF_16BE),
            _ => None,
        });

        let flag = |key: &str| {
            pairs.get(key).and_then(|value| match value.as_ref() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            })
        };
        let whitespace = WhitespaceProperties {
            trim_trailing_whitespace: flag("trim_trailing_whitespace"),
            insert_final_newline: flag("insert_final_newline"),
        };

        let indent_size_is_tab_width = size == Some("tab") && tab_width.is_none();
        Self { indent, indent_size_is_tab_width, line_ending, encoding, whitespace }
    }
}

type Pairs = HashMap<Box<str>, Box<str>>;

#[derive(Debug)]
struct Section {
    /// `None` for a glob that could not compile, whose pairs apply nowhere.
    glob: Option<GlobMatcher>,
    pairs: Pairs,
}

#[derive(Debug, Default)]
struct Ini {
    /// The preamble's pairs, before any section.
    pairs: Pairs,
    sections: Vec<Section>,
}

impl Ini {
    /// Reads `source`, the contents of `file`. Keys and values are lowercase; globs keep their
    /// case.
    fn parse(source: &str, file: &Path) -> Self {
        let mut ini = Ini::default();
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        for line in source.lines().map(str::trim) {
            if line.is_empty() || line.starts_with([';', '#']) {
                continue;
            }
            if let Some(header) = line.strip_prefix('[') {
                // Up to the last `]`, as editorconfig-core does; without one the section matches
                // nothing.
                let Some((section, _)) = header.rsplit_once(']') else {
                    tracing::warn!("Ignoring the section [{header} in {file:?}: It has no `]`");
                    ini.sections.push(Section { glob: None, pairs: Pairs::new() });
                    continue;
                };
                let glob = section_glob(section)
                    .inspect_err(|err| {
                        tracing::warn!(
                            "Ignoring the section [{section}] in {file:?}: {}",
                            with_causes(err)
                        );
                    })
                    .ok();
                ini.sections.push(Section { glob, pairs: Pairs::new() });
            } else if let Some((key, value)) = line.split_once('=') {
                let key = key.trim().to_lowercase().into_boxed_str();
                let value = value.trim().to_lowercase().into_boxed_str();
                match ini.sections.last_mut() {
                    Some(section) => section.pairs.insert(key, value),
                    None => ini.pairs.insert(key, value),
                };
            }
        }
        ini
    }
}

/// The matcher for a section's glob, against a path relative to its file's directory.
fn section_glob(section: &str) -> Result<GlobMatcher, globset::Error> {
    // globset only takes `**` whole between separators.
    let relative = is_glob_relative(section);
    let section = section.strip_prefix('/').unwrap_or(section);
    let mut glob = escape_unclosed_brackets(&section.replace("**.", "**/*."));
    if !relative {
        glob.insert_str(0, "**/");
    }
    let glob = GlobBuilder::new(&glob)
        .literal_separator(true)
        .backslash_escape(true)
        .empty_alternates(true)
        .build()?;
    Ok(glob.compile_matcher())
}

/// Whether a glob has a `/` outside brackets, which makes it relative to its file's directory.
fn is_glob_relative(source: &str) -> bool {
    let mut idx = 0;
    while let Some(open) = source[idx..].find('[').map(|open| idx + open) {
        if source[..open].contains('/') {
            return true;
        }
        let Some(close) = source[open..].find(']') else {
            // An unclosed `[` is literal, so a `/` after it counts.
            return source[open..].contains('/');
        };
        idx = open + close;
    }
    source[idx..].contains('/')
}

/// `glob` with each `[` that no `]` closes escaped, since the spec reads it literally.
fn escape_unclosed_brackets(glob: &str) -> String {
    let mut escaped = String::with_capacity(glob.len());
    for (idx, ch) in glob.char_indices() {
        if ch == '[' && !glob[idx..].contains(']') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(test)]
mod tests;
