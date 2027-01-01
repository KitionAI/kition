// Copied from kition-sdk crates/kition-document-store/src/entry.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! One document's stored KDM state (manifest format 3, the format Kition Desktop's store writes):
//!
//! ```text
//! <fileId>/meta.json        the manifest: the writer's meta, the state's hash, its version, its blobs,
//!                           and the bound file's content hash and size (`recognize`)
//! <fileId>/state.bin        the last written snapshot, opaque bytes, replaced whole
//! <fileId>/comments.json    the comments part (`kition-comments/1`), written with the state
//! <fileId>/blobs/<sha256>   the KDM state's blobs (see `blobs`)
//! ```
//!
//! A write replaces the state and the comments part together, as one commit (document-data
//! standard section 5): the new comments are first staged in `comments.json.next`, the manifest
//! names the new state and comments as `pending`, then `state.bin` is renamed into place, then the
//! staged comments, then the manifest names them. A read takes the state the manifest names
//! (current or pending) with the comments of that same write, from `comments.json` or, when the
//! write stopped between the two renames, from `comments.json.next`. So a crash at any point
//! leaves a state and comments that read as one of the written versions, never new comments with
//! an old state. The store never reads the snapshot's bytes: they are the kit's (Kit UI protocol
//! section 7), and `version` is the opaque version the writer says they hold. The comments part is
//! public JSON: a write checks it (`kition_kdm::comments_part::parse`) and refuses one that does not
//! read.
//!
//! A write first finishes the one before it (`settle`): one that stopped after renaming its state
//! becomes the current write, its staged comments renamed into place, so a second interrupted
//! write never stages over, or names as pending, the only record of the state on disk.
//!
//! The store never deletes what it cannot read. A folder whose manifest is of another format (an
//! older layout, or a newer Kition's) reads as no entry and is left in place. A save over it first
//! sets that folder's data aside, whole, in `<fileId>.format-<n>/` beside it (`set_aside`: never
//! deleted, logged; the drafts stay with the document), so the document keeps saving its state,
//! comments and history, as Kition Desktop's store does; `write` itself still refuses one
//! (`ENTRY_OTHER_FORMAT`). A manifest that does not read, a state the manifest does not
//! name, comments it does not name, or a missing blob is `STORE_DAMAGED`, for reads and writes alike, so the caller tells the
//! person (document-data standard D18) instead of opening the document as if it had no state.
//! Deleting the entry (`DocumentStore::delete_entry`, the person's choice) is the way out.
//!
//! The comments part reads without the state (standard D5, `read_comments_part`): the comments the
//! manifest names, whatever `state.bin` holds; with no manifest that reads, a `comments.json` that
//! reads as a comments part. A save into a folder with no manifest but a state or comments (a first
//! write that stopped before naming them, a manifest deleted) sets them aside in
//! `<fileId>.unlisted/` beside it first (`set_aside`), so a new entry is never written over them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::blobs::{self, BlobRecord};
use crate::recognize::{BoundFile, bound_file};
use crate::safety::{assert_safe, invalid, read_confined, write_atomically};
use crate::{Committed, Conflict, Data, ENTRY_OTHER_FORMAT, check_meta, damaged, sha256_hex};

pub(crate) const META_FILE: &str = "meta.json";
pub(crate) const STATE_FILE: &str = "state.bin";
pub(crate) const COMMENTS_FILE: &str = "comments.json";
/// The comments of a write in flight, renamed to `comments.json` after the state.
pub(crate) const COMMENTS_NEXT: &str = "comments.json.next";
/// The manifest's format.
pub const FORMAT: u64 = 3;

/// A file the manifest names: its hash and size.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileRecord {
    pub sha256: String,
    pub size: u64,
}

impl FileRecord {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        Self { sha256: sha256_hex(bytes), size: bytes.len() as u64 }
    }

    fn matches(&self, bytes: &[u8]) -> bool {
        self.size == bytes.len() as u64 && self.sha256 == sha256_hex(bytes)
    }
}

/// The commit generation of a document's data: what is stored now, as one value that changes on
/// every commit of the entry (its state, its comments part, or both, by any writer), so a writer
/// that names the generation it read is refused when anything was committed since
/// ([`DocumentStore::write_entry`], [`DocumentStore::write_comments`]). Opaque to callers: it is
/// compared for equality and carried as text ([`Display`](std::fmt::Display),
/// [`FromStr`](std::str::FromStr)). [`Generation::NONE`] is "nothing committed" (no entry, or a
/// manifest written before the store kept generations). A new commit's generation is greater than
/// every one the file id had before, deleted entries included: the last one given is kept beside the
/// entry's folder (`<folder>.generation`, which deleting the entry leaves), and the next is taken
/// from it under the entry's critical section ([`allocate`]). It is also at least the time of day
/// in milliseconds, so a store whose mark was lost still does not go back. When no greater value
/// is left the write is refused ([`crate::GENERATIONS_EXHAUSTED`]).
///
/// [`DocumentStore::write_entry`]: crate::DocumentStore::write_entry
/// [`DocumentStore::write_comments`]: crate::DocumentStore::write_comments
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Generation(u64);

impl Generation {
    /// Nothing committed.
    pub const NONE: Self = Self(0);

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// The file beside `dir` that keeps the last generation given to its file id.
fn mark_path(dir: &Path) -> io::Result<PathBuf> {
    let name = dir.file_name().ok_or_else(|| invalid("a document folder has a name"))?;
    Ok(dir.with_file_name(format!("{}.generation", name.to_string_lossy())))
}

#[cfg(test)]
thread_local! {
    /// A test's clock for [`allocate`] (`None`: the time of day).
    pub(crate) static CLOCK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn clock() -> u64 {
    #[cfg(test)]
    if let Some(now) = CLOCK.with(std::cell::Cell::get) {
        return now;
    }
    crate::now_ms()
}

/// The generation of a commit that replaces `current` in `dir`: greater than `current` and than the
/// last one given to this file id (kept beside the folder, so a deleted entry's generations are
/// never given again), and at least the time of day in milliseconds. The mark is written before the
/// commit uses it. Callers hold the entry's critical section.
pub(crate) fn allocate(root: &Path, dir: &Path, current: Generation) -> io::Result<Generation> {
    let path = mark_path(dir)?;
    assert_safe(root, &path, true)?;
    let given = match read_confined(root, &path)? {
        None => Generation::NONE,
        Some(bytes) => match std::str::from_utf8(&bytes).ok().and_then(|text| text.trim().parse::<u64>().ok()) {
            Some(last) => Generation(last),
            None => {
                eprintln!("document data: {} does not read; the next generation is taken from the entry and the clock", path.display());
                Generation::NONE
            }
        },
    };
    let last = given.max(current);
    let next = last
        .0
        .checked_add(1)
        .ok_or_else(|| io::Error::other(format!("{}: no generation is left for this document", crate::GENERATIONS_EXHAUSTED)))?;
    let next = Generation(next.max(clock()));
    write_atomically(&path, next.0.to_string().as_bytes())?;
    Ok(next)
}

impl std::fmt::Display for Generation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl std::str::FromStr for Generation {
    type Err = std::num::ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self)
    }
}

