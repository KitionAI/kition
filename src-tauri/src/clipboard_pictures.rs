//! The pictures of a text copied in another application, for a paste into a kit.
//!
//! A word processor puts a copied text on the clipboard as HTML whose pictures are the addresses
//! of its own temporary files, which a page cannot read (WebKit leaves the addresses out
//! altogether). The same text's RTF, beside it on the clipboard, holds the pictures themselves:
//! the shell hands the page those. No file the HTML names is read.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

/// A clipboard with more RTF than this is left alone.
#[cfg(any(target_os = "macos", target_os = "windows"))]
const MAX_RTF: usize = 256 * 1024 * 1024;
/// A larger picture is left out (as in `copied_files`).
const MAX_BYTES: usize = 50 * 1024 * 1024;
/// Groups nested deeper than this are no text a word processor copies.
const MAX_DEPTH: usize = 1000;

/// `{ pictures: [{ mime, bytes_base64 } | null] }`: the pictures of the copied text in its order,
/// `null` for one in a format a page does not show (a metafile). Empty when there is no RTF.
pub fn read() -> Value {
    let pictures: Vec<Value> = rtf()
        .map(|rtf| pictures(&rtf))
        .unwrap_or_default()
        .into_iter()
        .map(|picture| {
            picture.map_or(
                Value::Null,
                |Picture { mime, bytes }| json!({ "mime": mime, "bytes_base64": STANDARD.encode(bytes) }),
            )
        })
        .collect();
    json!({ "pictures": pictures })
}

/// The clipboard's RTF.
#[cfg(target_os = "macos")]
fn rtf() -> Option<Vec<u8>> {
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::NSString;

    objc2::rc::autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        // The system's type, and the one Qt applications give theirs.
        ["public.rtf", "com.trolltech.anymime.text--rtf"]
            .iter()
            .find_map(|name| pasteboard.dataForType(&NSString::from_str(name)))
            .filter(|data| data.len() <= MAX_RTF)
            .map(|data| data.to_vec())
    })
}

/// The clipboard's RTF.
#[cfg(target_os = "windows")]
fn rtf() -> Option<Vec<u8>> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    /// Closes the clipboard when dropped.
    struct Opened;
    impl Drop for Opened {
        fn drop(&mut self) {
            // SAFETY: made only after `OpenClipboard` succeeded on this thread.
            let _ = unsafe { CloseClipboard() };
        }
    }

    // SAFETY: the clipboard stays open while its memory is read; the memory is the clipboard's,
    // locked for the copy and read no further than its size.
    unsafe {
        let format = RegisterClipboardFormatW(windows_core::w!("Rich Text Format"));
        if format == 0 {
            return None;
        }
        OpenClipboard(None).ok()?;
        let _opened = Opened;
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(memory);
        if size == 0 || size > MAX_RTF {
            return None;
        }
        let data = GlobalLock(memory);
        if data.is_null() {
            return None;
        }
        let rtf = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(rtf)
    }
}

/// The shell reads no RTF from the clipboard here.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn rtf() -> Option<Vec<u8>> {
    None
}

/// A picture a page can show.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Picture {
    mime: &'static str,
    bytes: Vec<u8>,
}

/// One `{ ... }` of the RTF.
#[derive(Clone, Copy, Default)]
struct Group {
    /// Its pictures are not the text's: a second form of one before it, or a list's bullet.
    skipped: bool,
    /// It is a picture (`\pict`): the digits in it are the picture's, those in its groups are not.
    picture: bool,
}

