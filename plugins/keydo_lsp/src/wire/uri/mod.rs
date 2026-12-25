//! `file://` URIs, the only form the protocol uses to name a document.

use std::path::Path;
use std::path::PathBuf;

/// The URI for a path, percent-encoding anything outside the unreserved set.
pub fn from_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for (index, byte) in text.as_bytes().iter().enumerate() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(*byte as char),
            // A drive letter's colon is left alone: servers echo `file:///C:/...` back.
            b':' if index == 1 && starts_with_drive(&text) => uri.push(':'),
            b'\\' => uri.push('/'),
            b if b.is_ascii_alphanumeric() => uri.push(*b as char),
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

fn starts_with_drive(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('/' | '\\') | None)
}

/// The path a `file://` URI names, or `None` for any other scheme.
pub fn to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    // `/C:/src/a.rs` is a Windows path; everywhere else the leading slash is part of it.
    let rest = match rest.strip_prefix('/') {
        Some(without_slash) if starts_with_drive(without_slash) => without_slash,
        _ => rest,
    };

    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(decoded).ok()?))
}

#[cfg(test)]
mod tests;