/// A stored state: what `state.bin` holds and what goes with it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub meta: Value,
    /// The commit that wrote this record; none in a manifest written before generations were kept.
    #[serde(default)]
    pub generation: Generation,
    /// `state.bin`; none: a comments part stored alone, before any state (standard D5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<FileRecord>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blobs: Option<BlobRecord>,
    /// The comments part written with the state; none: the document has no comments part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<FileRecord>,
    /// The workspace file the state is bound to, as of this write: its content's hash and size, so
    /// a file renamed outside Kition is recognised (`recognize`). None: it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<BoundFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub format: u64,
    #[serde(flatten)]
    pub current: Stored,
    /// A write in flight: the state about to be renamed into place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Stored>,
}

/// One stored document: the writer's meta, the snapshot, the version it holds, its blob bundle,
/// the comments part written with it (`comments.json`, JSON bytes as written), the workspace
/// file it was bound to as of that write (`None`: it could not be read), and the commit
/// generation of all of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub meta: Value,
    pub generation: Generation,
    pub snapshot: Vec<u8>,
    pub version: String,
    pub blobs: Option<Vec<u8>>,
    pub comments: Option<Vec<u8>>,
    pub file: Option<BoundFile>,
}

/// A state to write.
pub struct Write<'a> {
    /// The writer's meta; its `fileId` names the document.
    pub meta: &'a Value,
    pub snapshot: &'a [u8],
    /// The version `snapshot` holds, as the writer names it.
    pub version: &'a str,
    pub blobs: Option<&'a [u8]>,
    /// The comments part (`kition-comments/1` JSON), written in the same commit; `None` deletes
    /// the stored one.
    pub comments: Option<&'a [u8]>,
}

/// What a write answers: the stored version, the commit's generation, and the blobs it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub version: String,
    pub generation: Generation,
    pub blobs: Option<BlobRecord>,
}

/// What a folder's `meta.json` is.
pub(crate) enum Found {
    /// No manifest: no entry.
    Missing,
    /// A manifest of another format (`None`: it names none).
    Other(Option<u64>),
    Current(Box<Manifest>),
}

fn parse_manifest(file_id: &str, bytes: &[u8]) -> io::Result<Found> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| damaged(format!("the manifest of {file_id} does not read")))?;
    match value.get("format").and_then(Value::as_u64) {
        Some(FORMAT) => {}
        other => return Ok(Found::Other(other)),
    }
    let manifest: Manifest = serde_json::from_value(value).map_err(|error| damaged(format!("the manifest of {file_id} does not read: {error}")))?;
    check_meta(file_id, &manifest.current.meta).map_err(|error| damaged(format!("the manifest of {file_id}: {error}")))?;
    Ok(Found::Current(Box::new(manifest)))
}

#[cfg(test)]
thread_local! {
    /// What another process does right after this thread's next manifest read (tests).
    pub(crate) static AFTER_MANIFEST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn read_manifest(root: &Path, dir: &Path, file_id: &str) -> io::Result<Found> {
    let bytes = read_confined(root, &dir.join(META_FILE))?;
    #[cfg(test)]
    if let Some(meanwhile) = AFTER_MANIFEST.with(std::cell::RefCell::take) {
        meanwhile();
    }
    match bytes {
        None => Ok(Found::Missing),
        Some(bytes) => parse_manifest(file_id, &bytes),
    }
}

fn write_manifest(root: &Path, dir: &Path, manifest: &Manifest) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let path = dir.join(META_FILE);
    assert_safe(root, &path, true)?;
    write_atomically(&path, &bytes)
}

fn other_format(file_id: &str, format: Option<u64>) -> io::Error {
    let format = format.map_or_else(|| "no format".to_owned(), |format| format!("format {format}"));
    io::Error::other(format!("{ENTRY_OTHER_FORMAT}: the stored state of {file_id} is of {format}; it is left as it is"))
}

/// The write the folder holds, as its files show: the stored record `state.bin` is of (the
/// manifest's current state, or the pending one of a write that stopped after renaming its
/// state), its snapshot, blobs and comments.
struct Held {
    stored: Stored,
    /// None: a comments part stored alone.
    snapshot: Option<Vec<u8>>,
    blobs: Option<Vec<u8>>,
    comments: Option<Vec<u8>>,
    /// The comments are still staged in `comments.json.next`.
    staged: bool,
    /// It is the manifest's pending write.
    pending: bool,
}

/// What the files of `manifest` hold; `STORE_DAMAGED` when they are not a write it names whole.
/// Of two records naming the same state bytes (a write that changed only the comments), the one
/// whose comments are there: the current one first. With `load_blobs` false the blobs are checked
/// to be there but not answered.
fn held(root: &Path, dir: &Path, file_id: &str, manifest: Manifest, load_blobs: bool) -> io::Result<Held> {
    let snapshot = read_confined(root, &dir.join(STATE_FILE))?;
    let mut known = false;
    let candidates = std::iter::once((manifest.current, false)).chain(manifest.pending.map(|pending| (pending, true)));
    for (stored, pending) in candidates {
        // A write of the comments part alone is the folder's when it holds no state.
        match (&stored.state, &snapshot) {
            (Some(record), Some(bytes)) if record.matches(bytes) => {}
            (None, None) => {}
            _ => continue,
        }
        known = true;
        let (comments, staged) = match &stored.comments {
            None => (None, false),
            Some(record) => match read_comments(root, dir, record) {
                Some((bytes, staged)) => (Some(bytes), staged),
                None => continue,
            },
        };
        let blobs = match &stored.blobs {
            None => None,
            Some(record) => {
                let loaded = blobs::load(root, dir, record)?.ok_or_else(|| damaged(format!("a blob of {file_id} is missing or damaged")))?;
                load_blobs.then_some(loaded)
            }
        };
        return Ok(Held { stored, snapshot, blobs, comments, staged, pending });
    }
    Err(damaged(if known {
        format!("the comments of {file_id} are not the ones its manifest names")
    } else if snapshot.is_none() {
        format!("the state of {file_id} is missing")
    } else {
        format!("the state of {file_id} is not the one its manifest names")
    }))
}

/// Reads the entry in `dir`: `None` when there is none, it is of another format, or it is a
/// comments part stored alone (which `read_comments_part` reads); an error when it is damaged.
/// Callers serialise access to the entry.
pub(crate) fn read(root: &Path, dir: &Path, file_id: &str) -> io::Result<Option<Entry>> {
    let manifest = match read_manifest(root, dir, file_id)? {
        Found::Missing | Found::Other(_) => return Ok(None),
        Found::Current(manifest) => *manifest,
    };
    Ok(match held_data(held(root, dir, file_id, manifest, true)?) {
        Data::Entry(entry) => Some(entry),
        _ => None,
    })
}

/// What `held`, read with its blobs, is to a reader.
fn held_data(held: Held) -> Data {
    let Held { stored, snapshot, blobs, comments, .. } = held;
    let generation = stored.generation;
    match (snapshot, comments) {
        (Some(snapshot), comments) => {
            Data::Entry(Entry { meta: stored.meta, generation, snapshot, version: stored.version, blobs, comments, file: stored.file })
        }
        (None, Some(comments)) => Data::Comments { comments, generation },
        (None, None) => Data::Nothing { generation },
    }
}

