// Copied from kition-sdk crates/kition-fontbook/src/interim.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A font for the time until one of the kit's package came (engine contract E9c). A page has the fonts of
//! its system at hand and an engine does not, so the page draws the characters a text needs and hands over
//! their outlines ([`crate::Package::interim_text`], [`crate::Package::add_interim`]). They become a font
//! file that a kit reads as it reads any other: its shapes are the system's, its widths and its line height those of
//! the font to come, so that the text hardly moves when that takes its place.
//!
//! What comes from the page is a list of whole numbers. For each glyph: the character, its advance, how many
//! outlines it has, and for each of those how many corners and their x and y. Lengths are in 2048ths of an em
//! ([`EM`]), from the baseline up; an outline runs around its ink one way, and around a hole the other.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::PackagedFont;
use crate::tables::{be, cmap, font, maxp, names, number};

/// The em the page draws in.
pub const EM: i32 = 2048;

/// The characters of one font to come that texts need, in the order they need them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterimText {
    /// The font's file ([`PackagedFont::file`]).
    pub file: &'static str,
    pub family: &'static str,
    /// The weight to draw them in: a variable font is drawn twice, regular and bold.
    pub weight: u16,
    pub italic: bool,
    pub characters: String,
}

/// One font at one weight: what was asked for, and what was drawn.
#[derive(Clone, Debug, Default)]
pub(crate) struct Interim {
    /// The characters texts need that are not drawn yet, in the order they need them.
    pub asked: Vec<char>,
    known: BTreeSet<char>,
    glyphs: Vec<Glyph>,
    pub file: Option<Arc<Vec<u8>>>,
}

#[derive(Clone, Debug)]
struct Glyph {
    character: char,
    advance: i32,
    outlines: Vec<Vec<(i32, i32)>>,
}

impl Interim {
    pub fn need(&mut self, c: char) {
        if self.known.insert(c) {
            self.asked.push(c);
        }
    }

    /// Takes what the page drew and makes the file again, the glyphs of before in their places: a layout made
    /// with those stays right. Answers whether there was anything in it.
    pub fn add(&mut self, of: &PackagedFont, weight: u16, drawn: &[i32]) -> bool {
        let mut rest = drawn;
        let mut added = false;
        while let Some(glyph) = read(&mut rest) {
            if self.glyphs.iter().any(|known| known.character == glyph.character) || !of.covers(glyph.character) {
                continue;
            }
            self.known.insert(glyph.character);
            self.asked.retain(|c| *c != glyph.character);
            self.glyphs.push(glyph);
            added = true;
        }
        if added {
            self.file = Some(Arc::new(file(of, weight, &self.glyphs)));
        }
        added
    }
}

