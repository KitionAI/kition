//! The text of a file in the encoding it was saved in. A file the person made with another
//! program may be GBK or UTF-16: the agent reads it as it is, and it stays in its encoding when
//! the agent changes it. A file whose encoding is not certain is no text the agent may write.

use encoding_rs::{DecoderResult, GB18030, GBK, UTF_8};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// UTF-8 after a byte order mark, which spreadsheets need to read a CSV file as UTF-8.
    Utf8Marked,
    Utf16Le,
    Utf16Be,
    Gbk,
    Gb18030,
}

const UTF8_MARK: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_MARK: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_MARK: &[u8] = &[0xFE, 0xFF];

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 | Self::Utf8Marked => "UTF-8",
            Self::Utf16Le | Self::Utf16Be => "UTF-16",
            Self::Gbk => "GBK",
            Self::Gb18030 => "GB 18030",
        }
    }
}

/// The text of a whole file without its byte order mark, and its encoding; `None` when the bytes
/// are no text in an encoding this module writes back unchanged.
pub fn decode(bytes: &[u8]) -> Option<(String, Encoding)> {
    let (text, encoding) = decode_from(bytes, true)?;
    if encoding != Encoding::Gbk {
        return Some((text, encoding));
    }
    [Encoding::Gbk, Encoding::Gb18030]
        .into_iter()
        .find(|encoding| encode(&text, *encoding).is_ok_and(|written| written == bytes))
        .map(|encoding| (text, encoding))
}

/// The text of the first bytes of a file; a character they cut in two is left out.
pub fn decode_start(bytes: &[u8]) -> Option<(String, Encoding)> {
    decode_from(bytes, false)
}

/// The text of `bytes` for reading only: what cannot be read is shown as a replacement character.
pub fn show(bytes: &[u8], whole: bool) -> String {
    decode_from(bytes, whole).map_or_else(
        || String::from_utf8_lossy(bytes).into_owned(),
        |(text, _)| text,
    )
}

/// `text` as the bytes of a file in `encoding`.
pub fn encode(text: &str, encoding: Encoding) -> Result<Vec<u8>, String> {
    let marked = |mark: &[u8], body: Vec<u8>| [mark, body.as_slice()].concat();
    let chinese = |codec: &'static encoding_rs::Encoding| {
        let (bytes, _, lost) = codec.encode(text);
        if !lost {
            return Ok(bytes.into_owned());
        }
        let missing = text
            .chars()
            .find(|c| codec.encode(c.encode_utf8(&mut [0; 4])).2)
            .unwrap_or(char::REPLACEMENT_CHARACTER);
        Err(format!(
            "the file is saved as {}, which has no character \"{missing}\"; use characters it has, or ask the person to save the file as UTF-8 first",
            encoding.name()
        ))
    };
    match encoding {
        Encoding::Utf8 => Ok(text.as_bytes().to_vec()),
        Encoding::Utf8Marked => Ok(marked(UTF8_MARK, text.as_bytes().to_vec())),
        Encoding::Utf16Le => Ok(marked(
            UTF16_LE_MARK,
            text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        )),
        Encoding::Utf16Be => Ok(marked(
            UTF16_BE_MARK,
            text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        )),
        Encoding::Gbk => chinese(GBK),
        Encoding::Gb18030 => chinese(GB18030),
    }
}

fn decode_from(bytes: &[u8], whole: bool) -> Option<(String, Encoding)> {
    if let Some(body) = bytes.strip_prefix(UTF8_MARK) {
        return strict(UTF_8, body, whole).map(|text| (text, Encoding::Utf8Marked));
    }
    for (mark, encoding, unit) in [
        (
            UTF16_LE_MARK,
            Encoding::Utf16Le,
            u16::from_le_bytes as fn([u8; 2]) -> u16,
        ),
        (UTF16_BE_MARK, Encoding::Utf16Be, u16::from_be_bytes),
    ] {
        if let Some(body) = bytes.strip_prefix(mark) {
            return utf16(body, unit, whole).map(|text| (text, encoding));
        }
    }
    // Text holds no NUL; an office file, a picture or a program does.
    if bytes.contains(&0) {
        return None;
    }
    if let Some(text) = strict(UTF_8, bytes, whole) {
        return Some((text, Encoding::Utf8));
    }
    if !reads_as_chinese(bytes) {
        return None;
    }
    strict(GB18030, bytes, whole).map(|text| (text, Encoding::Gbk))
}

