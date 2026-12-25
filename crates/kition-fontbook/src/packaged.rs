// Copied from kition-sdk crates/kition-fontbook/src/packaged.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The fonts a kit ships as files beside its engine (`resources/fonts/` of its package), known before any of
//! them is read: their names, their styles and the characters they have. An engine picks a face as
//! if it had them all, and asks for the file of the one it picked ([`crate::Fontbook::wanted`]).
//!
//! `cargo run -p kition-fontbook --example catalogue` writes these descriptions
//! ([`describe`]); [`crate::kition_fonts`] holds those of kition-resources.

use std::collections::BTreeSet;

use ttf_parser::{PlatformId, Tag, name_id};

use crate::face::{Traits, text};

/// One font file of a kit's package: a single face, or a variable one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackagedFont {
    /// Its path among the kit's fonts: the folder of its group and its name (`inter/Inter-Variable.ttf`).
    pub file: &'static str,
    /// The file's length in bytes.
    pub size: u32,
    /// Its family, in English when the font names it so.
    pub family: &'static str,
    /// The family name a document stores for it (name ID 1), which has the style words other than
    /// Regular, Bold and Italic in it ("Source Sans 3 Semibold").
    pub legacy_family: &'static str,
    /// Its style as the font names it ("Regular", "Bold Italic").
    pub style: &'static str,
    /// Every name of its family, in every language, in lower case.
    pub names: &'static [&'static str],
    /// Its weight (400 regular, 700 bold); a variable font's own default.
    pub weight: u16,
    /// The weights a variable font can be set to.
    pub weights: Option<(u16, u16)>,
    /// The styles a variable font names, each with its weight.
    pub instances: &'static [(&'static str, u16)],
    pub italic: bool,
    /// Condensed or expanded.
    pub other_width: bool,
    /// The width nearly all of its characters of Chinese, Japanese and Korean share, in thousandths of
    /// an em; `None` for a font without such.
    pub full_width: Option<u16>,
    /// The characters it has, as ranges from first to last, in order.
    pub characters: &'static [(u32, u32)],
}

impl PackagedFont {
    /// Whether its family has the name `family`, in any language and any case.
    #[must_use]
    pub fn is_named(&self, family: &str) -> bool {
        let family = family.trim().to_lowercase();
        self.names.contains(&family.as_str())
    }

    /// Whether the font has a glyph for `c`.
    #[must_use]
    pub fn covers(&self, c: char) -> bool {
        let c = u32::from(c);
        let after = self.characters.partition_point(|(first, _)| *first <= c);
        after.checked_sub(1).and_then(|at| self.characters.get(at)).is_some_and(|(_, last)| c <= *last)
    }

    /// The room the character `c` takes in a text laid out before the font's file is there, in
    /// thousandths of an em. For Chinese, Japanese and Korean it is the width the file has, so a
    /// document that keeps the measure of a text typed meanwhile keeps the right one; half an em for
    /// a letter of other scripts.
    #[must_use]
    pub fn room_for(&self, c: u32) -> u16 {
        if is_full_width(c) { self.full_width.unwrap_or(1000) } else { 500 }
    }

    /// The weight text of `weight` gets in this font: a variable one goes there.
    pub(crate) fn nearest_weight(&self, weight: u16) -> u16 {
        self.weights.map_or(self.weight, |(lightest, heaviest)| weight.clamp(lightest.min(heaviest), heaviest.max(lightest)))
    }
}

/// Whether `c` is one of the characters that fill a square in East Asian text, and emoji: from the
/// Hangul Jamo on, without the half-width forms.
fn is_full_width(c: u32) -> bool {
    c >= 0x1100 && !(0xFF61..=0xFFDC).contains(&c)
}

/// The fonts of a kit's package and which of their files an engine has: it asks for a file once a
/// text needs it ([`Package::want`]) and says when it came ([`Package::settle`]). A font's place in
/// the list is its place among the faces an engine tries, whichever file comes first.
#[derive(Clone, Debug, Default)]
pub struct Package {
    fonts: &'static [&'static PackagedFont],
    wanted: BTreeSet<usize>,
    settled: BTreeSet<usize>,
}

impl Package {
    #[must_use]
    pub const fn new(fonts: &'static [&'static PackagedFont]) -> Self {
        Self { fonts, wanted: BTreeSet::new(), settled: BTreeSet::new() }
    }

    /// The fonts, in order, each with its place and whether its file is still to come.
    pub fn fonts(&self) -> impl Iterator<Item = (usize, &'static PackagedFont, bool)> + '_ {
        self.fonts.iter().enumerate().map(|(at, font)| (at, *font, !self.settled.contains(&at)))
    }

    /// A text needs the font at `at`, whose file is still to come.
    pub fn want(&mut self, at: usize) {
        if at < self.fonts.len() && !self.settled.contains(&at) {
            self.wanted.insert(at);
        }
    }

    /// The files wanted that have not come, in order.
    #[must_use]
    pub fn wanted(&self) -> Vec<&'static str> {
        self.wanted.iter().filter_map(|at| self.fonts.get(*at)).map(|font| font.file).collect()
    }

    /// Nothing is wanted any more: the faces changed (a host lent some), so what texts need is
    /// found out again.
    pub fn forget_wanted(&mut self) {
        self.wanted.clear();
    }

    /// `file` came, or could not be read: it is not asked for again. Answers its place, or `None`
    /// for a file that is not in the package or was settled before.
    pub fn settle(&mut self, file: &str) -> Option<usize> {
        let at = self.fonts.iter().position(|font| font.file == file)?;
        self.wanted.remove(&at);
        self.settled.insert(at).then_some(at)
    }
}

