//! Section names of `.editorconfig` files, matched as the spec's globs.

use regex::Regex;

/// A section's glob, matched against a path relative to its file's directory with `/` between
/// components.
#[derive(Debug)]
pub(super) struct SectionGlob {
    regex: Regex,
    /// The bounds of each `{num1..num2}`, in the order of the regex's capture groups.
    ranges: Vec<(i64, i64)>,
}

impl SectionGlob {
    /// Reads a section name. A glob with a `/` outside brackets is anchored at the file's
    /// directory, the rest match a file in any directory below it. `None` for a glob the regex
    /// engine rejects, like one too large or with a reversed range such as `[z-a]`.
    pub(super) fn new(section: &str) -> Option<Self> {
        let chars: Vec<char> = section.chars().collect();
        let relative = has_separator(&chars);
        let body = chars.strip_prefix(&['/']).unwrap_or(&chars);
        // A leading `**/` matches no directory as well as any.
        let (body, anywhere) = match body.strip_prefix(&['*', '*', '/']) {
            Some(body) => (body, true),
            None => (body, !relative),
        };
        let mut ranges = Vec::new();
        let pattern = translate(body, &mut ranges);
        let prefix = if anywhere { "^(?:.*/)?" } else { "^" };
        let regex = Regex::new(&format!("{prefix}{pattern}$")).ok()?;
        Some(Self { regex, ranges })
    }

    pub(super) fn is_match(&self, path: &str) -> bool {
        let Some(captures) = self.regex.captures(path) else { return false };
        // An alternative that wasn't taken leaves its ranges' groups empty.
        self.ranges.iter().enumerate().all(|(idx, &(low, high))| {
            captures.get(idx + 1).is_none_or(|number| {
                let digits = number.as_str().trim_start_matches(['+', '-']);
                let padded = digits.len() > 1 && digits.starts_with('0');
                !padded
                    && number
                        .as_str()
                        .parse::<i64>()
                        .is_ok_and(|number| (low..=high).contains(&number))
            })
        })
    }
}

/// Whether `glob` has a `/` outside a bracket expression.
fn has_separator(glob: &[char]) -> bool {
    let mut idx = 0;
    while idx < glob.len() {
        match glob[idx] {
            '\\' => idx += 2,
            '/' => return true,
            '[' => idx = bracket_end(glob, idx).map_or(idx + 1, |end| end + 1),
            _ => idx += 1,
        }
    }
    false
}

/// The regex for `glob`, recording each numeric range's bounds in `ranges`.
fn translate(glob: &[char], ranges: &mut Vec<(i64, i64)>) -> String {
    let mut regex = String::new();
    let mut idx = 0;
    while idx < glob.len() {
        match glob[idx] {
            '\\' if idx + 1 < glob.len() => {
                push_literal(&mut regex, glob[idx + 1]);
                idx += 2;
            }
            // `/**/` matches one separator as well as any directories between two.
            '/' if glob[idx + 1..].starts_with(&['*', '*', '/']) => {
                regex.push_str("(?:/|/.*/)");
                idx += 4;
            }
            '*' if glob.get(idx + 1) == Some(&'*') => {
                regex.push_str(".*");
                idx += 2;
            }
            '*' => {
                regex.push_str("[^/]*");
                idx += 1;
            }
            '?' => {
                regex.push_str("[^/]");
                idx += 1;
            }
            '[' => match bracket_end(glob, idx) {
                Some(end) => {
                    push_class(&mut regex, &glob[idx + 1..end]);
                    idx = end + 1;
                }
                None => {
                    push_literal(&mut regex, '[');
                    idx += 1;
                }
            },
            '{' => match brace_end(glob, idx) {
                Some(end) => {
                    push_braces(&mut regex, &glob[idx + 1..end], ranges);
                    idx = end + 1;
                }
                None => {
                    push_literal(&mut regex, '{');
                    idx += 1;
                }
            },
            ch => {
                push_literal(&mut regex, ch);
                idx += 1;
            }
        }
    }
    regex
}

/// Where the bracket expression opened at `open` closes, unless it holds a `/` or never closes;
/// either way the `[` is then a plain character.
fn bracket_end(glob: &[char], open: usize) -> Option<usize> {
    let mut idx = open + 1;
    if glob.get(idx) == Some(&'!') {
        idx += 1;
    }
    let first = idx;
    while idx < glob.len() {
        match glob[idx] {
            '\\' => idx += 2,
            '/' => return None,
            ']' if idx > first => return Some(idx),
            _ => idx += 1,
        }
    }
    None
}

/// Where the brace group opened at `open` closes, counting nested groups.
fn brace_end(glob: &[char], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut idx = open;
    while idx < glob.len() {
        match glob[idx] {
            '\\' => idx += 1,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
        idx += 1;
    }
    None
}

/// A bracket expression's body: a set of characters, negated by a leading `!`.
fn push_class(regex: &mut String, body: &[char]) {
    let (negated, body) = match body.split_first() {
        Some(('!', rest)) => (true, rest),
        _ => (false, body),
    };
    regex.push_str(if negated { "[^" } else { "[" });
    let mut idx = 0;
    while idx < body.len() {
        let ch = match body[idx] {
            '\\' if idx + 1 < body.len() => {
                idx += 1;
                body[idx]
            }
            // A range keeps its dash.
            '-' if idx > 0 && idx + 1 < body.len() => {
                regex.push('-');
                idx += 1;
                continue;
            }
            ch => ch,
        };
        push_literal(regex, ch);
        idx += 1;
    }
    regex.push(']');
}

/// A brace group's body: `num1..num2`, alternatives separated by commas, or, with neither, the
/// literal text in braces.
fn push_braces(regex: &mut String, body: &[char], ranges: &mut Vec<(i64, i64)>) {
    let text: String = body.iter().collect();
    if let Some((low, high)) = numeric_range(&text) {
        ranges.push((low.min(high), low.max(high)));
        regex.push_str("([+-]?[0-9]+)");
        return;
    }
    let alternatives = split_alternatives(body);
    if alternatives.len() == 1 {
        push_literal(regex, '{');
        regex.push_str(&translate(body, ranges));
        push_literal(regex, '}');
        return;
    }
    regex.push_str("(?:");
    for (idx, alternative) in alternatives.into_iter().enumerate() {
        if idx > 0 {
            regex.push('|');
        }
        regex.push_str(&translate(alternative, ranges));
    }
    regex.push(')');
}

/// The bounds of `num1..num2`, each an integer with an optional sign.
fn numeric_range(text: &str) -> Option<(i64, i64)> {
    let (low, high) = text.split_once("..")?;
    let number = |text: &str| {
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        text.parse::<i64>().ok()
    };
    Some((number(low)?, number(high)?))
}

/// `body` split at the commas outside nested braces.
fn split_alternatives(body: &[char]) -> Vec<&[char]> {
    let mut alternatives = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut idx = 0;
    while idx < body.len() {
        match body[idx] {
            '\\' => idx += 1,
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                alternatives.push(&body[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
        idx += 1;
    }
    alternatives.push(&body[start..]);
    alternatives
}

fn push_literal(regex: &mut String, ch: char) {
    let mut buf = [0; 4];
    regex.push_str(&regex::escape(ch.encode_utf8(&mut buf)));
}

#[cfg(test)]
mod tests;