/// What `dir` holds, with its generation, all from one reading of the manifest: the files are taken
/// only as that manifest names them, so the content and the generation are of one commit. Callers
/// serialise access to the entry, and settle a [`doubtful`] answer.
pub(crate) fn read_data(root: &Path, dir: &Path, file_id: &str) -> Data {
    let manifest = read_manifest(root, dir, file_id);
    let error = match &manifest {
        Ok(Found::Current(current)) => match held(root, dir, file_id, (**current).clone(), true) {
            Ok(held) => return held_data(held),
            Err(error) => Some(error),
        },
        Ok(_) => None,
        Err(error) => Some(io::Error::new(error.kind(), error.to_string())),
    };
    let comments = comments_of(root, dir, manifest).map(|read| read.part);
    match (error, comments) {
        (Some(error), comments) => Data::Unreadable { error, comments: comments.ok().flatten() },
        (None, Ok(Some((comments, generation)))) => Data::Comments { comments, generation },
        (None, Ok(None)) => Data::Nothing { generation: Generation::NONE },
        (None, Err(error)) => Data::Unreadable { error, comments: None },
    }
}

/// Whether `data` may be another process's commit seen halfway, not what is stored: something that
/// does not read as its manifest names it, or comments no manifest names.
pub(crate) fn doubtful(data: &Data) -> bool {
    match data {
        Data::Unreadable { error, .. } => crate::is_damaged(error),
        Data::Comments { generation, .. } => generation.is_none(),
        Data::Nothing { .. } | Data::Entry(_) => false,
    }
}

/// A folder's comments part, read without its state.
pub(crate) struct CommentsRead {
    /// The part, with the generation of the manifest's record that names it
    /// ([`Generation::NONE`]: no manifest reads).
    pub part: Option<(Vec<u8>, Generation)>,
    /// The folder holds comments that do not read: the manifest names a part that is not there as
    /// named, or, where no manifest reads, a comments file is not a comments part.
    pub lost: bool,
}

impl CommentsRead {
    /// As [`doubtful`]: the comments are lost, or no manifest names them.
    pub(crate) fn doubtful(&self) -> bool {
        self.lost || self.part.as_ref().is_some_and(|(_, generation)| generation.is_none())
    }
}

/// The comments part of the entry in `dir` alone, for a host that cannot read its state (standard
/// D5: opened from the file and these comments): the comments the manifest names (its current
/// write's, else its pending one's), whatever `state.bin` holds; when the manifest does not read or
/// there is none, a `comments.json` (or a staged one) that reads as a comments part. No part: none,
/// or the folder is of another format. Callers serialise access to the entry.
pub(crate) fn read_comments_part(root: &Path, dir: &Path, file_id: &str) -> io::Result<CommentsRead> {
    comments_of(root, dir, read_manifest(root, dir, file_id))
}

fn comments_of(root: &Path, dir: &Path, manifest: io::Result<Found>) -> io::Result<CommentsRead> {
    match manifest {
        Ok(Found::Other(_)) => return Ok(CommentsRead { part: None, lost: false }),
        Ok(Found::Current(manifest)) => {
            let manifest = *manifest;
            let records: Vec<_> = [Some(manifest.current), manifest.pending]
                .into_iter()
                .flatten()
                .filter_map(|stored| stored.comments.map(|record| (record, stored.generation)))
                .collect();
            let part = records.iter().find_map(|(record, generation)| read_comments(root, dir, record).map(|(bytes, _)| (bytes, *generation)));
            return Ok(CommentsRead { lost: part.is_none() && !records.is_empty(), part });
        }
        Ok(Found::Missing) => {}
        Err(error) if crate::is_damaged(&error) => {}
        Err(error) => return Err(error),
    }
    let mut lost = false;
    for name in [COMMENTS_FILE, COMMENTS_NEXT] {
        if let Some(bytes) = read_confined(root, &dir.join(name))? {
            if kition_kdm::comments_part::parse(&bytes).is_ok() {
                return Ok(CommentsRead { part: Some((bytes, Generation::NONE)), lost: false });
            }
            lost = true;
        }
    }
    Ok(CommentsRead { part: None, lost })
}

/// The generation of what `dir` holds now: [`Generation::NONE`] when it holds no entry (or one of
/// another format, which a save sets aside); `STORE_DAMAGED` when it does not read as a written
/// version. Callers serialise access to the entry.
pub(crate) fn generation(root: &Path, dir: &Path, file_id: &str) -> io::Result<Generation> {
    match read_manifest(root, dir, file_id)? {
        Found::Missing | Found::Other(_) => Ok(Generation::NONE),
        Found::Current(manifest) => Ok(held(root, dir, file_id, *manifest, false)?.stored.generation),
    }
}

/// The generation the manifest of `dir` names now, read from the manifest alone: the state, its
/// blobs and comments are not read. Only a manifest that names a write in flight (`pending`) is
/// resolved from the files, as [`generation`] does, since which of its two records the folder holds
/// depends on them. [`Generation::NONE`] when it holds no entry (or one of another format);
/// `STORE_DAMAGED` when the manifest does not read. Callers serialise access to the entry.
pub(crate) fn named_generation(root: &Path, dir: &Path, file_id: &str) -> io::Result<Generation> {
    match read_manifest(root, dir, file_id)? {
        Found::Missing | Found::Other(_) => Ok(Generation::NONE),
        Found::Current(manifest) if manifest.pending.is_none() => Ok(manifest.current.generation),
        Found::Current(manifest) => Ok(held(root, dir, file_id, *manifest, false)?.stored.generation),
    }
}

/// The comments `record` names and whether they are still staged: `comments.json`, or the staged
/// comments of a write that stopped after renaming its state.
fn read_comments(root: &Path, dir: &Path, record: &FileRecord) -> Option<(Vec<u8>, bool)> {
    [(COMMENTS_FILE, false), (COMMENTS_NEXT, true)]
        .into_iter()
        .filter_map(|(name, staged)| read_confined(root, &dir.join(name)).ok().flatten().map(|bytes| (bytes, staged)))
        .find(|(bytes, _)| record.matches(bytes))
}

