// Copied from kition-sdk crates/kition-fontbook/src/testing.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Small fonts made in code, for the tests of this crate and of the kits (feature `testing`):
//! every character is a box, so a test needs no font file and no licence.

/// A TrueType font to build. Every glyph is a filled box, 700 units high and 100 narrower than
/// its advance, in an em of 1000.
#[derive(Clone, Debug)]
pub struct TestFont {
    family: String,
    /// Its names in other languages, each with the language's Windows identifier.
    local_names: Vec<(u16, String)>,
    style: String,
    weight: u16,
    italic: bool,
    chars: Vec<char>,
    advance: u16,
    fs_type: u16,
    weights: Option<(u16, u16)>,
    outlines: bool,
}

impl TestFont {
    /// A regular upright face of `family` with the letters `A` to `Z`, `a` to `z`, the digits and
    /// the space.
    #[must_use]
    pub fn new(family: &str) -> Self {
        Self {
            family: family.to_owned(),
            local_names: Vec::new(),
            style: "Regular".to_owned(),
            weight: 400,
            italic: false,
            chars: (' '..='~').filter(|c| c.is_ascii_alphanumeric() || *c == ' ').collect(),
            advance: 600,
            fs_type: 0,
            weights: None,
            outlines: true,
        }
    }

    /// The family's name in Simplified Chinese, beside its English one.
    #[must_use]
    pub fn named(self, name: &str) -> Self {
        self.named_in(0x0804, name)
    }

    /// The family's name in the language Windows numbers `language` (`0x0404` for Traditional
    /// Chinese), beside those it has.
    #[must_use]
    pub fn named_in(mut self, language: u16, name: &str) -> Self {
        self.local_names.push((language, name.to_owned()));
        self
    }

    /// The style's name, its weight and its slant (`"Bold", 700, false`).
    #[must_use]
    pub fn style(mut self, style: &str, weight: u16, italic: bool) -> Self {
        (self.style, self.weight, self.italic) = (style.to_owned(), weight, italic);
        self
    }

    /// Characters it has besides those of [`TestFont::new`].
    #[must_use]
    pub fn chars(mut self, chars: &str) -> Self {
        self.chars.extend(chars.chars());
        self
    }

    /// The advance of every glyph.
    #[must_use]
    pub fn advance(mut self, advance: u16) -> Self {
        self.advance = advance;
        self
    }

    /// The `OS/2` fsType: `0x0002` is a licence that forbids embedding.
    #[must_use]
    pub fn fs_type(mut self, fs_type: u16) -> Self {
        self.fs_type = fs_type;
        self
    }

    /// Makes it a variable font whose weight goes from `lightest` to `heaviest`.
    #[must_use]
    pub fn weights(mut self, lightest: u16, heaviest: u16) -> Self {
        self.weights = Some((lightest, heaviest));
        self
    }

    /// Leaves every glyph without an outline, as a font of bitmaps only.
    #[must_use]
    pub fn without_outlines(mut self) -> Self {
        self.outlines = false;
        self
    }

    /// The font file.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        font(&self.tables())
    }

    /// Its tables, in the order of their tags.
    fn tables(&self) -> Vec<([u8; 4], Vec<u8>)> {
        let mut chars: Vec<u32> = self.chars.iter().map(|c| u32::from(*c)).collect();
        chars.sort_unstable();
        chars.dedup();
        let glyphs = number(chars.len() + 1);
        let glyph = if self.outlines { self.glyph() } else { Vec::new() };
        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
            (*b"OS/2", self.os2(&chars)),
            (*b"cmap", cmap(&chars)),
            (*b"glyf", glyph.repeat(usize::from(glyphs))),
            (*b"head", self.head()),
            (*b"hhea", self.hhea(glyphs)),
            (*b"hmtx", be(&[self.advance, 50]).repeat(usize::from(glyphs))),
            (*b"loca", (0..=u32::from(glyphs)).flat_map(|at| (at * u32::try_from(glyph.len()).unwrap_or(0)).to_be_bytes()).collect()),
            (*b"maxp", maxp(glyphs)),
            (*b"name", self.names()),
            (*b"post", [0x0003_0000u32.to_be_bytes().to_vec(), vec![0; 28]].concat()),
        ];
        if let Some((lightest, heaviest)) = self.weights {
            tables.push((*b"fvar", self.fvar(lightest, heaviest)));
            tables.sort_by_key(|(tag, _)| *tag);
        }
        tables
    }

    /// One box as a simple glyph.
    fn glyph(&self) -> Vec<u8> {
        let right = self.advance.saturating_sub(50);
        // One contour, its box, the last point, no instructions.
        let mut out = be(&[1, 50, 0, right, 700, 3, 0]);
        // Four points on the curve, their coordinates as signed 16-bit steps.
        out.extend([0x01; 4]);
        let width = right.wrapping_sub(50);
        out.extend(be(&[50, 0, width, 0]));
        out.extend(be(&[0, 700, 0, 700u16.wrapping_neg()]));
        out
    }

    fn head(&self) -> Vec<u8> {
        let mut out = be(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 3, 1000]);
        out.extend([0; 16]);
        let style = u16::from(self.weight >= 600) | u16::from(self.italic) << 1;
        out.extend(be(&[0, 0, self.advance, 700, style, 8, 2, 1, 0]));
        out
    }

    fn hhea(&self, glyphs: u16) -> Vec<u8> {
        let mut out = be(&[1, 0, 800, 200u16.wrapping_neg(), 0, self.advance, 50, 50, self.advance.saturating_sub(50), 1, 0, 0]);
        out.extend([0; 10]);
        out.extend(be(&[glyphs]));
        out
    }

    fn os2(&self, chars: &[u32]) -> Vec<u8> {
        let mut out = be(&[4, self.advance, self.weight, 5, self.fs_type]);
        out.extend([0; 52]);
        let selection = if self.italic { 0x0001 } else { 0 } | if self.weight >= 600 { 0x0020 } else { 0 };
        let selection = if selection == 0 { 0x0040 } else { selection };
        let last = |c: Option<&u32>| c.map_or(0, |c| u16::try_from(*c).unwrap_or(u16::MAX));
        out.extend(be(&[selection, last(chars.first()), last(chars.last()), 800, 200u16.wrapping_neg(), 0, 800, 200]));
        out.extend([0; 8]);
        out.extend(be(&[500, 700, 0, 0x20, 1]));
        out
    }

    fn names(&self) -> Vec<u8> {
        let full = format!("{} {}", self.family, self.style);
        let post_script: String = format!("{}-{}", self.family, self.style).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let mut records: Vec<(u16, u16, String)> =
            vec![(0x0409, 1, self.family.clone()), (0x0409, 2, self.style.clone()), (0x0409, 4, full), (0x0409, 6, post_script)];
        records.extend(self.local_names.iter().map(|(language, name)| (*language, 1, name.clone())));
        let mut strings = Vec::new();
        let mut out = be(&[0, number(records.len()), number(6 + records.len() * 12)]);
        for (language, id, text) in records {
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            out.extend(be(&[3, 1, language, id, number(bytes.len()), number(strings.len())]));
            strings.extend(bytes);
        }
        out.extend(strings);
        out
    }

    fn fvar(&self, lightest: u16, heaviest: u16) -> Vec<u8> {
        let mut out = be(&[1, 0, 16, 2, 1, 20, 0, 8]);
        out.extend(b"wght");
        for value in [lightest, self.weight, heaviest] {
            out.extend(be(&[value, 0]));
        }
        out.extend(be(&[0, 2]));
        out
    }
}

