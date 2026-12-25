use super::*;

#[test]
fn utf16_preserves_endianness_non_bmp_characters_and_optional_bom() {
    let text = Rope::from_str("界🦀");
    for (encoding, bom, expected) in [
        (encoding::UTF_16LE, true, &b"\xff\xfe\x4c\x75\x3e\xd8\x80\xdd"[..]),
        (encoding::UTF_16BE, false, &b"\x75\x4c\xd8\x3e\xdd\x80"[..]),
    ] {
        let mut bytes = Vec::new();
        write_text(&mut bytes, encoding, bom, &text).unwrap();
        assert_eq!(bytes, expected);
    }
}
