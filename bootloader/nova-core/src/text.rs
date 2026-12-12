use alloc::string::String;

/// Decodes a text file as saved by common editors: UTF-16 LE or BE with a
/// byte order mark (Notepad's "Unicode"), or UTF-8 with or without a BOM.
/// The BOM is not part of the result. `None` if the bytes are none of these.
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => decode_utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => decode_utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => core::str::from_utf8(rest).ok().map(String::from),
        _ => core::str::from_utf8(bytes).ok().map(String::from),
    }
}

fn decode_utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units = pairs.iter().map(|pair| unit(*pair));
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn utf16(s: &str, bom: [u8; 2], to_bytes: fn(u16) -> [u8; 2]) -> Vec<u8> {
        let mut out = bom.to_vec();
        for unit in s.encode_utf16() {
            out.extend_from_slice(&to_bytes(unit));
        }
        out
    }

    const SAMPLE: &str = "timeout = 3\r\n[entry]\r\ntitle = Café ✓ 🐧\r\n";

    #[test]
    fn plain_utf8() {
        assert_eq!(decode_text(SAMPLE.as_bytes()).as_deref(), Some(SAMPLE));
    }

    #[test]
    fn utf8_with_bom() {
        let mut bytes = alloc::vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(SAMPLE.as_bytes());
        assert_eq!(decode_text(&bytes).as_deref(), Some(SAMPLE));
    }

    #[test]
    fn utf16_le_with_bom() {
        let bytes = utf16(SAMPLE, [0xFF, 0xFE], u16::to_le_bytes);
        assert_eq!(decode_text(&bytes).as_deref(), Some(SAMPLE));
    }

    #[test]
    fn utf16_be_with_bom() {
        let bytes = utf16(SAMPLE, [0xFE, 0xFF], u16::to_be_bytes);
        assert_eq!(decode_text(&bytes).as_deref(), Some(SAMPLE));
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(decode_text(b"").as_deref(), Some(""));
        assert_eq!(decode_text(&[0xEF, 0xBB, 0xBF]).as_deref(), Some(""));
        assert_eq!(decode_text(&[0xFF, 0xFE]).as_deref(), Some(""));
    }

    #[test]
    fn invalid_utf8_is_none() {
        assert_eq!(decode_text(b"timeout = 3\n\xC3\x28 bad\n"), None);
        // Latin-1 "é" saved by an old editor.
        assert_eq!(decode_text(b"title = Caf\xE9\n"), None);
    }

    #[test]
    fn broken_utf16_is_none() {
        // Odd number of bytes after the BOM.
        assert_eq!(decode_text(&[0xFF, 0xFE, b'a', 0x00, b'b']), None);
        // Lone high surrogate.
        assert_eq!(decode_text(&[0xFF, 0xFE, 0x3D, 0xD8, b'a', 0x00]), None);
    }
}