/// The font files `fonts` as one collection (`.ttc`), whose fonts share the tables that are the
/// same, as those of a system do.
#[must_use]
pub fn collection(fonts: &[TestFont]) -> Vec<u8> {
    let fonts: Vec<_> = fonts.iter().map(TestFont::tables).collect();
    let directories: usize = fonts.iter().map(|tables| 12 + tables.len() * 16).sum();
    let mut out = [b"ttcf".to_vec(), be(&[1, 0]), long(fonts.len())].concat();
    let mut directory = 12 + fonts.len() * 4;
    let mut at = directory + directories;
    for tables in &fonts {
        out.extend(long(directory));
        directory += 12 + tables.len() * 16;
    }
    let mut kept: Vec<(usize, &Vec<u8>)> = Vec::new();
    for tables in &fonts {
        out.extend(directory_head(tables.len()));
        for (tag, table) in tables {
            let start = kept.iter().find(|(_, known)| *known == table).map(|(start, _)| *start).unwrap_or_else(|| {
                let start = at;
                kept.push((start, table));
                at += table.len().next_multiple_of(4);
                start
            });
            out.extend(record(tag, start, table.len()));
        }
    }
    out.extend(kept.into_iter().flat_map(|(_, table)| padded(table)));
    out
}

/// A font file of `tables`, in the order of their tags.
fn font(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = directory_head(tables.len());
    let mut at = 12 + tables.len() * 16;
    for (tag, table) in tables {
        out.extend(record(tag, at, table.len()));
        at += table.len().next_multiple_of(4);
    }
    out.extend(tables.iter().flat_map(|(_, table)| padded(table)));
    out
}

fn directory_head(tables: usize) -> Vec<u8> {
    [0x0001_0000u32.to_be_bytes().to_vec(), be(&[number(tables), 0, 0, 0])].concat()
}

fn record(tag: &[u8; 4], start: usize, length: usize) -> Vec<u8> {
    [tag.to_vec(), vec![0; 4], long(start), long(length)].concat()
}

/// A table with the zeros up to the next one.
fn padded(table: &[u8]) -> Vec<u8> {
    let mut out = table.to_vec();
    out.resize(table.len().next_multiple_of(4), 0);
    out
}

fn long(n: usize) -> Vec<u8> {
    u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes().to_vec()
}

fn number(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

fn be(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_be_bytes()).collect()
}

fn maxp(glyphs: u16) -> Vec<u8> {
    be(&[1, 0, glyphs, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])
}

/// One group of the characters that follow each other, for each run of them (`cmap` format 12).
fn cmap(chars: &[u32]) -> Vec<u8> {
    let mut groups: Vec<[u32; 3]> = Vec::new();
    for (c, glyph) in chars.iter().zip(1u32..) {
        match groups.last_mut() {
            Some(group) if group[1] + 1 == *c => group[1] = *c,
            _ => groups.push([*c, *c, glyph]),
        }
    }
    let count = u32::try_from(groups.len()).unwrap_or(0);
    let mut out = be(&[0, 1, 3, 10, 0, 12, 12, 0]);
    out.extend([16 + count * 12, 0, count].into_iter().flat_map(u32::to_be_bytes));
    out.extend(groups.into_iter().flatten().flat_map(u32::to_be_bytes));
    out
}