/// Whether a character looks the same alone and in a word, in one colour: not the letters of a script that
/// joins or stacks them, marks set on another character, or pictures.
pub(crate) fn is_drawn_alone(c: char) -> bool {
    !c.is_control()
        && !c.is_whitespace()
        && matches!(u32::from(c),
            0x21..=0x02FF | 0x0370..=0x0482 | 0x048A..=0x058F | 0x10A0..=0x10FF | 0x1E00..=0x200A | 0x2010..=0x2027
            | 0x2030..=0x205E | 0x2070..=0x20CF | 0x2100..=0x2BFF | 0x2E80..=0x3029 | 0x3030..=0x3098 | 0x309B..=0xA4CF
            | 0xAC00..=0xD7A3 | 0xF900..=0xFB06 | 0xFE10..=0xFE19 | 0xFE30..=0xFE6F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// The next whole glyph of what the page drew.
fn read(rest: &mut &[i32]) -> Option<Glyph> {
    let mut at = *rest;
    let mut next = || {
        let (first, after) = at.split_first()?;
        at = after;
        Some(*first)
    };
    let character = char::from_u32(u32::try_from(next()?).ok()?)?;
    let advance = next()?;
    let count = usize::try_from(next()?).ok()?;
    let mut outlines = Vec::new();
    for _ in 0..count {
        let corners = usize::try_from(next()?).ok()?;
        let mut outline = Vec::new();
        for _ in 0..corners {
            outline.push((next()?, next()?));
        }
        // A point or a line has no ink.
        if outline.len() > 2 {
            outlines.push(outline);
        }
    }
    *rest = at;
    Some(Glyph { character, advance, outlines })
}

/// A TrueType file of `glyphs` with the measures of the font `of` at `weight`, and a space.
fn file(of: &PackagedFont, weight: u16, glyphs: &[Glyph]) -> Vec<u8> {
    let em = i32::from(of.units_per_em());
    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), vec![0u32; 2], be(&[number_of(em / 2), 0]));
    let mut characters: Vec<(u32, u32)> = Vec::new();
    let (mut most_points, mut most_outlines) = (0, 0);
    let space = of.covers(' ').then_some(Glyph { character: ' ', advance: EM / 4, outlines: Vec::new() });
    for (glyph, id) in space.iter().chain(glyphs).zip(1u32..) {
        let drawn = glyph.advance.max(1);
        let advance = of.advance(glyph.character, weight).map_or(glyph.advance * em / EM, i32::from);
        // As wide as the font to come has it; a character that would be squeezed or pulled out of shape stands in the middle.
        let fits = advance * 2 > drawn * em / EM && drawn * em / EM * 2 > advance;
        let (wide, from, shift) = if fits { (advance, drawn, 0) } else { (em, EM, (advance - drawn * em / EM) / 2) };
        let place = |(x, y): &(i32, i32)| (rounded(*x, wide, from) + shift, rounded(*y, em, EM));
        let outlines: Vec<Vec<(i32, i32)>> = glyph.outlines.iter().map(|outline| outline.iter().map(place).collect()).collect();
        most_points = most_points.max(outlines.iter().map(Vec::len).sum());
        most_outlines = most_outlines.max(outlines.len());
        hmtx.extend(be(&[number_of(advance), number_of(outlines.iter().flatten().map(|(x, _)| *x).min().unwrap_or(0))]));
        glyf.extend(simple(&outlines));
        loca.push(u32::try_from(glyf.len()).unwrap_or(u32::MAX));
        characters.push((u32::from(glyph.character), id));
    }
    characters.sort_unstable();
    let count = number(loca.len() - 1);
    let bold = weight >= 600;
    let style = match (bold, of.italic) {
        (false, false) => "Regular",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (true, true) => "Bold Italic",
    };
    let post_script: String = format!("{}-{style}", of.family).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let called = [(1, of.family.to_owned()), (2, style.to_owned()), (4, format!("{} {style}", of.family)), (6, post_script)];
    let mut tables = vec![
        (*b"cmap", cmap(&characters)),
        (*b"glyf", glyf),
        // `indexToLocFormat`: long; `macStyle`: bold and italic.
        (*b"head", with(of.head, &[(50, 1), (44, u16::from(bold) | u16::from(of.italic) << 1)])),
        (*b"hhea", with(of.hhea, &[(34, count)])),
        (*b"hmtx", hmtx),
        (*b"loca", loca.into_iter().flat_map(u32::to_be_bytes).collect()),
        (*b"maxp", maxp(count, number(most_points), number(most_outlines))),
        (*b"name", names(called.into_iter().map(|(id, text)| (0x0409, id, text)).collect())),
        (*b"post", [0x0003_0000u32.to_be_bytes().to_vec(), vec![0; 28]].concat()),
    ];
    if !of.os2.is_empty() {
        let kept = of.os2.get(62..64).map_or(0, |bytes| bytes.iter().fold(0, |all, byte| all << 8 | u16::from(*byte))) & !0x0061;
        let selection = kept | u16::from(of.italic) | u16::from(bold) << 5 | u16::from(!bold && !of.italic) << 6;
        tables.insert(0, (*b"OS/2", with(of.os2, &[(4, weight), (62, selection)])));
    }
    font(&tables)
}

/// `value` in units of `from` as one in units of `to`, to the nearest.
fn rounded(value: i32, to: i32, from: i32) -> i32 {
    let scaled = i64::from(value) * i64::from(to);
    let from = i64::from(from.max(1));
    i32::try_from((scaled + from / 2).div_euclid(from)).unwrap_or(0).clamp(-16_000, 16_000)
}

/// A signed length as the sixteen bits a table keeps.
fn number_of(value: i32) -> u16 {
    i16::try_from(value).unwrap_or(0).cast_unsigned()
}

/// `table` with other numbers at some places.
fn with(table: &[u8], numbers: &[(usize, u16)]) -> Vec<u8> {
    let mut out = table.to_vec();
    for (at, number) in numbers {
        if let Some(place) = out.get_mut(*at..*at + 2) {
            place.copy_from_slice(&number.to_be_bytes());
        }
    }
    out
}

/// A simple glyph of straight lines; nothing for one without ink.
fn simple(outlines: &[Vec<(i32, i32)>]) -> Vec<u8> {
    let corners: Vec<(i32, i32)> = outlines.iter().flatten().copied().collect();
    let Some(first) = corners.first() else { return Vec::new() };
    let bounds = corners
        .iter()
        .fold([first.0, first.1, first.0, first.1], |[left, low, right, high], (x, y)| [left.min(*x), low.min(*y), right.max(*x), high.max(*y)]);
    let mut out = be(&[number(outlines.len())]);
    out.extend(be(&bounds.map(number_of)));
    let mut last = 0;
    for outline in outlines {
        last += outline.len();
        out.extend(be(&[number(last - 1)]));
    }
    // No instructions; every corner is on the curve (1), said once for up to 256 of them (8 and how many more).
    out.extend([0, 0]);
    let mut left = corners.len();
    while left > 0 {
        let run = left.min(256);
        out.extend([0x09, u8::try_from(run - 1).unwrap_or(u8::MAX)]);
        left -= run;
    }
    for axis in [|corner: &(i32, i32)| corner.0, |corner: &(i32, i32)| corner.1] {
        let mut before = 0;
        for corner in corners.iter().map(axis) {
            out.extend(number_of(corner - before).to_be_bytes());
            before = corner;
        }
    }
    out.resize(out.len().next_multiple_of(4), 0);
    out
}