/// `bytes` in `codec`, or `None` at the first byte that is not. The end of a part of a file
/// (`whole` is false) may cut a character.
fn strict(codec: &'static encoding_rs::Encoding, bytes: &[u8], whole: bool) -> Option<String> {
    let mut decoder = codec.new_decoder_without_bom_handling();
    let room = decoder.max_utf8_buffer_length_without_replacement(bytes.len())?;
    let mut text = String::with_capacity(room);
    let (result, _) = decoder.decode_to_string_without_replacement(bytes, &mut text, whole);
    matches!(result, DecoderResult::InputEmpty).then_some(text)
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16, whole: bool) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if whole && !rest.is_empty() {
        return None;
    }
    let mut units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
    if !whole
        && units
            .last()
            .is_some_and(|last| (0xD800..0xDC00).contains(last))
    {
        units.pop();
    }
    String::from_utf16(&units).ok()
}

/// Whether nearly all double-byte characters are the common ones of GB 2312. Text of a Western or
/// Japanese code page can also be valid GBK, but its bytes pair up as rare characters.
fn reads_as_chinese(bytes: &[u8]) -> bool {
    let (mut pairs, mut common) = (0_usize, 0_usize);
    let mut index = 0;
    while index + 1 < bytes.len() {
        let (lead, trail) = (bytes[index], bytes[index + 1]);
        if lead < 0x80 {
            index += 1;
            continue;
        }
        pairs += 1;
        common += usize::from((0xA1..=0xF7).contains(&lead) && trail >= 0xA1);
        index += if trail.is_ascii_digit() { 4 } else { 2 };
    }
    pairs > 0 && common * 10 >= pairs * 9
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbk(text: &str) -> Vec<u8> {
        GBK.encode(text).0.into_owned()
    }

    #[test]
    fn a_file_is_written_back_in_the_encoding_it_was_read_in() {
        let text = "\u{7b2c}\u{4e00}\u{884c}\u{ff0c}\u{4f60}\u{597d}\u{3002}\r\nplain\r\n";
        for (bytes, encoding) in [
            (text.as_bytes().to_vec(), Encoding::Utf8),
            ([UTF8_MARK, text.as_bytes()].concat(), Encoding::Utf8Marked),
            (gbk(text), Encoding::Gbk),
            (
                encode(text, Encoding::Utf16Le).unwrap_or_default(),
                Encoding::Utf16Le,
            ),
            (
                encode(text, Encoding::Utf16Be).unwrap_or_default(),
                Encoding::Utf16Be,
            ),
        ] {
            assert_eq!(decode(&bytes), Some((text.to_owned(), encoding)));
            assert_eq!(encode(text, encoding).as_deref(), Ok(bytes.as_slice()));
        }
    }

    #[test]
    fn text_with_characters_only_gb_18030_has_stays_gb_18030() {
        // Four bytes for the rare character among common ones.
        let text = "\u{4f60}\u{597d}\u{4e16}\u{754c}\u{4f60}\u{597d}\u{4e16}\u{754c}\u{4f60}\u{597d}\u{20000}";
        let bytes = GB18030.encode(text).0.into_owned();
        assert_eq!(decode(&bytes), Some((text.to_owned(), Encoding::Gb18030)));
    }

    #[test]
    fn a_character_the_encoding_lacks_is_an_error_not_a_substitute() {
        let error = encode("\u{4f60}\u{597d} \u{1f600}", Encoding::Gbk)
            .err()
            .unwrap_or_default();
        assert!(error.contains("GBK"), "{error}");
        assert!(error.contains('\u{1f600}'), "{error}");
    }

    #[test]
    fn bytes_of_no_certain_encoding_are_no_text() {
        for bytes in [
            // Windows-1252: "café", "déjà vu", typographic quotes.
            b"caf\xe9\r\n".as_slice(),
            b"d\xe9j\xe0 vu, na\xefve r\xe9sum\xe9",
            b"He said \x93yes\x94 today",
            // Shift JIS.
            b"\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd",
            // A ZIP file, as every office document is.
            b"PK\x03\x04\x14\x00\x06\x00",
        ] {
            assert_eq!(decode(bytes), None, "{bytes:?}");
        }
        assert_eq!(show(b"caf\xe9", true), "caf\u{fffd}");
    }

    #[test]
    fn the_start_of_a_file_ends_before_a_cut_character() {
        let text = "\u{4f60}\u{597d}\u{4e16}\u{754c}";
        for (bytes, cut) in [
            (text.as_bytes().to_vec(), 7),
            (gbk(text), 5),
            (encode(text, Encoding::Utf16Le).unwrap_or_default(), 7),
        ] {
            assert_eq!(
                decode_start(&bytes[..cut]).map(|(text, _)| text).as_deref(),
                Some("\u{4f60}\u{597d}")
            );
        }
    }
}