/// Finishes the write the folder holds before a new one starts: a write that stopped after
/// renaming its state becomes the current one (its staged comments renamed into place, the
/// manifest naming it), and one that stopped before is forgotten. A new write then never stages
/// its comments over, nor names as pending, the only record of the state `state.bin` holds; so two
/// interrupted writes in a row still leave one of the written versions. A folder that does not
/// read as a written version is `STORE_DAMAGED`: it is not written over (standard D18).
fn settle(root: &Path, dir: &Path, file_id: &str, manifest: Manifest) -> io::Result<Manifest> {
    let had_pending = manifest.pending.is_some();
    let held = held(root, dir, file_id, manifest, false)?;
    let comments_path = dir.join(COMMENTS_FILE);
    let next_path = dir.join(COMMENTS_NEXT);
    assert_safe(root, &comments_path, true)?;
    assert_safe(root, &next_path, true)?;
    if held.staged {
        fs::rename(&next_path, &comments_path)?;
    } else if held.pending && held.stored.comments.is_none() {
        for stale in [&comments_path, &next_path] {
            remove_if_there(stale)?;
        }
    }
    let settled = Manifest { format: FORMAT, current: held.stored, pending: None };
    if had_pending {
        write_manifest(root, dir, &settled)?;
    }
    Ok(settled)
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Refuses a write that names `expected` when the settled entry holds another generation.
fn compare(expected: Option<Generation>, current: Option<&Manifest>) -> io::Result<Generation> {
    let now = current.map_or(Generation::NONE, |manifest| manifest.current.generation);
    match expected {
        Some(expected) if expected != now => Err(io::Error::other(Conflict { current: now, rebound: None })),
        _ => Ok(now),
    }
}

/// An error after the state (or the comments part) was renamed into place over a manifest that
/// names the write as pending: the write is committed only when the folder's files select its
/// record now (what a read answers, [`held`]), and the error then carries its generation. When they
/// still select the record before it (a write whose state bytes are the same and whose comments
/// were not renamed into place), nothing was committed and the error is the failure alone. A first
/// write (no manifest before it) is not read until its manifest is written. Callers hold the
/// entry's critical section.
fn committed(root: &Path, dir: &Path, file_id: &str, generation: Generation, named: bool) -> impl Fn(io::Error) -> io::Error {
    move |source| {
        let selected = match read_manifest(root, dir, file_id) {
            Ok(Found::Current(manifest)) if named => held(root, dir, file_id, *manifest, false).ok().map(|held| held.stored.generation),
            _ => None,
        };
        if selected == Some(generation) { io::Error::other(Committed { generation, source }) } else { source }
    }
}

#[cfg(test)]
thread_local! {
    /// A test's failure of the rename of the staged comments into place.
    pub(crate) static FAIL_COMMENTS_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Renames the staged comments into place.
fn rename_staged(next: &Path, comments: &Path) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_COMMENTS_RENAME.with(std::cell::Cell::get) {
        return Err(io::Error::other("the staged comments could not be renamed (test)"));
    }
    fs::rename(next, comments)
}

/// [`write_of`] a file that was not compared.
#[cfg(test)]
pub(crate) fn write(root: &Path, dir: &Path, file_id: &str, input: &Write<'_>, expected: Option<Generation>) -> io::Result<Written> {
    write_of(root, dir, file_id, input, expected, None)
}

/// Writes a state (see `Write`), only over `expected` when it is given (compared here, with the
/// manifest this write replaces). `file` is the file it is of, when the caller compared it. Callers
/// serialise access to the entry and check the meta.
pub(crate) fn write_of(
    root: &Path,
    dir: &Path,
    file_id: &str,
    input: &Write<'_>,
    expected: Option<Generation>,
    file: Option<BoundFile>,
) -> io::Result<Written> {
    assert_safe(root, dir, true)?;
    let current = match read_manifest(root, dir, file_id)? {
        Found::Missing => None,
        Found::Other(format) => return Err(other_format(file_id, format)),
        Found::Current(manifest) => Some(*manifest),
    };
    if let Some(comments) = input.comments {
        kition_kdm::comments_part::parse(comments).map_err(|why| invalid(format!("the comments part of {file_id}: {why}")))?;
    }
    let current = match current {
        Some(manifest) => Some(settle(root, dir, file_id, manifest)?),
        None => None,
    };
    let now = compare(expected, current.as_ref())?;
    fs::create_dir_all(dir)?;
    let blobs = match input.blobs {
        Some(bundle) => Some(blobs::store(root, dir, bundle)?),
        None => None,
    };
    let next_path = dir.join(COMMENTS_NEXT);
    assert_safe(root, &next_path, true)?;
    if let Some(comments) = input.comments {
        // Staged before the manifest names it, so a read of the pending write finds it.
        write_atomically(&next_path, comments)?;
    }
    let next = Stored {
        meta: input.meta.clone(),
        generation: allocate(root, dir, now)?,
        state: Some(FileRecord::of(input.snapshot)),
        version: input.version.to_owned(),
        blobs,
        comments: input.comments.map(FileRecord::of),
        file: file.or_else(|| bound_file(root, input.meta, current.as_ref().map(|manifest| &manifest.current))),
    };
    let named = current.is_some();
    if let Some(mut manifest) = current {
        // Named before the rename, so the state is never one the manifest does not know.
        manifest.pending = Some(next.clone());
        write_manifest(root, dir, &manifest)?;
    }
    let state_path = dir.join(STATE_FILE);
    assert_safe(root, &state_path, true)?;
    let comments_path = dir.join(COMMENTS_FILE);
    assert_safe(root, &comments_path, true)?;
    write_atomically(&state_path, input.snapshot)?;
    // From here a read answers this write (the pending record names the state on disk).
    let generation = next.generation;
    let finish = || {
        if input.comments.is_some() {
            rename_staged(&next_path, &comments_path)?;
        } else {
            for stale in [&comments_path, &next_path] {
                remove_if_there(stale)?;
            }
        }
        let manifest = Manifest { format: FORMAT, current: next, pending: None };
        write_manifest(root, dir, &manifest)?;
        Ok(Written { version: manifest.current.version, generation: manifest.current.generation, blobs: manifest.current.blobs })
    };
    finish().map_err(committed(root, dir, file_id, generation, named))
}

/// Writes the comments part alone (`comments`, `kition-comments/1` JSON) for a document that has no
/// state yet (standard D5: the part is readable, so storable, without `state.bin`), such as a new
/// document of a format whose files hold no comments, made from a template whose comments were
/// kept. The manifest names the part and no state; the version is empty. A folder that holds a
/// state refuses it (the comments go with the state, in its write). The same steps as `write`:
/// staged, named as pending, renamed, named. Answers the commit's generation. Callers serialise
/// access to the entry and check the meta.
pub(crate) fn write_comments(
    root: &Path,
    dir: &Path,
    file_id: &str,
    meta: &Value,
    comments: &[u8],
    expected: Option<Generation>,
) -> io::Result<Generation> {
    assert_safe(root, dir, true)?;
    let current = match read_manifest(root, dir, file_id)? {
        Found::Missing => None,
        Found::Other(format) => return Err(other_format(file_id, format)),
        Found::Current(manifest) => Some(*manifest),
    };
    kition_kdm::comments_part::parse(comments).map_err(|why| invalid(format!("the comments part of {file_id}: {why}")))?;
    let current = match current {
        Some(manifest) => Some(settle(root, dir, file_id, manifest)?),
        None => None,
    };
    let now = compare(expected, current.as_ref())?;
    if current.as_ref().is_some_and(|manifest| manifest.current.state.is_some()) {
        return Err(invalid(format!("{file_id} has a state: its comments part is written with it")));
    }
    fs::create_dir_all(dir)?;
    let next_path = dir.join(COMMENTS_NEXT);
    assert_safe(root, &next_path, true)?;
    write_atomically(&next_path, comments)?;
    let next = Stored {
        meta: meta.clone(),
        generation: allocate(root, dir, now)?,
        state: None,
        version: String::new(),
        blobs: None,
        comments: Some(FileRecord::of(comments)),
        file: bound_file(root, meta, current.as_ref().map(|manifest| &manifest.current)),
    };
    let named = current.is_some();
    if let Some(mut manifest) = current {
        manifest.pending = Some(next.clone());
        write_manifest(root, dir, &manifest)?;
    }
    let comments_path = dir.join(COMMENTS_FILE);
    assert_safe(root, &comments_path, true)?;
    fs::rename(&next_path, &comments_path)?;
    // From here a read answers this write (its record names the comments on disk).
    let generation = next.generation;
    write_manifest(root, dir, &Manifest { format: FORMAT, current: next, pending: None })
        .map_err(committed(root, dir, file_id, generation, named))?;
    Ok(generation)
}

/// What a document folder holds that is not its stored state: an agent's drafts, which stay with
/// the document.
const NOT_STATE: [&str; 1] = [crate::DRAFTS_DIR];

/// Before a save: when `dir`'s manifest is of another format (an older layout, a newer Kition's),
/// moves what the folder holds but drafts to the first `<folder>.format-<n>[.<k>]` beside it that
/// holds no manifest (one a stopped move left is finished), the manifest last, so the save writes a
/// new entry and the old data is kept; when there is no manifest, the state and comments the folder
/// holds ([`set_aside_unlisted`]). Answers where it went. A manifest that does not read is left in
/// place (the write refuses it). Callers serialise access to the entry.
pub(crate) fn set_aside(root: &Path, dir: &Path, file_id: &str) -> io::Result<Option<PathBuf>> {
    let Some(bytes) = read_confined(root, &dir.join(META_FILE))? else {
        return set_aside_unlisted(root, dir, file_id);
    };
    let format = serde_json::from_slice::<Value>(&bytes).ok().and_then(|value| value.get("format").and_then(Value::as_u64));
    let Some(format) = format.filter(|format| *format != FORMAT) else {
        return Ok(None);
    };
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(invalid("a document folder has a parent"));
    };
    let name = name.to_string_lossy();
    let mut kept = parent.join(format!("{name}.format-{format}"));
    let mut n = 1;
    loop {
        assert_safe(root, &kept, true)?;
        if read_confined(root, &kept.join(META_FILE))?.is_none() {
            break;
        }
        n += 1;
        kept = parent.join(format!("{name}.format-{format}.{n}"));
    }
    fs::create_dir_all(&kept)?;
    let mut items = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?.file_name();
        let text = item.to_string_lossy();
        if text != META_FILE && !NOT_STATE.contains(&text.as_ref()) {
            items.push(item);
        }
    }
    items.push(META_FILE.into());
    for item in items {
        let (from, to) = (dir.join(&item), kept.join(&item));
        assert_safe(root, &from, true)?;
        assert_safe(root, &to, true)?;
        fs::rename(&from, &to)?;
    }
    eprintln!("document data: the stored data of {file_id} is of format {format}; it is kept in {} and the document saves anew", kept.display());
    Ok(Some(kept))
}

