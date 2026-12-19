// Copied from kition-sdk crates/kition-kit/src/fonts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Fonts a host lends (engine contract E9b): the engine never looks for a font itself. It says
//! which families a document uses ([`crate::KitDocument::font_families`]), is told which families
//! the host can lend ([`crate::KitDocument::set_font_families`], what a font picker offers), and
//! takes the font files the host lent ([`crate::KitDocument::add_fonts`]). The page's editor and
//! a headless host ask the host the same way with the same lists, so the page and the headless
//! kit lay a document out with the same faces (KHP A26).

/// One family a document uses, and one family the host can lend: the Kit Process Protocol's own
/// types (section 5.1a), so the engine, kition-headless and the host read one shape.
pub use kition_kit_process_protocol::types::{FontFamilyEntry, FontUse};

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

/// The families of `uses` not in `known`, each once, in order: what a host still has to be asked
/// for after a document opened or a command ran.
#[must_use]
pub fn not_asked(uses: &[FontUse], known: &std::collections::BTreeSet<FontUse>) -> Vec<FontUse> {
    let mut seen = std::collections::BTreeSet::new();
    uses.iter().filter(|font| !known.contains(*font) && seen.insert((*font).clone())).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_asked_skips_known_and_repeated_families() {
        let known = std::collections::BTreeSet::from([FontUse::family("Inter")]);
        let uses = [
            FontUse::family("SimSun"),
            FontUse::family("Inter"),
            FontUse::family("SimSun"),
            FontUse { weight: Some(700), ..FontUse::family("SimSun") },
        ];
        assert_eq!(not_asked(&uses, &known), vec![FontUse::family("SimSun"), FontUse { weight: Some(700), ..FontUse::family("SimSun") }]);
    }

    #[test]
    fn split_files_cuts_the_concatenated_files() {
        let files = split_files(b"abcdefg", &[3, 4], &[-1, 2, 5, -1]);
        assert_eq!(files, vec![FontFile { bytes: b"abc".to_vec(), indices: vec![] }, FontFile { bytes: b"defg".to_vec(), indices: vec![2, 5] }]);
        assert_eq!(split_files(b"ab", &[5], &[]), vec![FontFile { bytes: b"ab".to_vec(), indices: vec![] }]);
    }

    #[test]
    fn a_font_use_reads_and_writes_camel_case() {
        let font = FontUse { font_family: "Calibri".into(), weight: Some(700), italic: None };
        let json = serde_json::to_value(&font).unwrap_or_default();
        assert_eq!(json, serde_json::json!({ "fontFamily": "Calibri", "weight": 700 }));
        assert_eq!(serde_json::from_value::<FontUse>(json).ok(), Some(font));
    }
}
