use std::io;
use std::io::BufWriter;
use std::io::Write;

use encoding_rs as encoding;
use encoding_rs::EncoderResult;
use encoding_rs::Encoding;
use ropey::Rope;

pub(super) fn write_text(
    file: impl Write,
    encoding: &'static Encoding,
    has_bom: bool,
    text: &Rope,
) -> io::Result<()> {
    let mut writer = BufWriter::new(file);
    if encoding == encoding::UTF_8 {
        if has_bom {
            writer.write_all(b"\xef\xbb\xbf")?;
        }
        for chunk in text.chunks() {
            writer.write_all(chunk.as_bytes())?;
        }
    } else if encoding == encoding::UTF_16LE || encoding == encoding::UTF_16BE {
        // encoding_rs maps both UTF-16 encoders to UTF-8.
        let bytes =
            if encoding == encoding::UTF_16LE { u16::to_le_bytes } else { u16::to_be_bytes };
        if has_bom {
            writer.write_all(&bytes(0xfeff))?;
        }
        for unit in text.chunks().flat_map(str::encode_utf16) {
            writer.write_all(&bytes(unit))?;
        }
    } else {
        let mut encoder = encoding.new_encoder();
        let mut buf = [0; 8192];
        let mut chunks = text.chunks().peekable();
        while let Some(mut chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            loop {
                let (result, read, written) =
                    encoder.encode_from_utf8_without_replacement(chunk, &mut buf, last);
                writer.write_all(&buf[..written])?;
                match result {
                    EncoderResult::InputEmpty => break,
                    EncoderResult::OutputFull => chunk = &chunk[read..],
                    EncoderResult::Unmappable(ch) => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("{ch:?} cannot be written in {}", encoding.name()),
                        ));
                    }
                }
            }
        }
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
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
}
