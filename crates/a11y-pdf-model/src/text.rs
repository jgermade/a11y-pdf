//! Decoding of PDF text strings (ISO 32000-1, 7.9.2.2; ISO 32000-2 adds UTF-8).

/// PDFDocEncoding code points that differ from ISO Latin-1 (ISO 32000-1, Annex D.2).
fn pdf_doc_char(b: u8) -> Option<char> {
    let c = match b {
        0x18 => '\u{02D8}',
        0x19 => '\u{02C7}',
        0x1A => '\u{02C6}',
        0x1B => '\u{02D9}',
        0x1C => '\u{02DD}',
        0x1D => '\u{02DB}',
        0x1E => '\u{02DA}',
        0x1F => '\u{02DC}',
        0x7F | 0x9F | 0xAD => return None,
        0x80 => '\u{2022}',
        0x81 => '\u{2020}',
        0x82 => '\u{2021}',
        0x83 => '\u{2026}',
        0x84 => '\u{2014}',
        0x85 => '\u{2013}',
        0x86 => '\u{0192}',
        0x87 => '\u{2044}',
        0x88 => '\u{2039}',
        0x89 => '\u{203A}',
        0x8A => '\u{2212}',
        0x8B => '\u{2030}',
        0x8C => '\u{201E}',
        0x8D => '\u{201C}',
        0x8E => '\u{201D}',
        0x8F => '\u{2018}',
        0x90 => '\u{2019}',
        0x91 => '\u{201A}',
        0x92 => '\u{2122}',
        0x93 => '\u{FB01}',
        0x94 => '\u{FB02}',
        0x95 => '\u{0141}',
        0x96 => '\u{0152}',
        0x97 => '\u{0160}',
        0x98 => '\u{0178}',
        0x99 => '\u{017D}',
        0x9A => '\u{0131}',
        0x9B => '\u{0142}',
        0x9C => '\u{0153}',
        0x9D => '\u{0161}',
        0x9E => '\u{017E}',
        0xA0 => '\u{20AC}',
        _ => char::from(b),
    };
    Some(c)
}

/// Decodes a PDF text string: UTF-16BE with BOM, UTF-8 with BOM, or PDFDocEncoding.
/// Language escape sequences (`ESC lang ESC`) in UTF-16 strings are removed; undefined
/// bytes become U+FFFD.
pub fn decode_text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))
            .collect();
        let decoded: String = char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        return strip_language_escapes(&decoded);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    bytes
        .iter()
        .map(|&b| pdf_doc_char(b).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Whether a text string declares its language with an escape sequence (only possible in
/// UTF-16BE strings: `U+001B lang U+001B`).
pub fn has_language_escape(bytes: &[u8]) -> bool {
    bytes
        .strip_prefix(&[0xFE, 0xFF])
        .is_some_and(|rest| rest.chunks(2).filter(|c| c == &[0x00, 0x1B]).count() >= 2)
}

fn strip_language_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_escape = false;
    for c in s.chars() {
        if c == '\u{1B}' {
            in_escape = !in_escape;
        } else if !in_escape {
            out.push(c);
        }
    }
    out
}

/// Whether a string has characters of the private use areas of Unicode.
pub fn has_private_use(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_all_encodings() {
        assert_eq!(decode_text_string(b"Hello"), "Hello");
        assert_eq!(decode_text_string(b"caf\xE9 \x80 \x93"), "café • ﬁ");
        assert_eq!(
            decode_text_string(&[0xFE, 0xFF, 0x00, 0x48, 0x00, 0xED, 0xD8, 0x3D, 0xDE, 0x00]),
            "Hí😀"
        );
        assert_eq!(decode_text_string(b"\xEF\xBB\xBFni\xC3\xB1o"), "niño");
    }

    #[test]
    fn strips_language_escapes_and_survives_odd_lengths() {
        // ESC "en" ESC "Hi"
        let s = [
            0xFE, 0xFF, 0x00, 0x1B, 0x00, b'e', 0x00, b'n', 0x00, 0x1B, 0x00, b'H', 0x00, b'i',
        ];
        assert_eq!(decode_text_string(&s), "Hi");
        assert_eq!(decode_text_string(&[0xFE, 0xFF, 0x00]), "\u{0}");
        assert_eq!(decode_text_string(b"\x7F"), "\u{FFFD}");
    }
}
