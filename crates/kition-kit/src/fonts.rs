// Copied from kition-sdk crates/kition-kit/src/fonts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Fonts a host lends (engine contract E9b): the engine never looks for a font itself. It says
//! which families a document uses ([`crate::KitDocument::font_families`]), is told which families
//! the host can lend ([`crate::KitDocument::set_font_families`], what a font picker offers), and
//! takes the font files the host lent ([`crate::KitDocument::add_fonts`]). A command that needs a
//! font while it runs says so first ([`crate::KitDocument::command_fonts`]). The page's editor and
//! a headless host ask the host the same way with the same lists, so the page and the headless
//! kit lay a document out with the same faces (KHP A26).

/// One family a document uses, and one family the host can lend: the Kit Process Protocol's own
/// types (section 5.1a), so the engine, kition-headless and the host read one shape.
pub use kition_kit_process_protocol::types::{FontFamilyEntry, FontUse};

/// The characters of a document's text whose font is a file of the kit's package that did not come yet
/// ([`crate::KitDocument::interim_text`], engine contract E9c), for the page to draw meanwhile.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterimText {
    /// The font's path among the files of the package (`fonts/inter/Inter-Variable.ttf`).
    pub path: String,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// Each character once, in the order the text has them.
    pub characters: String,
}

/// One font file the host lent, once however many of its faces were lent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFile {
    /// The whole file (TTF, OTF or a TTC collection).
    pub bytes: Vec<u8>,
    /// The faces of a collection to add, by index; every face of the file when empty.
    pub indices: Vec<u32>,
}

/// The files of one `addFonts` call: `bytes` holds them one after another, `lengths[i]` is the
/// length of file `i`, and `faces` lists each file's face indices in turn, each file's list ended
/// by `-1` (`[-1]` alone: every face of that file). A length past the end takes what is left.
#[must_use]
pub fn split_files(bytes: &[u8], lengths: &[u32], faces: &[i32]) -> Vec<FontFile> {
    let mut start = 0usize;
    let mut lists = faces.split(|index| *index < 0);
    let mut files = Vec::with_capacity(lengths.len());
    for length in lengths {
        let end = start.saturating_add(usize::try_from(*length).unwrap_or(usize::MAX)).min(bytes.len());
        let indices = lists.next().unwrap_or_default().iter().filter_map(|index| u32::try_from(*index).ok()).collect();
        files.push(FontFile { bytes: bytes.get(start..end).unwrap_or_default().to_vec(), indices });
        start = end;
    }
    files
}

/// What a host was asked to lend, for the life of a process: each use once, and one the host failed
/// to answer again the next time it is used, [`Asked::TRIES`] times in all. A host that answers that
/// it has no such family did answer: it is not asked again.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    /// Each use asked for, and how often the host failed it.
    uses: std::collections::BTreeMap<FontUse, Failures>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Failures {
    count: u8,
    /// The last ask failed: the next one may ask again.
    open: bool,
}

impl Asked {
    /// How often one use is asked for while the host fails.
    pub const TRIES: u8 = 3;

    /// The uses to ask the host for now, each once, in order: those never asked for, and those it
    /// failed fewer than [`Asked::TRIES`] times. They count as asked from here on.
    pub fn take(&mut self, uses: &[FontUse]) -> Vec<FontUse> {
        let mut wanted = Vec::new();
        for font in uses {
            match self.uses.get_mut(font) {
                None => {
                    self.uses.insert(font.clone(), Failures::default());
                    wanted.push(font.clone());
                }
                Some(failures) if failures.open => {
                    failures.open = false;
                    wanted.push(font.clone());
                }
                Some(_) => {}
            }
        }
        wanted
    }

    /// The host failed to answer for `uses`, or to hand over a file of theirs.
    pub fn failed(&mut self, uses: &[FontUse]) {
        for font in uses {
            if let Some(failures) = self.uses.get_mut(font) {
                failures.count = failures.count.saturating_add(1);
                failures.open = failures.count < Self::TRIES;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_asked_for_once() {
        let mut asked = Asked::default();
        assert_eq!(asked.take(&[FontUse::family("Inter")]), vec![FontUse::family("Inter")]);
        let uses = [
            FontUse::family("SimSun"),
            FontUse::family("Inter"),
            FontUse::family("SimSun"),
            FontUse { weight: Some(700), ..FontUse::family("SimSun") },
        ];
        assert_eq!(asked.take(&uses), vec![FontUse::family("SimSun"), FontUse { weight: Some(700), ..FontUse::family("SimSun") }]);
        assert!(asked.take(&uses).is_empty(), "the host answered: it is not asked again");
    }

    #[test]
    fn a_family_the_host_failed_is_asked_for_again_three_times_in_all() {
        let mut asked = Asked::default();
        let song = [FontUse::family("SimSun")];
        for _ in 0..Asked::TRIES {
            assert_eq!(asked.take(&song), song);
            assert!(asked.take(&song).is_empty(), "asked, and not failed yet");
            asked.failed(&song);
        }
        assert!(asked.take(&song).is_empty(), "a host that keeps failing is left alone");
        asked.failed(&[FontUse::family("Never Asked")]);
        assert_eq!(asked.take(&[FontUse::family("Never Asked")]).len(), 1);
    }

    #[test]
    fn split_files_cuts_the_concatenated_files() {
        let files = split_files(b"abcdefg", &[3, 4], &[-1, 2, 5, -1]);
        assert_eq!(files, vec![FontFile { bytes: b"abc".to_vec(), indices: vec![] }, FontFile { bytes: b"defg".to_vec(), indices: vec![2, 5] }]);
        assert_eq!(split_files(b"ab", &[5], &[]), vec![FontFile { bytes: b"ab".to_vec(), indices: vec![] }]);
    }

    #[test]
    fn a_text_to_draw_reads_as_the_page_takes_it() {
        let text = InterimText { path: "fonts/a/A.ttf".into(), family: "A".into(), weight: 700, italic: false, characters: "\u{4e09}A".into() };
        let json = serde_json::json!([{ "path": "fonts/a/A.ttf", "family": "A", "weight": 700, "italic": false, "characters": "\u{4e09}A" }]);
        assert_eq!(serde_json::to_value([text]).unwrap_or_default(), json);
    }

    #[test]
    fn a_font_use_reads_and_writes_camel_case() {
        let font = FontUse { font_family: "Calibri".into(), weight: Some(700), italic: None };
        let json = serde_json::to_value(&font).unwrap_or_default();
        assert_eq!(json, serde_json::json!({ "fontFamily": "Calibri", "weight": 700 }));
        assert_eq!(serde_json::from_value::<FontUse>(json).ok(), Some(font));
    }
}
