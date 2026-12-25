//! Pure case-switching transforms on a [`RopeSlice`]

use ropey::RopeSlice;

use crate::Tendril;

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
mod tests;