/// The files a folder with no manifest holds that a new entry would write over: a state and comments
/// no manifest names (a first write that stopped before naming them, a manifest deleted).
const UNLISTED: [&str; 3] = [STATE_FILE, COMMENTS_FILE, COMMENTS_NEXT];

/// Before a save into a folder with no manifest: moves the [`UNLISTED`] files it holds to the first
/// `<folder>.unlisted[.<k>]` beside it that does not exist yet (never deleted, logged), so the new
/// entry is not written over them; its comments still read there as a comments part. The blobs and
/// history stay (a history names its own states). Callers serialise access to the entry.
fn set_aside_unlisted(root: &Path, dir: &Path, file_id: &str) -> io::Result<Option<PathBuf>> {
    let items: Vec<&str> = UNLISTED.into_iter().filter(|name| fs::symlink_metadata(dir.join(name)).is_ok()).collect();
    if items.is_empty() {
        return Ok(None);
    }
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(invalid("a document folder has a parent"));
    };
    let name = name.to_string_lossy();
    let mut kept = parent.join(format!("{name}.unlisted"));
    let mut n = 1;
    while fs::symlink_metadata(&kept).is_ok() {
        n += 1;
        kept = parent.join(format!("{name}.unlisted.{n}"));
    }
    assert_safe(root, &kept, true)?;
    fs::create_dir_all(&kept)?;
    for item in items {
        let (from, to) = (dir.join(item), kept.join(item));
        assert_safe(root, &from, true)?;
        assert_safe(root, &to, true)?;
        fs::rename(&from, &to)?;
    }
    eprintln!(
        "document data: {file_id} holds a state or comments no manifest names; they are kept in {} and the document saves anew",
        kept.display()
    );
    Ok(Some(kept))
}

