//! What [EditorConfig](https://editorconfig.org) files say about a path, following the
//! [spec](https://spec.editorconfig.org/) at version 0.17.2.
//!
//! Derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/editor_config.rs>

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use encoding_rs::Encoding;
use globset::GlobBuilder;
use globset::GlobMatcher;

use crate::indent::IndentKind;
use crate::indent::IndentLayer;
use crate::indent::IndentWidth;
use crate::indent::TabWidth;
use crate::line_ending::LineEnding;

/// The properties keydo reads from the `.editorconfig` files that apply to a path; `None` where
/// none of them says.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditorConfigProperties {
    pub(crate) indent: IndentLayer,
    pub(crate) line_ending: Option<LineEnding>,
    pub(crate) encoding: Option<&'static Encoding>,
}

impl EditorConfigProperties {
    /// Reads every `.editorconfig` from `path`'s directory up to one with `root = true`. A file
    /// that cannot be read or has a bad glob is skipped.
    pub(crate) fn find(path: &Path) -> Self {
        let Ok(path) = std::path::absolute(path) else { return Self::default() };
        let mut configs = Vec::new();
        for dir in path.ancestors().skip(1) {
            let file = dir.join(".editorconfig");
            let Ok(contents) = fs::read_to_string(&file) else { continue };
            let ini = match contents.parse::<Ini>() {
                Ok(ini) => ini,
                Err(err) => {
                    tracing::warn!("ignoring {file:?} because a glob failed to compile: {err}");
                    continue;
                }
            };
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
                if section.glob.is_match(relative) {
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
            Some("tab") => tab_width.map(TabWidth::as_indent_width),
            _ => columns("indent_size").and_then(IndentWidth::new),
        };
        let kind = pairs.get("indent_style").and_then(|value| match value.as_ref() {
            "tab" => Some(IndentKind::Tabs),
            "space" => Some(IndentKind::Spaces),
            _ => None,
        });
        let indent = IndentLayer {
            kind,
            indent_width,
            // The spec defaults `tab_width` to a numeric `indent_size`.
            tab_width: tab_width
                .or(indent_width.filter(|_| size != Some("tab")).map(IndentWidth::as_tab_width)),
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

        Self { indent, line_ending, encoding }
    }
}

type Pairs = HashMap<Box<str>, Box<str>>;

#[derive(Debug)]
struct Section {
    glob: GlobMatcher,
    pairs: Pairs,
}

#[derive(Debug, Default)]
struct Ini {
    /// The preamble's pairs, before any section.
    pairs: Pairs,
    sections: Vec<Section>,
}

impl FromStr for Ini {
    type Err = globset::Error;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        let mut ini = Ini::default();
        for line in source.lines().map(str::trim) {
            if line.is_empty() || line.starts_with([';', '#']) {
                continue;
            }
            if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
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
                ini.sections.push(Section { glob: glob.compile_matcher(), pairs: Pairs::new() });
            } else if let Some((key, value)) = line.split_once('=') {
                let key = key.trim().to_lowercase().into_boxed_str();
                let value = value.trim().to_lowercase().into_boxed_str();
                match ini.sections.last_mut() {
                    Some(section) => section.pairs.insert(key, value),
                    None => ini.pairs.insert(key, value),
                };
            }
        }
        Ok(ini)
    }
}

/// Whether a glob has a `/` outside brackets, which makes it relative to its file's directory.
fn is_glob_relative(source: &str) -> bool {
    let mut idx = 0;
    while let Some(open) = source[idx..].find('[').map(|open| idx + open) {
        if source[..open].contains('/') {
            return true;
        }
        idx = source[open..].find(']').map_or(source.len(), |close| open + close);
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
