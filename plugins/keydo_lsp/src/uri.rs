//! `file://` URIs, the only form the protocol uses to name a document.

use std::path::PathBuf;

/// The URI for a path. The protocol wants RFC 3986, so anything outside the unreserved set
/// is percent-encoded.
pub fn from_path(path: &std::path::Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(*byte as char),
            b if b.is_ascii_alphanumeric() => uri.push(*b as char),
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

/// The path a `file://` URI names, or `None` for any other scheme — a server can report
/// diagnostics against its own synthetic documents, which no buffer holds.
pub fn to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // `file://host/path` is not something a language server produces; an empty authority is.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);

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
}
