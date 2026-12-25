// Copied from kition-sdk crates/kition-kit-host/src/collection.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! One face of a font collection (a `.ttc` or `.otc` file) as a font file of its own: a system
//! collection holds a dozen faces in one file (75 MB of them, where a document uses one of 12 MB),
//! and a kit keeps every byte it is lent for as long as it runs.
//!
//! Nothing is read but the collection's directory: a [`Cut`] says which part of the file each byte
//! of the font is, so the host serves it in the chunks a kit asks for, without holding it.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Caps on what a damaged file can make the host read: the format has far fewer of both.
const MAX_FACES: u32 = 4096;
const MAX_TABLES: u16 = 256;

/// One face of a collection as a font file: its own table directory, then its tables, each a part
/// of the collection's file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    head: Vec<u8>,
    /// Where each table starts in the font, where in the collection, and its length.
    tables: Vec<(u64, u64, u64)>,
    length: u64,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at + 4)?.try_into().ok().map(u32::from_be_bytes)
}

fn read_exact_at(file: &mut File, offset: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

impl Cut {
    /// The face at `index` of the collection at `path`; `None` when the file is no collection, has
    /// no such face, or its directory does not hold together: the host then lends the file whole.
    #[must_use]
    pub fn of(path: &Path, index: u32) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let size = file.metadata().ok()?.len();
        let start = read_exact_at(&mut file, 0, 12)?;
        if !start.starts_with(b"ttcf") || index >= u32_at(&start, 8)?.min(MAX_FACES) {
            return None;
        }
        let offset = u64::from(u32_at(&read_exact_at(&mut file, 12 + u64::from(index) * 4, 4)?, 0)?);
        let mut head = read_exact_at(&mut file, offset, 12)?;
        let count = u16::from_be_bytes([head[4], head[5]]);
        if count == 0 || count > MAX_TABLES {
            return None;
        }
        let mut records = read_exact_at(&mut file, offset + 12, usize::from(count) * 16)?;
        let mut at = 12 + u64::from(count) * 16;
        let mut tables = Vec::with_capacity(usize::from(count));
        for record in records.as_chunks_mut::<16>().0 {
            let (from, length) = (u64::from(u32_at(record, 8)?), u64::from(u32_at(record, 12)?));
            if from + length > size {
                return None;
            }
            record.get_mut(8..12)?.copy_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
            tables.push((at, from, length));
            // Every table starts on a multiple of four bytes; what is between them is zero.
            at = (at + length).next_multiple_of(4);
        }
        head.append(&mut records);
        Some(Self { head, tables, length: at })
    }

    /// The font file's length in bytes.
    #[must_use]
    pub fn length(&self) -> u64 {
        self.length
    }

    /// The font file's bytes from `offset`, at most `length` of them, out of the collection at `path`.
    pub fn read(&self, path: &Path, offset: u64, length: u64) -> std::io::Result<Vec<u8>> {
        let end = offset.saturating_add(length).min(self.length);
        let mut out = vec![0; usize::try_from(end.saturating_sub(offset)).unwrap_or(0)];
        // Copies what [from, from + bytes) and the asked range share.
        let mut fill = |from: u64, bytes: u64, get: &mut dyn FnMut(u64, &mut [u8]) -> std::io::Result<()>| {
            let (first, last) = (from.max(offset), (from + bytes).min(end));
            if first >= last {
                return Ok(());
            }
            let range = usize::try_from(first - offset).unwrap_or(0)..usize::try_from(last - offset).unwrap_or(0);
            get(first - from, out.get_mut(range).unwrap_or_default())
        };
        fill(0, self.head.len() as u64, &mut |skip, into| {
            let skip = usize::try_from(skip).unwrap_or(0);
            into.copy_from_slice(self.head.get(skip..skip + into.len()).unwrap_or_default());
            Ok(())
        })?;
        let mut file = File::open(path)?;
        for (at, from, bytes) in &self.tables {
            fill(*at, *bytes, &mut |skip, into| {
                file.seek(SeekFrom::Start(from + skip))?;
                file.read_exact(into)
            })?;
        }
        Ok(out)
    }
}