/// The blobs the stored state names, so they survive a collection.
pub(crate) fn blob_records(root: &Path, dir: &Path, file_id: &str) -> io::Result<Vec<BlobRecord>> {
    Ok(match read_manifest(root, dir, file_id)? {
        Found::Current(manifest) => {
            let manifest = *manifest;
            [Some(manifest.current), manifest.pending].into_iter().flatten().filter_map(|stored| stored.blobs).collect()
        }
        _ => Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    const FILE: &str = "0199c2a4-7b3e-4cde-8f00-1234567890ab";

    fn read_comments_only(root: &Path, dir: &Path, file_id: &str) -> io::Result<Option<(Vec<u8>, Generation)>> {
        read_comments_part(root, dir, file_id).map(|read| read.part)
    }

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = ok(tempfile::tempdir());
        let root = temp.path().join("workspace");
        ok(fs::create_dir_all(&root));
        let dir = root.join(".kition/data").join(FILE);
        (temp, root, dir)
    }

    fn meta(n: u64) -> Value {
        json!({ "fileId": FILE, "kit": "kit.test", "path": "a.test", "n": n })
    }

    fn put(root: &Path, dir: &Path, n: u64, bytes: &[u8], version: &str) -> Written {
        ok(write(root, dir, FILE, &Write { meta: &meta(n), snapshot: bytes, version, blobs: None, comments: None }, None))
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|entries| entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    /// Every file under `dir`, with its bytes.
    fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        for name in names(dir) {
            let path = dir.join(&name);
            if path.is_dir() {
                files.extend(contents(&path).into_iter().map(|(inner, bytes)| (format!("{name}/{inner}"), bytes)));
            } else {
                files.push((name, ok(fs::read(&path))));
            }
        }
        files
    }

    /// A write without comments over the entry in `dir`, damaged, is refused and changes no file.
    fn refuses_a_write_whole(root: &Path, dir: &Path) {
        let files = contents(dir);
        let write = Write { meta: &meta(9), snapshot: b"nine", version: "9", blobs: None, comments: None };
        assert!(is_damaged(super::write(root, dir, FILE, &write, None)));
        assert_eq!(contents(dir), files);
    }

    /// A state, or a blob it names, that is missing, a state no manifest names, and comments that
    /// are not the ones named: a refused write leaves each file of the entry as it was.
    #[test]
    fn a_write_refused_over_damage_changes_no_file() {
        let (_temp, root, dir) = setup();
        put_with(&root, &dir, 1, b"one", Some(&comments('a')));
        ok(fs::remove_file(dir.join(STATE_FILE)));
        refuses_a_write_whole(&root, &dir);
        ok(fs::write(dir.join(STATE_FILE), b"another"));
        refuses_a_write_whole(&root, &dir);
        ok(fs::write(dir.join(STATE_FILE), b"one"));
        ok(fs::write(dir.join(COMMENTS_FILE), comments('b')));
        refuses_a_write_whole(&root, &dir);

        ok(fs::remove_dir_all(&dir));
        let (part, bundle) = (comments('a'), blobs::bundle(&[b"pixels"]));
        ok(write(&root, &dir, FILE, &Write { meta: &meta(1), snapshot: b"s", version: "v", blobs: Some(&bundle), comments: Some(&part) }, None));
        ok(fs::remove_dir_all(dir.join(blobs::BLOBS_DIR)));
        refuses_a_write_whole(&root, &dir);
    }

    /// A comments part stored alone by a manifest of before generations were kept reads, and the
    /// first write of a state takes it over.
    #[test]
    fn a_comments_part_alone_without_a_generation_reads_and_is_taken_over() {
        let (_temp, root, dir) = setup();
        let part = comments('a');
        ok(fs::create_dir_all(&dir));
        ok(fs::write(dir.join(COMMENTS_FILE), &part));
        let manifest = json!({ "format": FORMAT, "meta": meta(1), "version": "", "comments": FileRecord::of(&part) });
        ok(fs::write(dir.join(META_FILE), manifest.to_string()));
        assert_eq!(ok(read(&root, &dir, FILE)), None, "no state: no entry");
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)), Some((part.clone(), Generation::NONE)));
        ok(fs::rename(dir.join(COMMENTS_FILE), dir.join("moved")));
        assert!(is_damaged(read(&root, &dir, FILE)));
        ok(fs::rename(dir.join("moved"), dir.join(COMMENTS_FILE)));
        put_with(&root, &dir, 2, b"two", Some(&part));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.comments), (b"two".to_vec(), Some(part)));
        assert!(!entry.generation.is_none());
    }

    fn manifest(root: &Path, dir: &Path) -> Manifest {
        match ok(read_manifest(root, dir, FILE)) {
            Found::Current(manifest) => *manifest,
            _ => panic!("no manifest"),
        }
    }

    fn is_damaged<T>(result: io::Result<T>) -> bool {
        result.err().is_some_and(|error| crate::is_damaged(&error))
    }

    #[test]
    fn replaces_the_state_whole() {
        let (_temp, root, dir) = setup();
        assert_eq!(put(&root, &dir, 1, b"one", "v1").version, "v1");
        put(&root, &dir, 2, b"two", "v2");
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.meta, entry.snapshot, entry.version, entry.blobs, entry.comments), (meta(2), b"two".to_vec(), "v2".to_owned(), None, None));
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
    }

    #[test]
    fn reads_a_write_that_stopped_at_any_step() {
        let (_temp, root, dir) = setup();
        put(&root, &dir, 1, b"one", "v1");
        let before = ok(fs::read(dir.join(META_FILE)));
        // Step 1 done: the manifest names the pending state; the old one is still in place.
        let mut pending = manifest(&root, &dir);
        pending.pending = Some(Stored {
            meta: meta(2),
            generation: Generation::NONE,
            state: Some(FileRecord::of(b"two")),
            version: "v2".into(),
            blobs: None,
            comments: None,
            file: None,
        });
        ok(write_manifest(&root, &dir, &pending));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.version), (b"one".to_vec(), "v1".into()));
        // Step 2 done: the new state is in place, the manifest not yet rewritten.
        ok(fs::write(dir.join(STATE_FILE), b"two"));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.version, entry.meta), (b"two".to_vec(), "v2".into(), meta(2)));
        // A state the manifest does not know (no pending) is damage, not "no state", and the next
        // write does not replace it (#26: what does not read is not written over).
        ok(fs::write(dir.join(META_FILE), &before));
        assert!(is_damaged(read(&root, &dir, FILE)));
        assert!(is_damaged(write(
            &root,
            &dir,
            FILE,
            &Write { meta: &meta(3), snapshot: b"three", version: "v3", blobs: None, comments: None },
            None
        )));
        assert_eq!(ok(fs::read(dir.join(STATE_FILE))), b"two");
        assert_eq!(ok(fs::read(dir.join(META_FILE))), before);
    }

    #[test]
    fn leaves_another_format_in_place() {
        let (_temp, root, dir) = setup();
        ok(fs::create_dir_all(dir.join("changes")));
        let old = json!({ "format": 2, "meta": meta(1), "snapshot": { "sha256": sha256_hex(b"s"), "size": 1, "seq": 1 } });
        ok(fs::write(dir.join(META_FILE), old.to_string()));
        ok(fs::write(dir.join("snapshot.bin"), b"s"));
        ok(fs::write(dir.join("changes/2.bin"), b"c"));
        let before = names(&dir);
        assert_eq!(ok(read(&root, &dir, FILE)), None, "another format reads as no entry");
        let refused = write(&root, &dir, FILE, &Write { meta: &meta(2), snapshot: b"new", version: "v", blobs: None, comments: None }, None);
        assert!(refused.err().is_some_and(|error| error.to_string().starts_with(ENTRY_OTHER_FORMAT)));
        assert_eq!(names(&dir), before, "nothing of it is deleted or replaced");
        assert_eq!(ok(fs::read(dir.join("snapshot.bin"))), b"s");
        // A newer Kition's format is left alone the same way.
        ok(fs::write(dir.join(META_FILE), json!({ "format": FORMAT + 1, "fileId": FILE }).to_string()));
        assert_eq!(ok(read(&root, &dir, FILE)), None);
        assert!(write(&root, &dir, FILE, &Write { meta: &meta(2), snapshot: b"new", version: "v", blobs: None, comments: None }, None).is_err());
    }

    #[test]
    fn damage_is_an_error_not_an_empty_store() {
        let (_temp, root, dir) = setup();
        put(&root, &dir, 1, b"one", "v1");
        ok(fs::remove_file(dir.join(STATE_FILE)));
        assert!(is_damaged(read(&root, &dir, FILE)), "a missing state");
        assert!(is_damaged(write(&root, &dir, FILE, &Write { meta: &meta(2), snapshot: b"x", version: "v", blobs: None, comments: None }, None)));
        assert!(!dir.join(STATE_FILE).exists(), "a write does not replace a missing state");
        ok(fs::remove_dir_all(&dir));
        put(&root, &dir, 2, b"two", "v2");
        ok(fs::write(dir.join(META_FILE), b"{ not json"));
        assert!(is_damaged(read(&root, &dir, FILE)), "a manifest that does not read");
        assert!(is_damaged(write(&root, &dir, FILE, &Write { meta: &meta(3), snapshot: b"x", version: "v", blobs: None, comments: None }, None)));
        assert_eq!(ok(fs::read(dir.join(STATE_FILE))), b"two", "a damaged entry is not written over");
        let other = json!({ "format": FORMAT, "meta": { "fileId": "another" }, "state": FileRecord::of(b"two"), "version": "v2" });
        ok(fs::write(dir.join(META_FILE), other.to_string()));
        assert!(is_damaged(read(&root, &dir, FILE)), "a manifest of another file");
    }

    /// Standard D5: the comments read without the state, the ones the manifest names; with no
    /// manifest that reads, a `comments.json` that reads as a part; nothing of another format.
    #[test]
    fn the_comments_read_without_the_state() {
        let (_temp, root, dir) = setup();
        let (first, second) = (comments('a'), comments('b'));
        put_with(&root, &dir, 1, b"one", Some(&first));
        ok(fs::write(dir.join(STATE_FILE), b"not the state"));
        assert!(is_damaged(read(&root, &dir, FILE)), "the state is not the one named");
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)).map(|(bytes, _)| bytes), Some(first.clone()));
        ok(fs::remove_file(dir.join(STATE_FILE)));
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)).map(|(bytes, _)| bytes), Some(first.clone()), "a missing state");
        // Comments the manifest does not name are not read while it reads.
        ok(fs::write(dir.join(COMMENTS_FILE), &second));
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)), None);
        // No manifest that reads: the comments.json that reads as a part.
        ok(fs::write(dir.join(META_FILE), b"{ not json"));
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)).map(|(bytes, _)| bytes), Some(second.clone()));
        ok(fs::remove_file(dir.join(META_FILE)));
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)).map(|(bytes, _)| bytes), Some(second));
        ok(fs::write(dir.join(COMMENTS_FILE), b"{}"));
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)), None, "not a comments part");
        ok(fs::write(dir.join(META_FILE), json!({ "format": FORMAT + 1 }).to_string()));
        assert_eq!(ok(read_comments_only(&root, &dir, FILE)), None, "another format");
    }

    /// A save into a folder with no manifest keeps the state and comments it finds there aside,
    /// each time in a new folder, instead of writing over them.
    #[test]
    fn a_state_no_manifest_names_is_set_aside_not_written_over() {
        let (_temp, root, dir) = setup();
        let old = comments('a');
        ok(fs::create_dir_all(dir.join(crate::DRAFTS_DIR)));
        ok(fs::write(dir.join(STATE_FILE), b"orphan"));
        ok(fs::write(dir.join(COMMENTS_FILE), &old));
        let kept = ok(set_aside(&root, &dir, FILE)).unwrap_or_else(|| panic!("nothing set aside"));
        assert_eq!(kept, dir.with_file_name(format!("{FILE}.unlisted")));
        assert_eq!((ok(fs::read(kept.join(STATE_FILE))), ok(fs::read(kept.join(COMMENTS_FILE)))), (b"orphan".to_vec(), old.clone()));
        assert_eq!(names(&dir), vec![crate::DRAFTS_DIR.to_owned()], "the drafts stay with the document");
        assert_eq!(ok(read_comments_only(&root, &kept, FILE)).map(|(bytes, _)| bytes), Some(old.clone()), "the comments still read where they went");
        assert_eq!(ok(set_aside(&root, &dir, FILE)), None, "nothing left to keep");
        // A second time: another folder, the first one left as it is.
        ok(fs::write(dir.join(COMMENTS_FILE), comments('b')));
        let again = ok(set_aside(&root, &dir, FILE)).unwrap_or_else(|| panic!("nothing set aside"));
        assert_eq!(again, dir.with_file_name(format!("{FILE}.unlisted.2")));
        assert_eq!(ok(fs::read(kept.join(COMMENTS_FILE))), old);
        // An entry with a manifest is not touched.
        put(&root, &dir, 1, b"one", "v1");
        assert_eq!(ok(set_aside(&root, &dir, FILE)), None);
        assert_eq!(ok(fs::read(dir.join(STATE_FILE))), b"one");
    }

    fn comments(sha: char) -> Vec<u8> {
        let sha: String = std::iter::repeat_n(sha, 64).collect();
        json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": sha }, "threads": [
            { "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Why?" }] }
        ] })
        .to_string()
        .into_bytes()
    }

    fn put_with(root: &Path, dir: &Path, n: u64, bytes: &[u8], comments: Option<&[u8]>) {
        ok(write(root, dir, FILE, &Write { meta: &meta(n), snapshot: bytes, version: &n.to_string(), blobs: None, comments }, None));
    }

    /// The comments part is written and read with its state, and a write without one deletes it.
    #[test]
    fn keeps_the_comments_with_the_state() {
        let (_temp, root, dir) = setup();
        let first = comments('a');
        put_with(&root, &dir, 1, b"one", Some(&first));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.comments), (b"one".to_vec(), Some(first)));
        assert_eq!(names(&dir), vec![COMMENTS_FILE, META_FILE, STATE_FILE]);
        put_with(&root, &dir, 2, b"two", None);
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(entry.comments, None);
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
        // A part that does not read is refused, and nothing is written.
        let refused = write(&root, &dir, FILE, &Write { meta: &meta(3), snapshot: b"three", version: "3", blobs: None, comments: Some(b"{}") }, None);
        assert!(refused.is_err());
        assert_eq!(ok(read(&root, &dir, FILE)).map(|entry| entry.version), Some("2".to_owned()));
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
    }

    /// A write that stopped between renaming its state and its comments reads as that write whole;
    /// one that stopped before renaming its state reads as the write before, comments included.
    #[test]
    fn never_reads_new_comments_with_an_old_state() {
        let (_temp, root, dir) = setup();
        let (old, new) = (comments('a'), comments('b'));
        put_with(&root, &dir, 1, b"one", Some(&old));
        let mut pending = manifest(&root, &dir);
        pending.pending = Some(Stored {
            meta: meta(2),
            generation: Generation::NONE,
            state: Some(FileRecord::of(b"two")),
            version: "2".into(),
            blobs: None,
            comments: Some(FileRecord::of(&new)),
            file: None,
        });
        ok(write_manifest(&root, &dir, &pending));
        ok(fs::write(dir.join(COMMENTS_NEXT), &new));
        // Before the state's rename: the old write, its own comments.
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.comments), (b"one".to_vec(), Some(old.clone())));
        // After the state's rename, before the comments': the new write, the staged comments.
        ok(fs::write(dir.join(STATE_FILE), b"two"));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.comments), (b"two".to_vec(), Some(new.clone())));
        // Comments that are neither the staged nor the named ones are damage.
        ok(fs::remove_file(dir.join(COMMENTS_NEXT)));
        assert!(is_damaged(read(&root, &dir, FILE)));
        // A write without comments does not delete the ones left.
        let left = (names(&dir), ok(fs::read(dir.join(META_FILE))), ok(fs::read(dir.join(COMMENTS_FILE))));
        assert!(is_damaged(write(&root, &dir, FILE, &Write { meta: &meta(3), snapshot: b"three", version: "3", blobs: None, comments: None }, None)));
        assert_eq!((names(&dir), ok(fs::read(dir.join(META_FILE))), ok(fs::read(dir.join(COMMENTS_FILE)))), left);
        assert_eq!(old, left.2);
    }

    /// The state on disk is the pending write's (its rename done, the manifest not rewritten), and
    /// a second write stops at the same point: what is left still reads as a written version.
    #[test]
    fn two_interrupted_writes_in_a_row_keep_a_written_version() {
        let (_temp, root, dir) = setup();
        let (a, b, c) = (comments('a'), comments('b'), comments('c'));
        put_with(&root, &dir, 1, b"one", Some(&a));
        // Write 2 stopped after renaming its state, before renaming its comments.
        let mut stopped = manifest(&root, &dir);
        stopped.pending = Some(Stored {
            meta: meta(2),
            generation: Generation::NONE,
            state: Some(FileRecord::of(b"two")),
            version: "2".into(),
            blobs: None,
            comments: Some(FileRecord::of(&b)),
            file: None,
        });
        ok(write_manifest(&root, &dir, &stopped));
        ok(fs::write(dir.join(COMMENTS_NEXT), &b));
        ok(fs::write(dir.join(STATE_FILE), b"two"));
        // Write 3 finishes write 2 first, then stops after naming itself pending (its state not
        // renamed): simulated by settling, staging and naming as `write` does, then stopping.
        let settled = ok(settle(&root, &dir, FILE, manifest(&root, &dir)));
        assert_eq!((settled.current.version.as_str(), settled.pending.is_none()), ("2", true));
        assert_eq!(ok(fs::read(dir.join(COMMENTS_FILE))), b, "write 2's staged comments are renamed into place");
        assert!(!dir.join(COMMENTS_NEXT).exists());
        assert_eq!(manifest(&root, &dir).current.version, "2", "the manifest names write 2");
        ok(fs::write(dir.join(COMMENTS_NEXT), &c));
        let mut third = settled;
        third.pending = Some(Stored {
            meta: meta(3),
            generation: Generation::NONE,
            state: Some(FileRecord::of(b"three")),
            version: "3".into(),
            blobs: None,
            comments: Some(FileRecord::of(&c)),
            file: None,
        });
        ok(write_manifest(&root, &dir, &third));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.version, entry.comments), (b"two".to_vec(), "2".to_owned(), Some(b.clone())));
        // A whole write after both, with comments of its own.
        put_with(&root, &dir, 4, b"four", Some(&c));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.comments), (b"four".to_vec(), Some(c)));
        assert_eq!(names(&dir), vec![COMMENTS_FILE, META_FILE, STATE_FILE]);
        // And one without: it is read as itself.
        put_with(&root, &dir, 4, b"four", None);
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.snapshot, entry.comments), (b"four".to_vec(), None));
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
    }

    /// A write that changed only the comments (the same state bytes) and stopped after renaming
    /// them reads as itself, not as damage.
    #[test]
    fn a_comments_only_write_that_stopped_reads_whole() {
        let (_temp, root, dir) = setup();
        let (a, b) = (comments('a'), comments('b'));
        put_with(&root, &dir, 1, b"one", Some(&a));
        let mut stopped = manifest(&root, &dir);
        stopped.pending = Some(Stored {
            meta: meta(2),
            generation: Generation::NONE,
            state: Some(FileRecord::of(b"one")),
            version: "2".into(),
            blobs: None,
            comments: Some(FileRecord::of(&b)),
            file: None,
        });
        ok(write_manifest(&root, &dir, &stopped));
        ok(fs::write(dir.join(COMMENTS_FILE), &b));
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!((entry.version, entry.comments), ("2".to_owned(), Some(b)));
        // The next write finishes it and replaces it whole.
        put_with(&root, &dir, 3, b"three", None);
        assert!(ok(read(&root, &dir, FILE)).is_some_and(|entry| entry.comments.is_none()));
    }

    /// Killed again and again over one entry, the writer never loses a write it had finished: each
    /// new process goes on from what the store reads.
    #[test]
    fn writers_killed_in_a_row_lose_no_finished_write() {
        use std::io::{BufRead as _, BufReader};
        use std::process::{Command, Stdio};
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        for round in 0..4u64 {
            let (_temp, root, dir) = setup();
            let mut last = 0;
            for kill in 0..3u64 {
                let mut child = ok(Command::new(&exe)
                    .args(["--exact", "entry::tests::crash_child", "--ignored", "--nocapture", "--test-threads=1"])
                    .env("KITION_DOCUMENT_STORE_CRASH_ROOT", &root)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn());
                let stdout = child.stdout.take().unwrap_or_else(|| panic!("no child output"));
                assert!(BufReader::new(stdout).lines().map_while(Result::ok).any(|line| line.contains("KITION-CRASH-READY")));
                std::thread::sleep(std::time::Duration::from_millis(5 + (round * 3 + kill) * 13));
                ok(child.kill());
                ok(child.wait());
                let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("round {round}, kill {kill}: no entry"));
                let text = String::from_utf8(entry.snapshot).unwrap_or_default();
                let count = text.matches(';').count() as u64;
                assert_eq!(text, (1..=count).map(|n| format!("c{n};")).collect::<String>(), "round {round}, kill {kill}");
                assert_eq!(entry.version, count.to_string());
                assert_eq!(entry.meta["n"].as_u64(), Some(count), "round {round}, kill {kill}");
                assert!(count > last, "round {round}, kill {kill}");
                last = count;
            }
        }
    }

    #[test]
    fn a_missing_blob_is_damage() {
        let (_temp, root, dir) = setup();
        let bundle = blobs::bundle(&[b"pixels"]);
        let written =
            ok(write(&root, &dir, FILE, &Write { meta: &meta(1), snapshot: b"s", version: "v", blobs: Some(&bundle), comments: None }, None));
        assert!(written.blobs.is_some());
        let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(entry.blobs, Some(bundle));
        ok(fs::remove_dir_all(dir.join(blobs::BLOBS_DIR)));
        assert!(is_damaged(read(&root, &dir, FILE)));
        assert!(is_damaged(write(&root, &dir, FILE, &Write { meta: &meta(2), snapshot: b"t", version: "v2", blobs: None, comments: None }, None)));
        assert_eq!(ok(fs::read(dir.join(STATE_FILE))), b"s", "a state whose blob is missing is not written over");
    }

    /// The child of `survives_being_killed_mid_write`: writes `c1;...c<n>;` for ever, after
    /// announcing its first write.
    #[test]
    #[ignore = "run by survives_being_killed_mid_write"]
    fn crash_child() {
        let Ok(base) = std::env::var("KITION_DOCUMENT_STORE_CRASH_ROOT") else {
            return;
        };
        let root = PathBuf::from(base);
        let dir = root.join(".kition/data").join(FILE);
        let mut text = ok(read(&root, &dir, FILE)).map(|entry| String::from_utf8(entry.snapshot).unwrap_or_default()).unwrap_or_default();
        let start = text.matches(';').count() as u64 + 1;
        for n in start..u64::MAX {
            text.push_str(&format!("c{n};"));
            put(&root, &dir, n, text.as_bytes(), &n.to_string());
            if n == start {
                println!("KITION-CRASH-READY");
            }
        }
    }

    /// Kills a writer at random points and checks that what it left reads as one of the versions
    /// it wrote, whole.
    #[test]
    fn survives_being_killed_mid_write() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        for round in 0..6u64 {
            let (_temp, root, dir) = setup();
            let mut child = ok(Command::new(&exe)
                .args(["--exact", "entry::tests::crash_child", "--ignored", "--nocapture", "--test-threads=1"])
                .env("KITION_DOCUMENT_STORE_CRASH_ROOT", &root)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn());
            let Some(stdout) = child.stdout.take() else {
                panic!("no child output");
            };
            let mut lines = BufReader::new(stdout).lines();
            loop {
                match lines.next() {
                    Some(Ok(line)) if line.contains("KITION-CRASH-READY") => break,
                    Some(_) => {}
                    None => panic!("the writer stopped before its first write"),
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20 + round * 37));
            ok(child.kill());
            ok(child.wait());
            let entry = ok(read(&root, &dir, FILE)).unwrap_or_else(|| panic!("round {round}: the store reads as no entry"));
            let text = String::from_utf8(entry.snapshot).unwrap_or_default();
            let count = text.matches(';').count() as u64;
            let expected: String = (1..=count).map(|n| format!("c{n};")).collect();
            assert_eq!(text, expected, "round {round}");
            assert!(count >= 1, "round {round}");
            assert_eq!(entry.version, count.to_string(), "round {round}");
            assert_eq!(entry.meta["n"].as_u64(), Some(count), "round {round}");
        }
    }
}