/// The pictures of `rtf`, in the order of its text, once each: the older form a writer adds
/// behind a picture or a shape (`\nonshppict`, `\shprslt`) and the bullets of picture lists
/// (`\listpicture`) are left out. `None` stands for a picture in a format a page does not show.
pub(crate) fn pictures(rtf: &[u8]) -> Vec<Option<Picture>> {
    let mut found = Vec::new();
    let mut outer: Vec<Group> = Vec::new();
    let mut group = Group::default();
    let mut mime = None;
    let mut bytes = Vec::new();
    // The first of a byte's two digits.
    let mut half: Option<u8> = None;
    let mut at = 0;
    while let Some(&byte) = rtf.get(at) {
        at += 1;
        match byte {
            b'{' => {
                if outer.len() >= MAX_DEPTH {
                    return Vec::new();
                }
                outer.push(group);
                group = Group {
                    picture: false,
                    ..group
                };
            }
            b'}' => {
                if group.picture {
                    let bytes = std::mem::take(&mut bytes);
                    found.push(
                        mime.take()
                            .filter(|_| !bytes.is_empty() && bytes.len() <= MAX_BYTES)
                            .map(|mime| Picture { mime, bytes }),
                    );
                    half = None;
                }
                let Some(before) = outer.pop() else {
                    return found;
                };
                group = before;
            }
            b'\\' => {
                let start = at;
                while rtf.get(at).is_some_and(u8::is_ascii_alphabetic) {
                    at += 1;
                }
                let word = rtf.get(start..at).unwrap_or_default();
                if word.is_empty() {
                    // A control symbol; `\'` has a character's two digits after it.
                    at += if rtf.get(at) == Some(&b'\'') { 3 } else { 1 };
                    continue;
                }
                let start = at;
                if rtf.get(at) == Some(&b'-') {
                    at += 1;
                }
                while rtf.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                let number = rtf
                    .get(start..at)
                    .and_then(|digits| std::str::from_utf8(digits).ok())
                    .and_then(|digits| digits.parse::<usize>().ok());
                if rtf.get(at) == Some(&b' ') {
                    at += 1;
                }
                match word {
                    b"nonshppict" | b"shprslt" | b"listpicture" => group.skipped = true,
                    b"pict" if !group.skipped => {
                        group.picture = true;
                        mime = None;
                        bytes.clear();
                        half = None;
                    }
                    b"pngblip" if group.picture => mime = Some("image/png"),
                    b"jpegblip" if group.picture => mime = Some("image/jpeg"),
                    // The bytes themselves follow, which may look like anything.
                    b"bin" => {
                        let end = at.saturating_add(number.unwrap_or(0)).min(rtf.len());
                        if group.picture {
                            bytes.extend_from_slice(rtf.get(at..end).unwrap_or_default());
                        }
                        at = end;
                    }
                    _ => {}
                }
            }
            _ if group.picture => {
                let Some(digit) = char::from(byte)
                    .to_digit(16)
                    .and_then(|digit| u8::try_from(digit).ok())
                else {
                    continue;
                };
                match half.take() {
                    Some(high) => bytes.push((high << 4) | digit),
                    None => half = Some(digit),
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(bytes: &[u8]) -> Option<Picture> {
        Some(Picture {
            mime: "image/png",
            bytes: bytes.to_vec(),
        })
    }

    #[test]
    fn a_word_processors_picture_comes_once_without_its_older_form() {
        // As a word processor writes it: properties in groups of their own, the picture in lines
        // of digits, then a metafile (or nothing) for older readers.
        let rtf = br"{\rtf1\ansi {\fonttbl{\f0 Arial;}}\pard before {\*\shppict {\pict {\*\picprop \shplid1 {\sp {\sn shapeType}{\sv 75}}{\sp {\sn wzName}{\sv Picture 1}}}\picscalex67 \picw180 \pich119 \pngblip \bliptag-1234 {\*\blipuid 00ff00ff}
89504E47
0d0a1a0a }}{\nonshppict {\pict \picw180 \wmetafile8 \picwgoal3604 0100ff }} after\par }";
        assert_eq!(pictures(rtf), vec![png(b"\x89PNG\r\n\x1a\n")]);
    }

    #[test]
    fn pictures_keep_their_order_and_their_places() {
        let rtf = br"{\rtf1 {\*\listtable{\*\listpicture{\pict\pngblip aa}}}{\pict\jpegblip ffd8}{\pict\wmetafile8 0100}{\shp{\*\shpinst{\sp{\sn pib}{\sv {\pict\pngblip 8950}}}}{\shprslt{\pict\wmetafile8 02}}}}";
        assert_eq!(
            pictures(rtf),
            vec![
                Some(Picture {
                    mime: "image/jpeg",
                    bytes: vec![0xff, 0xd8]
                }),
                None,
                png(&[0x89, 0x50])
            ]
        );
    }

    #[test]
    fn a_picture_in_plain_bytes_is_read_by_its_length() {
        assert_eq!(
            pictures(b"{\\rtf1{\\pict\\pngblip\\bin4 }{\\\x01}{\\pict\\pngblip 01}}"),
            vec![png(b"}{\\\x01"), png(&[1])]
        );
    }

    #[test]
    fn text_escapes_and_a_cut_text_are_read_through() {
        assert_eq!(
            pictures(br"{\rtf1 \'e4\{\\pict 12\} {\pict\pngblip 0102}"),
            vec![png(&[1, 2])]
        );
        assert!(pictures(br"{\rtf1 {\pict\pngblip 0102").is_empty());
        assert!(pictures(br"{\rtf1 {\pict\pngblip\bin99999999999 01").is_empty());
        assert!(pictures(b"plain text}").is_empty());
        assert!(pictures(&b"{".repeat(100_000)).is_empty());
    }

    #[test]
    fn a_picture_without_bytes_keeps_its_place() {
        assert_eq!(
            pictures(br"{\rtf1{\pict\pngblip }{\pict\pngblip 07}}"),
            vec![None, png(&[7])]
        );
    }
}
