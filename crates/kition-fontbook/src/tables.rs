// Copied from kition-sdk crates/kition-fontbook/src/tables.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The tables of a TrueType file, written: for the font a page draws until the kit's came
//! ([`crate::interim`]), and for those of the tests.

/// A font file of `tables`, in the order of their tags.
pub fn font(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = directory_head(tables.len());
    let mut at = 12 + tables.len() * 16;
    for (tag, table) in tables {
        out.extend(record(tag, at, table.len()));
        at += table.len().next_multiple_of(4);
    }
    out.extend(tables.iter().flat_map(|(_, table)| padded(table)));
    out
}

pub fn directory_head(tables: usize) -> Vec<u8> {
    [0x0001_0000u32.to_be_bytes().to_vec(), be(&[number(tables), 0, 0, 0])].concat()
}

pub fn record(tag: &[u8; 4], start: usize, length: usize) -> Vec<u8> {
    [tag.to_vec(), vec![0; 4], long(start), long(length)].concat()
}

/// A table with the zeros up to the next one.
pub fn padded(table: &[u8]) -> Vec<u8> {
    let mut out = table.to_vec();
    out.resize(table.len().next_multiple_of(4), 0);
    out
}

pub fn long(n: usize) -> Vec<u8> {
    u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes().to_vec()
}

pub fn number(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

pub fn be(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_be_bytes()).collect()
}

/// `points` and `contours`: the most a glyph has.
pub fn maxp(glyphs: u16, points: u16, contours: u16) -> Vec<u8> {
    be(&[1, 0, glyphs, points, contours, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])
}

/// The names `(language, id, text)` in the encoding Windows reads.
pub fn names(records: Vec<(u16, u16, String)>) -> Vec<u8> {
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

/// The glyph of each character, in the order of the characters: one group for each run of characters whose
/// glyphs follow each other too (`cmap` format 12).
pub fn cmap(glyphs: &[(u32, u32)]) -> Vec<u8> {
    let mut groups: Vec<[u32; 3]> = Vec::new();
    for (c, glyph) in glyphs {
        match groups.last_mut() {
            Some([first, last, start]) if *last + 1 == *c && *start + (*c - *first) == *glyph => *last = *c,
            _ => groups.push([*c, *c, *glyph]),
        }
    }
    let count = u32::try_from(groups.len()).unwrap_or(0);
    let mut out = be(&[0, 1, 3, 10, 0, 12, 12, 0]);
    out.extend([16 + count * 12, 0, count].into_iter().flat_map(u32::to_be_bytes));
    out.extend(groups.into_iter().flatten().flat_map(u32::to_be_bytes));
    out
}
