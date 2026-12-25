//! Where Keydo differs from Neovim on purpose, or in corners not worth following it into. The
//! README lists those a user would notice.

use crate::tests::neovim::Outcome;

/// How many recorded cases each known difference explains.
pub(super) const KNOWN: &[(&str, usize)] = &[
    ("a counted join on the last line does nothing", 13),
    ("a counted object that runs out leaves the selection alone", 3),
    ("a line broken in insert mode keeps the whitespace after the cursor", 5),
    ("a pasted block is as wide as its widest line, not as what it was taken from", 2),
    ("a search typed without uppercase ignores case", 1),
    ("an empty last line is the same text as a final newline", 7),
    ("an operator whose counted target runs out leaves the cursor alone", 1),
    ("changing the case of nothing changes nothing", 7),
    ("growing a selected string takes both its quotes, escaped ones inside or not", 1),
    ("indenting leaves lines of only whitespace alone", 37),
    ("repeating a paste over a selection pastes again", 1),
    ("searching back for text at a line's end goes to the nearest match", 1),
    ("the last selection is remembered in characters, without a line's end", 2),
    ("undoing a change that changed nothing", 1),
];

/// Which known difference explains `ours` not being `neovims` after `keys`, which came after
/// `before`.
pub(super) fn known_difference(
    before: &[String],
    keys: &str,
    ours: &Outcome,
    neovims: &Outcome,
) -> Option<&'static str> {
    let keys: Vec<_> = keys.split(' ').collect();
    let without_whitespace =
        |text: &str| text.chars().filter(|ch| !ch.is_whitespace()).collect::<String>();
    let has = |key: &str| keys.contains(&key);
    let pasted_over = |keys: &String| {
        let mut keys = keys.split(' ');
        keys.any(|key| ["v", "V", "Ctrl+v"].contains(&key)) && keys.any(|key| key == "p")
    };
    if has(".") && before.iter().any(pasted_over) {
        return Some("repeating a paste over a selection pastes again");
    }
    let only_cursor = ours.text == neovims.text && ours.register == neovims.register;

    let without_blank_lines = |text: &str| -> Vec<String> {
        text.split('\n').map(|line| if line.trim().is_empty() { "" } else { line }.into()).collect()
    };
    let shifts = has(">") || has("<");
    if shifts && without_blank_lines(&ours.text) == without_blank_lines(&neovims.text) {
        return Some("indenting leaves lines of only whitespace alone");
    }
    let shifts_unevenly = |(ours, neovims): (&str, &str)| {
        let indent = neovims.len() - neovims.trim_start().len();
        ours == neovims || (ours.trim_start() == neovims.trim_start() && indent % 4 != 0)
    };
    if shifts && ours.text.split('\n').zip(neovims.text.split('\n')).all(shifts_unevenly) {
        return Some("indenting goes to a whole number of steps");
    }
    if neovims.text == format!("{}\n", ours.text) {
        return Some("an empty last line is the same text as a final newline");
    }
    let pastes = has("p") || has("P");
    let same_words = without_whitespace(&ours.text) == without_whitespace(&neovims.text);
    let pastes_block = has("Ctrl+v") && ours.text != neovims.text;
    if pastes && same_words && (pastes_block || ours.text.len() < neovims.text.len()) {
        return Some("a pasted block is as wide as its widest line, not as what it was taken from");
    }
    let searches = has("/") || has("?") || has("n") || has("N");
    if searches && neovims.text.chars().any(char::is_uppercase) {
        return Some("a search typed without uppercase ignores case");
    }
    if ours.text == neovims.text && keys.starts_with(&["g", "v"]) {
        return Some("the last selection is remembered in characters, without a line's end");
    }
    if only_cursor && has("v") && has("#") {
        return Some("searching back for text at a line's end goes to the nearest match");
    }
    if only_cursor && has("J") {
        return Some("a counted join on the last line does nothing");
    }
    if only_cursor && has("2") && (has("w") || has("W") || has("e") || has("E")) {
        return Some("an operator whose counted target runs out leaves the cursor alone");
    }
    let selects = has("v") || has("V");
    if only_cursor && has("V") && has("p") {
        return Some("pasting characters over lines leaves the cursor at their start");
    }
    if (selects || has("c")) && has("2") && (has("w") || has("W")) && (has("i") || has("a")) {
        return Some("a counted object that runs out leaves the selection alone");
    }
    if has("Enter")
        && has("i")
        && without_whitespace(&ours.text) == without_whitespace(&neovims.text)
    {
        return Some("a line broken in insert mode keeps the whitespace after the cursor");
    }
    if has("v") && keys.iter().filter(|key| **key == "\"").count() > 1 {
        return Some("growing a selected string takes both its quotes, escaped ones inside or not");
    }
    let changes_case = has("u") || has("U") || has("~");
    let changed = ours.text.chars().zip(neovims.text.chars()).filter(|(a, b)| a != b).count();
    let same_letters = ours.text.to_lowercase() == neovims.text.to_lowercase();
    if changes_case
        && same_letters
        && (changed == 1 || ["|", "^", "0", "#", "h"].into_iter().any(has))
    {
        return Some("changing the case of nothing changes nothing");
    }
    None
}
