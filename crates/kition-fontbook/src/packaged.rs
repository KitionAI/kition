// Copied from kition-sdk crates/kition-fontbook/src/packaged.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The fonts a kit ships as files beside its engine (`resources/fonts/` of its package), known before any of
//! them is read: their names, their styles and the characters they have. An engine picks a face as
//! if it had them all, and asks for the file of the one it picked ([`crate::Fontbook::wanted`]).
//!
//! `cargo run -p kition-fontbook --example catalogue` writes these descriptions
//! ([`describe`]); [`crate::kition_fonts`] holds those of kition-resources.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ttf_parser::{PlatformId, Tag, name_id};

use crate::face::{Traits, text};
use crate::interim::{Interim, InterimText, is_drawn_alone};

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
    /// The tables that say its em and its line height, as the file has them: a font made to stand for it
    /// ([`crate::interim`]) has the same, whichever of them a kit reads.
    pub head: &'static [u8],
    pub hhea: &'static [u8],
    pub os2: &'static [u8],
    /// How wide the characters from the space to `~` are, in its units, at its weight; at 400 and 700 for a
    /// variable font. 0 for one it lacks.
    pub widths: &'static [(u16, &'static [u16])],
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

    /// The units its em has.
    #[must_use]
    pub fn units_per_em(&self) -> u16 {
        let read = self.head.get(18..20).and_then(|bytes| bytes.try_into().ok()).map(u16::from_be_bytes);
        read.filter(|units| *units > 0).unwrap_or(1000)
    }

    /// How wide `c` is at `weight`, in its units, when that is known before its file is there.
    #[must_use]
    pub fn advance(&self, c: char, weight: u16) -> Option<u16> {
        let code = u32::from(c);
        if let Some(at) = code.checked_sub(0x20).filter(|at| *at < 95) {
            let of_weight = self.widths.iter().min_by_key(|(known, _)| known.abs_diff(weight))?.1;
            return of_weight.get(usize::try_from(at).ok()?).copied().filter(|width| *width > 0);
        }
        let full = self.full_width.filter(|_| is_full_width(code))?;
        u16::try_from((u32::from(full) * u32::from(self.units_per_em()) + 500) / 1000).ok()
    }

    /// The weight it is drawn in for text of `weight` until its file came: its own, regular or bold.
    pub(crate) fn interim_weight(&self, weight: u16) -> u16 {
        if self.weights.is_none() { self.weight } else { self.nearest_weight(if weight >= 600 { 700 } else { 400 }) }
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
    /// The fonts drawn until the files came, by their place and weight.
    interim: BTreeMap<(usize, u16), Interim>,
}

impl Package {
    #[must_use]
    pub const fn new(fonts: &'static [&'static PackagedFont]) -> Self {
        Self { fonts, wanted: BTreeSet::new(), settled: BTreeSet::new(), interim: BTreeMap::new() }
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

    /// A text of `weight` needs these characters of the font at `at`: its file, and until that came a
    /// drawing of those it has ([`Package::interim_text`]).
    pub fn want_text(&mut self, at: usize, weight: u16, characters: impl IntoIterator<Item = char>) {
        self.want(at);
        let Some(font) = self.fonts.get(at).filter(|_| !self.settled.contains(&at)) else { return };
        let interim = self.interim.entry((at, font.interim_weight(weight))).or_default();
        for c in characters.into_iter().filter(|c| is_drawn_alone(*c) && font.covers(*c)) {
            interim.need(c);
        }
    }

    /// The characters texts need of the fonts still to come that the page did not draw yet. It draws them,
    /// or a part of them, with the fonts of its system, and hands them over ([`Package::add_interim`]).
    #[must_use]
    pub fn interim_text(&self) -> Vec<InterimText> {
        let asked = self.interim.iter().filter(|(_, interim)| !interim.asked.is_empty());
        let text = |((at, weight), interim): (&(usize, u16), &Interim)| {
            let font = self.fonts.get(*at)?;
            Some(InterimText {
                file: font.file,
                family: font.family,
                weight: *weight,
                italic: font.italic,
                characters: interim.asked.iter().collect(),
            })
        };
        asked.filter_map(text).collect()
    }

    /// Takes what the page drew for `file` at `weight` (as [`crate::interim`] describes). Answers the font's place,
    /// or `None` when there was nothing in it or the file is here already.
    pub fn add_interim(&mut self, file: &str, weight: u16, drawn: &[i32]) -> Option<usize> {
        let (at, font) = self.fonts.iter().enumerate().find(|(_, font)| font.file == file)?;
        if self.settled.contains(&at) {
            return None;
        }
        let weight = font.interim_weight(weight);
        self.interim.entry((at, weight)).or_default().add(font, weight, drawn).then_some(at)
    }

    /// The font file to draw text of `weight` with until the one at `at` came: it has the characters the page
    /// drew so far. A later one has them at the same glyphs.
    #[must_use]
    pub fn interim(&self, at: usize, weight: u16) -> Option<Arc<Vec<u8>>> {
        self.interim.get(&(at, self.fonts.get(at)?.interim_weight(weight)))?.file.clone()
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
        self.interim.retain(|(of, _), _| *of != at);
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
    pub head: Vec<u8>,
    pub hhea: Vec<u8>,
    pub os2: Vec<u8>,
    pub widths: Vec<(u16, Vec<u16>)>,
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
            && (self.head.as_slice(), self.hhea.as_slice(), self.os2.as_slice()) == (font.head, font.hhea, font.os2)
            && self.widths.iter().map(|(weight, widths)| (*weight, widths.as_slice())).eq(font.widths.iter().copied())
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
    let table = |tag: &[u8; 4]| font.raw_face().table(Tag::from_bytes(tag)).map(<[u8]>::to_vec).unwrap_or_default();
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
        head: table(b"head"),
        hhea: table(b"hhea"),
        os2: table(b"OS/2"),
        widths: widths(font, traits.weight, traits.weights),
    })
}

/// The widths of the characters from the space to `~`: at the font's weight, or at 400 and 700 when it is variable.
fn widths(mut font: ttf_parser::Face<'_>, weight: u16, weights: Option<(u16, u16)>) -> Vec<(u16, Vec<u16>)> {
    let mut at = |weight: u16| {
        if weights.is_some() {
            font.set_variation(Tag::from_bytes(b"wght"), f32::from(weight));
        }
        let width = |c: char| font.glyph_index(c).and_then(|glyph| font.glyph_hor_advance(glyph)).unwrap_or(0);
        (weight, (' '..='~').map(width).collect::<Vec<u16>>())
    };
    let mut all = match weights {
        None => vec![at(weight)],
        Some((lightest, heaviest)) => [400, 700].map(|weight: u16| at(weight.clamp(lightest.min(heaviest), heaviest.max(lightest)))).into(),
    };
    all.dedup();
    all.retain(|(_, widths)| widths.iter().any(|width| *width > 0));
    all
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