/// What a font file says of itself: a [`PackagedFont`] read out of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub file: String,
    pub size: u32,
    pub family: String,
    pub legacy_family: String,
    pub style: String,
    pub names: Vec<String>,
    pub weight: u16,
    pub weights: Option<(u16, u16)>,
    pub instances: Vec<(String, u16)>,
    pub italic: bool,
    pub other_width: bool,
    pub full_width: Option<u16>,
    pub characters: Vec<(u32, u32)>,
}

impl PartialEq<PackagedFont> for Description {
    fn eq(&self, font: &PackagedFont) -> bool {
        self.file == font.file
            && self.size == font.size
            && (self.family.as_str(), self.legacy_family.as_str(), self.style.as_str()) == (font.family, font.legacy_family, font.style)
            && self.names == font.names
            && (self.weight, self.weights, self.italic, self.other_width, self.full_width)
                == (font.weight, font.weights, font.italic, font.other_width, font.full_width)
            && self.instances.iter().map(|(style, weight)| (style.as_str(), *weight)).eq(font.instances.iter().copied())
            && self.characters == font.characters
    }
}

/// Describes the font file whose path among a kit's fonts is `file`; `None` when `data` is no font with a family name and outlines,
/// or a collection (a kit's package holds single fonts).
#[must_use]
pub fn describe(file: &str, data: &[u8]) -> Option<Description> {
    if data.starts_with(b"ttcf") {
        return None;
    }
    let font = ttf_parser::Face::parse(data, 0).ok()?;
    let traits = Traits::of(&font)?;
    let legacy = font.names().into_iter().filter(|name| name.name_id == name_id::FAMILY && name.platform_id == PlatformId::Windows);
    let legacy_family = legacy.filter(|name| name.language_id == 0x0409).find_map(|name| text(&name)).unwrap_or_else(|| traits.family.clone());
    Some(Description {
        file: file.to_owned(),
        size: u32::try_from(data.len()).ok()?,
        legacy_family,
        instances: instances(&font),
        characters: characters(&font),
        family: traits.family,
        style: traits.style,
        names: traits.names,
        weight: traits.weight,
        weights: traits.weights,
        italic: traits.italic,
        other_width: traits.other_width,
        full_width: full_width(&font),
    })
}

/// The characters a font has a glyph for, as ranges.
fn characters(font: &ttf_parser::Face<'_>) -> Vec<(u32, u32)> {
    let mut all: Vec<u32> = Vec::new();
    for table in font.tables().cmap.into_iter().flat_map(|cmap| cmap.subtables).filter(|table| table.is_unicode()) {
        table.codepoints(|c| all.push(c));
    }
    all.sort_unstable();
    all.dedup();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for c in all.into_iter().filter(|c| char::from_u32(*c).and_then(|c| font.glyph_index(c)).is_some_and(|glyph| glyph.0 != 0)) {
        match ranges.last_mut() {
            Some((_, last)) if *last + 1 == c => *last = c,
            _ => ranges.push((c, c)),
        }
    }
    ranges
}

/// The width nine of ten full-width characters of a font for Chinese, Japanese or Korean have, in
/// thousandths of an em; `None` when it has none of their usual characters, or no such width.
fn full_width(font: &ttf_parser::Face<'_>) -> Option<u16> {
    ['\u{4e00}', '\u{3042}', '\u{ac00}'].into_iter().find_map(|c| font.glyph_index(c))?;
    let of_font = characters(font).into_iter().flat_map(|(first, last)| first..=last);
    let full = of_font.filter(|c| is_full_width(*c)).filter_map(char::from_u32);
    let mut widths: Vec<u16> = full.filter_map(|c| font.glyph_hor_advance(font.glyph_index(c)?)).collect();
    widths.sort_unstable();
    let width = widths.chunk_by(|a, b| a == b).filter(|same| same.len() * 10 >= widths.len() * 9).find_map(|same| same.first())?;
    let em = u32::from(font.units_per_em());
    u16::try_from((u32::from(*width) * 1000 + em / 2) / em).ok()
}

/// The styles a variable font names (its `fvar` instances), each once, with its weight.
fn instances(font: &ttf_parser::Face<'_>) -> Vec<(String, u16)> {
    let Some(table) = font.raw_face().table(Tag::from_bytes(b"fvar")) else { return Vec::new() };
    let number = |at: usize| table.get(at..at + 2).and_then(|bytes| bytes.try_into().ok()).map(u16::from_be_bytes).map(usize::from);
    let read = || -> Option<Vec<(String, u16)>> {
        let (axes, axis_count, axis_size, count, size) = (number(4)?, number(8)?, number(10)?, number(12)?, number(14)?);
        let weight = (0..axis_count).position(|axis| table.get(axes + axis * axis_size..).is_some_and(|axis| axis.starts_with(b"wght")))?;
        let mut styles: Vec<(String, u16)> = Vec::new();
        for instance in 0..count {
            let at = axes + axis_count * axis_size + instance * size;
            let id = u16::try_from(number(at)?).ok()?;
            // A coordinate is a 16.16 number: its whole part is the weight.
            let weight = u16::try_from(number(at + 4 + weight * 4)?).ok()?;
            let style = font.names().into_iter().filter(|name| name.name_id == id).find_map(|name| text(&name));
            if let Some(style) = style.filter(|style| !styles.iter().any(|(known, _)| known.eq_ignore_ascii_case(style))) {
                styles.push((style, weight));
            }
        }
        Some(styles)
    };
    read().unwrap_or_default()
}
