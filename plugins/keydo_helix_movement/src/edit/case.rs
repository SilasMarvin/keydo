//! Pure case-switching transforms on a [`RopeSlice`]

use keydo_core::Tendril;
use ropey::RopeSlice;

/// Which case transformation to apply.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CaseTransform {
    /// Flip lowercase to uppercase and vice versa; non-cased chars unchanged.
    Toggle,
    /// Convert every char to its uppercase form.
    Upper,
    /// Convert every char to its lowercase form.
    Lower,
}

pub fn transform(slice: RopeSlice, kind: CaseTransform) -> Tendril {
    match kind {
        CaseTransform::Toggle => toggle_case(slice),
        CaseTransform::Upper => to_uppercase(slice),
        CaseTransform::Lower => to_lowercase(slice),
    }
}

/// Flip lowercase to uppercase and vice versa; non-cased chars unchanged.
pub fn toggle_case(slice: RopeSlice) -> Tendril {
    let mut out: Tendril = Tendril::new();
    for chunk in slice.chunks() {
        for ch in chunk.chars() {
            if ch.is_lowercase() {
                out.extend(ch.to_uppercase());
            } else if ch.is_uppercase() {
                out.extend(ch.to_lowercase());
            } else {
                out.push(ch);
            }
        }
    }
    out
}

/// Convert every char in the slice to its uppercase form.
pub fn to_uppercase(slice: RopeSlice) -> Tendril {
    let mut out: Tendril = Tendril::new();
    for chunk in slice.chunks() {
        out.push_str(&chunk.to_uppercase());
    }
    out
}

/// Convert every char in the slice to its lowercase form.
pub fn to_lowercase(slice: RopeSlice) -> Tendril {
    let mut out: Tendril = Tendril::new();
    for chunk in slice.chunks() {
        out.push_str(&chunk.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    fn rope(s: &str) -> Rope {
        Rope::from_str(s)
    }

    #[test]
    fn toggle_case_flips_letters_and_passes_through_others() {
        assert_eq!(toggle_case(rope("a").slice(..)), "A");
        assert_eq!(toggle_case(rope("A").slice(..)), "a");
        assert_eq!(toggle_case(rope("Hello, World!").slice(..)), "hELLO, wORLD!");
        assert_eq!(toggle_case(rope("123 _-+=.,").slice(..)), "123 _-+=.,");
    }

    #[test]
    fn toggle_case_expands_unicode_uppercase() {
        // `ß` uppercases to "SS" — Rust's `to_uppercase()` is a 1->2 mapping,
        // and we extend the tendril with every emitted char.
        assert_eq!(toggle_case(rope("ß").slice(..)), "SS");
        assert_eq!(toggle_case(rope("SS").slice(..)), "ss");
    }

    #[test]
    fn toggle_case_empty_slice_is_empty() {
        assert_eq!(toggle_case(rope("").slice(..)), "");
    }

    #[test]
    fn to_uppercase_uppercases_every_letter() {
        assert_eq!(to_uppercase(rope("hello, world!").slice(..)), "HELLO, WORLD!");
        assert_eq!(to_uppercase(rope("123 _-+=.,").slice(..)), "123 _-+=.,");
    }

    #[test]
    fn to_uppercase_expands_unicode_mappings() {
        // `ß` -> "SS"
        assert_eq!(to_uppercase(rope("straße").slice(..)), "STRASSE");
    }

    #[test]
    fn to_uppercase_empty_slice_is_empty() {
        assert_eq!(to_uppercase(rope("").slice(..)), "");
    }

    #[test]
    fn to_lowercase_lowercases_every_letter() {
        assert_eq!(to_lowercase(rope("HELLO, World!").slice(..)), "hello, world!");
        assert_eq!(to_lowercase(rope("123 _-+=.,").slice(..)), "123 _-+=.,");
    }

    #[test]
    fn to_lowercase_empty_slice_is_empty() {
        assert_eq!(to_lowercase(rope("").slice(..)), "");
    }

    #[test]
    fn multi_chunk_rope_applies_transformation_across_chunks() {
        // A rope of many short lines exercises the chunk iteration path
        // (each line is its own chunk in ropey).
        let text: String = (0..50).map(|i| format!("Line {i}\n")).collect();
        let rope = Rope::from_str(&text);
        let slice = rope.slice(..);
        let expected = text.to_uppercase();
        assert_eq!(to_uppercase(slice).as_str(), expected.as_str());
    }
}
