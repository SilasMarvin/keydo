//! `file://` URIs, the only form the protocol uses to name a document.

use std::path::PathBuf;

/// The URI for a path. The protocol wants RFC 3986, so anything outside the unreserved set
/// is percent-encoded.
///
/// The path always begins with a `/` after the empty authority. A Windows path starts with a
/// drive letter instead, and without the separator `C:/src/a.rs` would encode to
/// `file://C%3A/src/a.rs`, where everything before the next `/` parses as the *authority*
/// rather than as the path.
pub fn from_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for byte in text.as_bytes() {
        match byte {
            // A drive letter's colon is left alone: servers echo `file:///C:/...` back, and a
            // percent-encoded one would not match what they send.
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(*byte as char),
            b':' if is_drive_colon(&text, byte) => uri.push(':'),
            b'\\' => uri.push('/'),
            b if b.is_ascii_alphanumeric() => uri.push(*b as char),
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

/// Whether `text` begins with a `C:` drive letter.
fn starts_with_drive(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('/') | Some('\\') | None)
}

/// Whether this is the colon of a leading `C:` drive letter rather than one in a file name.
fn is_drive_colon(text: &str, byte: &u8) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return false };
    let Some(second) = chars.next() else { return false };
    // Only the second byte of the whole path can be a drive colon.
    std::ptr::eq(byte, &text.as_bytes()[1]) && first.is_ascii_alphabetic() && second == ':'
}

/// The path a `file://` URI names, or `None` for any other scheme — a server can report
/// diagnostics against its own synthetic documents, which no buffer holds.
pub fn to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // `file://host/path` is not something a language server produces; an empty authority is.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    // `/C:/src/a.rs` is a Windows path wearing the separator that made the URI well-formed.
    // Everywhere else the leading slash is part of the path and stays.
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
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn a_plain_path_is_left_alone() {
        assert_eq!(from_path(Path::new("/home/me/project")), "file:///home/me/project");
    }

    #[test]
    fn a_space_is_encoded() {
        assert_eq!(from_path(Path::new("/my project")), "file:///my%20project");
    }

    #[test]
    fn non_ascii_is_percent_encoded_per_byte() {
        assert_eq!(from_path(Path::new("/café")), "file:///caf%C3%A9");
    }

    #[test]
    fn every_encoding_round_trips() {
        for path in ["/home/me/a.rs", "/my project/b.rs", "/café/ünïcode.rs", "/a+b/c%d.rs"] {
            assert_eq!(to_path(&from_path(Path::new(path))), Some(PathBuf::from(path)));
        }
    }

    #[test]
    fn a_non_file_scheme_has_no_path() {
        assert_eq!(to_path("untitled:Untitled-1"), None);
        assert_eq!(to_path("jdt://contents/rt.jar"), None);
    }

    /// Without the separator the drive letter parses as the URI's authority, not its path.
    #[test]
    fn a_windows_path_keeps_its_drive_letter_in_the_path() {
        let uri = from_path(std::path::Path::new(r"C:\src\a.rs"));

        assert_eq!(uri, "file:///C:/src/a.rs");
        assert!(uri.starts_with("file:///"), "three slashes: the authority is empty");
    }

    /// A colon anywhere else is not a drive letter and still has to be encoded.
    #[test]
    fn a_colon_in_a_file_name_is_still_encoded() {
        let uri = from_path(std::path::Path::new("/tmp/od:d/a.rs"));

        assert_eq!(uri, "file:///tmp/od%3Ad/a.rs");
    }

    #[test]
    fn a_windows_path_survives_the_round_trip() {
        let uri = from_path(std::path::Path::new(r"C:\src\a.rs"));

        assert_eq!(to_path(&uri), Some(PathBuf::from("C:/src/a.rs")));
    }

    /// A posix path that merely looks drive-like keeps its leading slash.
    #[test]
    fn a_posix_path_keeps_its_root() {
        assert_eq!(to_path("file:///tmp/a.rs"), Some(PathBuf::from("/tmp/a.rs")));
        assert_eq!(to_path("file:///c/a.rs"), Some(PathBuf::from("/c/a.rs")));
    }
}
