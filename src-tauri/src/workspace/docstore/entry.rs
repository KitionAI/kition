//! One document's stored state (format 3):
//!
//! ```text
//! <fileId>/meta.json        the manifest: the renderer's meta, the state's hash, its version, its blobs,
//!                           and the bound file's content hash and size (`recognize`)
//! <fileId>/state.bin        the last written snapshot, opaque bytes, replaced whole
//! <fileId>/comments.json    the comments part (`kition-comments/1`), written with the state
//! <fileId>/blobs/<sha256>   a kit KDM state's blobs (see `blobs`)
//! <fileId>/history.json     the checkpoints (see `history`)
//! <fileId>/states/<sha256>  each checkpoint's snapshot, the same bytes once
//! ```
//!
//! A write replaces the state and the comments part together, as one commit
//! (Kit UI protocol UI-R8, document-data standard section 5), in the format of
//! kition-sdk's `kition-document-store`: the new comments are first staged in
//! `comments.json.next`, the manifest names the new state and comments as
//! `pending`, then `state.bin` is renamed into place, then the staged comments,
//! then the manifest names them. A read takes the state the manifest names
//! (current or pending) with the comments of that same write, from
//! `comments.json` or, when the write stopped between the two renames, from
//! `comments.json.next`. So a crash at any point leaves a state and comments
//! that read as one of the written versions, never new comments with an old
//! state. The store never reads the snapshot's bytes: they are the kit's (Kit
//! UI protocol section 7), and `version` is the opaque version the writer says
//! they hold. The comments part is public JSON: a write checks it
//! (`kition_kdm::comments_part::parse`) and refuses one that does not read,
//! storing nothing; a write without one deletes the stored one.
//!
//! A write first finishes the write before it when that one stopped after
//! renaming its state (its pending state is in place: the manifest names it
//! current, its staged comments go into place), or drops it when it stopped
//! before (`settle`), so a second write that stops never leaves a state the
//! manifest no longer names.
//!
//! A state, blobs, or comments the manifest names but the folder does not hold
//! (missing, or other bytes) are damage (`ENTRY_DAMAGED`), not "no entry":
//! the comments part may be the only copy of the document's comments (a
//! format with no place for them), and the state its object ids and history,
//! so the kit is told instead of opening without them, and a write over a
//! damaged entry is refused instead of replacing it.
//!
//! The store never deletes what it cannot read (document-data plan A5): a
//! folder whose manifest is not this format (an older layout, a newer
//! Kition's) reads as no entry and is left as it is; one whose manifest does
//! not read (a damaged file) is damage (`ENTRY_DAMAGED`), for reads and writes
//! alike, so a copy sent never leaves its comments out silently. A save over a
//! manifest of another format first sets that folder's data aside, whole, in
//! `<fileId>.format-<n>/` beside it (`set_aside`: never deleted, logged), so
//! the document keeps saving its state, comments, and history; `write` itself
//! still refuses one (`ENTRY_OTHER_FORMAT`). A write over a manifest that does
//! not read is refused (`ENTRY_DAMAGED`), so the person is told that this
//! document's data is not kept (document-data standard D18); deleting the
//! entry is the way out. A save into a folder with no manifest but a state or
//! comments (a first write that stopped before naming them, a manifest
//! deleted) sets those aside in `<fileId>.unlisted/` first, so a new entry is
//! never written over them.
//!
//! The comments part reads without the state (standard D5,
//! `read_comments_only`): the comments the manifest names, whatever
//! `state.bin` holds; with no manifest that reads, a `comments.json` that
//! reads as a comments part. A kit whose stored state is damaged then opens
//! from the file and these comments.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::blobs::{self, BlobRecord};
use super::recognize::{BoundFile, bound_file};
use super::{check_meta, ensure_store, read_confined, sha256_hex};
use crate::workspace::safety::{assert_safe, invalid, write_atomically};

pub(super) const META_FILE: &str = "meta.json";
pub(super) const STATE_FILE: &str = "state.bin";
pub(super) const COMMENTS_FILE: &str = "comments.json";
/// The comments of a write in flight, renamed to `comments.json` after the state.
pub(super) const COMMENTS_NEXT: &str = "comments.json.next";
pub(super) const FORMAT: u64 = 3;
/// The error a write fails with when the folder holds a manifest of another format.
pub const ENTRY_OTHER_FORMAT: &str = "DOCUMENT_ENTRY_OTHER_FORMAT";
/// The error a write fails with when the folder's manifest does not read.
pub const ENTRY_DAMAGED: &str = "DOCUMENT_STORE_DAMAGED";

/// A file the manifest names: its hash and size.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecord {
    pub sha256: String,
    pub size: u64,
}

impl FileRecord {
    pub(super) fn of(bytes: &[u8]) -> Self {
        Self {
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
        }
    }

    fn matches(&self, bytes: &[u8]) -> bool {
        self.size == bytes.len() as u64 && self.sha256 == sha256_hex(bytes)
    }
}

/// A stored state: what `state.bin` holds and what goes with it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Stored {
    pub meta: Value,
    /// `state.bin`; none: a comments part stored alone, before any state
    /// (standard D5, as kition-sdk's store writes it for a document made from
    /// a template whose comments were kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<FileRecord>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blobs: Option<BlobRecord>,
    /// The comments part written with the state; none: the document has no comments part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<FileRecord>,
    /// The workspace file the state is bound to, as of this write: its
    /// content's hash and size, so a file renamed outside Kition is
    /// recognised (`recognize`). None: it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<BoundFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub format: u64,
    #[serde(flatten)]
    pub current: Stored,
    /// A write in flight: the state about to be renamed into place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Stored>,
}

/// One stored document: the renderer's meta, the snapshot, the version it
/// holds, a kit KDM state's blob bundle, and the comments part written with it
/// (`comments.json`, JSON bytes as written).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub meta: Value,
    pub snapshot: Vec<u8>,
    pub version: String,
    pub blobs: Option<Vec<u8>>,
    pub comments: Option<Vec<u8>>,
}

pub struct Write<'a> {
    pub meta: &'a Value,
    pub snapshot: &'a [u8],
    /// The version `snapshot` holds, as the writer names it.
    pub version: &'a str,
    pub blobs: Option<&'a [u8]>,
    /// The comments part (`kition-comments/1` JSON), written in the same
    /// commit; `None` deletes the stored one.
    pub comments: Option<&'a [u8]>,
}

/// What a write answers: the stored version and the blobs it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub version: String,
    pub blobs: Option<BlobRecord>,
}

fn parse_manifest(file_id: &str, bytes: &[u8]) -> Option<Manifest> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value.get("format").and_then(Value::as_u64) != Some(FORMAT) {
        return None;
    }
    let manifest: Manifest = serde_json::from_value(value).ok()?;
    check_meta(file_id, &manifest.current.meta).ok()?;
    Some(manifest)
}

/// The manifest of a format-3 entry, or `None` (no entry, another layout, or
/// a damaged manifest).
pub(super) fn read_manifest(
    root: &Path,
    dir: &Path,
    file_id: &str,
) -> io::Result<Option<Manifest>> {
    Ok(
        read_confined(root, &dir.join(META_FILE))?
            .and_then(|bytes| parse_manifest(file_id, &bytes)),
    )
}

fn write_manifest(root: &Path, dir: &Path, manifest: &Manifest) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let path = dir.join(META_FILE);
    assert_safe(root, &path, true)?;
    write_atomically(&path, &bytes)
}

/// The error of an entry whose manifest names what the folder does not hold.
fn damaged(file_id: &str, what: &str) -> io::Error {
    io::Error::other(format!(
        "{ENTRY_DAMAGED}: the stored data of {file_id}: {what}; it is left as it is"
    ))
}

/// Whether `record` names `snapshot`: the same bytes, or no state named and
/// none there (a comments part stored alone).
fn names_state(record: Option<&FileRecord>, snapshot: Option<&[u8]>) -> bool {
    match (record, snapshot) {
        (Some(record), Some(bytes)) => record.matches(bytes),
        (None, None) => true,
        _ => false,
    }
}

/// The state in `dir` (none for a comments part stored alone) and what of
/// `manifest` names it: the current state, or the pending one of a write that
/// stopped after its rename (`true`).
fn state_in_place(
    root: &Path,
    dir: &Path,
    file_id: &str,
    manifest: &Manifest,
) -> io::Result<(Option<Vec<u8>>, bool)> {
    let snapshot = read_confined(root, &dir.join(STATE_FILE))?;
    let pending = manifest
        .pending
        .as_ref()
        .filter(|pending| names_state(pending.state.as_ref(), snapshot.as_deref()));
    match (
        names_state(manifest.current.state.as_ref(), snapshot.as_deref()),
        pending,
    ) {
        // A write of the same state (a commenter's): the pending one once its
        // comments are in place.
        (true, Some(pending)) => {
            let placed = pending
                .comments
                .as_ref()
                .is_none_or(|record| read_comments(root, dir, record).is_some());
            Ok((snapshot, placed))
        }
        (true, None) => Ok((snapshot, false)),
        (false, Some(_)) => Ok((snapshot, true)),
        (false, None) if snapshot.is_none() => Err(damaged(file_id, "the state is missing")),
        (false, None) => Err(damaged(
            file_id,
            "the state is not the one the manifest names",
        )),
    }
}

/// Reads the entry in `dir`: `None` when there is none, it is of another
/// layout, or it is a comments part stored alone (which `read_comments_only`
/// reads); `ENTRY_DAMAGED` when its manifest does not read, or its state,
/// blobs, or comments are missing or not the ones its manifest names. Callers
/// serialise access to the entry.
pub(super) fn read(root: &Path, dir: &Path, file_id: &str) -> io::Result<Option<Entry>> {
    let manifest = match current_manifest(root, dir, file_id) {
        Ok(Some(manifest)) => manifest,
        Ok(None) => return Ok(None),
        // Another layout is left as it is (a save sets it aside).
        Err(error) if error.to_string().starts_with(ENTRY_OTHER_FORMAT) => return Ok(None),
        Err(error) => return Err(error),
    };
    let (snapshot, pending) = state_in_place(root, dir, file_id, &manifest)?;
    let stored = match (pending, manifest.pending) {
        (true, Some(pending)) => pending,
        _ => manifest.current,
    };
    let blobs = match &stored.blobs {
        None => None,
        Some(record) => Some(
            blobs::load(root, dir, record)?
                .ok_or_else(|| damaged(file_id, "a blob is missing or damaged"))?,
        ),
    };
    let comments =
        match &stored.comments {
            None => None,
            Some(record) => Some(read_comments(root, dir, record).ok_or_else(|| {
                damaged(file_id, "the comments are not the ones the manifest names")
            })?),
        };
    let Some(snapshot) = snapshot else {
        return Ok(None);
    };
    Ok(Some(Entry {
        meta: stored.meta,
        snapshot,
        version: stored.version,
        blobs,
        comments,
    }))
}

/// The comments part of the entry in `dir` alone, for a kit whose stored
/// state does not read (standard D5: it opens from the file and these
/// comments): the comments the manifest names (its current write's, else its
/// pending one's), whatever `state.bin` holds; when the manifest does not read
/// or there is none, a `comments.json` (or a staged one) that reads as a
/// comments part. `None`: no comments, or the folder is of another layout.
/// `ENTRY_DAMAGED` when the comments the manifest names are not there, or the
/// part found does not read. Callers serialise access to the entry.
pub(super) fn read_comments_only(
    root: &Path,
    dir: &Path,
    file_id: &str,
) -> io::Result<Option<Vec<u8>>> {
    match current_manifest(root, dir, file_id) {
        Ok(Some(manifest)) => {
            let records: Vec<FileRecord> = [Some(manifest.current), manifest.pending]
                .into_iter()
                .flatten()
                .filter_map(|stored| stored.comments)
                .collect();
            if records.is_empty() {
                return Ok(None);
            }
            return records
                .iter()
                .find_map(|record| read_comments(root, dir, record))
                .map(Some)
                .ok_or_else(|| {
                    damaged(file_id, "the comments are not the ones the manifest names")
                });
        }
        Ok(None) => {}
        Err(error) if error.to_string().starts_with(ENTRY_OTHER_FORMAT) => return Ok(None),
        Err(error) if error.to_string().starts_with(ENTRY_DAMAGED) => {}
        Err(error) => return Err(error),
    }
    for name in [COMMENTS_FILE, COMMENTS_NEXT] {
        if let Some(bytes) = read_confined(root, &dir.join(name))? {
            return check_comments(file_id, &bytes)
                .map(|()| Some(bytes))
                .map_err(|error| damaged(file_id, &error.to_string()));
        }
    }
    Ok(None)
}

/// The comments `record` names: `comments.json`, or the staged comments of a
/// write that stopped after renaming its state.
fn read_comments(root: &Path, dir: &Path, record: &FileRecord) -> Option<Vec<u8>> {
    [COMMENTS_FILE, COMMENTS_NEXT]
        .into_iter()
        .filter_map(|name| read_confined(root, &dir.join(name)).ok().flatten())
        .find(|bytes| record.matches(bytes))
}

/// The manifest in `dir`, `None` when there is none; refuses (and leaves as it
/// is) a manifest of another format or one that does not read.
fn current_manifest(root: &Path, dir: &Path, file_id: &str) -> io::Result<Option<Manifest>> {
    let Some(bytes) = read_confined(root, &dir.join(META_FILE))? else {
        return Ok(None);
    };
    if let Some(manifest) = parse_manifest(file_id, &bytes) {
        return Ok(Some(manifest));
    }
    let format = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|value| value.get("format").and_then(Value::as_u64));
    Err(io::Error::other(match format {
        Some(format) if format != FORMAT => format!(
            "{ENTRY_OTHER_FORMAT}: the stored state of {file_id} is of format {format}; it is left as it is"
        ),
        _ => format!(
            "{ENTRY_DAMAGED}: the stored state of {file_id} does not read; it is left as it is"
        ),
    }))
}

/// What a document folder holds that is not its stored state: the drafts an
/// agent keeps there (kition-sdk's store), which stay with the document.
const NOT_STATE: [&str; 2] = ["drafts", "drafts.lock"];

/// Before a save: when `dir`'s manifest is of another format (an older
/// layout, a newer Kition's), moves what the folder holds but drafts to the
/// first `<folder>.format-<n>[.<k>]` beside it that holds no manifest (one a
/// stopped move left is finished), the manifest last, so the save writes a new
/// entry and the old data is kept; when there is no manifest, the state and
/// comments the folder holds (`set_aside_unlisted`). Answers where it went. A
/// manifest that does not read is left in place (the write refuses it).
/// Callers serialise access to the entry.
pub(super) fn set_aside(
    root: &Path,
    dir: &Path,
    file_id: &str,
) -> io::Result<Option<std::path::PathBuf>> {
    let Some(bytes) = read_confined(root, &dir.join(META_FILE))? else {
        return set_aside_unlisted(root, dir, file_id);
    };
    let format = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|value| value.get("format").and_then(Value::as_u64));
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
    eprintln!(
        "document data: the stored data of {file_id} is of format {format}; it is kept in {} and the document saves anew",
        kept.display()
    );
    Ok(Some(kept))
}

/// The files a folder with no manifest holds that a new entry would write
/// over: a state and comments no manifest names (a first write that stopped
/// before naming them, a manifest deleted).
const UNLISTED: [&str; 3] = [STATE_FILE, COMMENTS_FILE, COMMENTS_NEXT];

/// Before a save into a folder with no manifest: moves the `UNLISTED` files it
/// holds to the first `<folder>.unlisted[.<k>]` beside it that does not exist
/// yet (never deleted, logged), so the new entry is not written over them;
/// its comments still read there as a comments part. The blobs and history
/// stay (a history names its own states). Callers serialise access to the
/// entry.
fn set_aside_unlisted(
    root: &Path,
    dir: &Path,
    file_id: &str,
) -> io::Result<Option<std::path::PathBuf>> {
    let items: Vec<&str> = UNLISTED
        .into_iter()
        .filter(|name| fs::symlink_metadata(dir.join(name)).is_ok())
        .collect();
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

/// Puts the comments `record` names in `comments.json` (the staged copy of a
/// write that stopped after renaming its state goes into place), or removes
/// it and any staged copy when `record` is none. `ENTRY_DAMAGED` when neither
/// holds them.
fn place_comments(
    root: &Path,
    dir: &Path,
    file_id: &str,
    record: Option<&FileRecord>,
) -> io::Result<()> {
    let comments_path = dir.join(COMMENTS_FILE);
    let next_path = dir.join(COMMENTS_NEXT);
    assert_safe(root, &comments_path, true)?;
    assert_safe(root, &next_path, true)?;
    let remove = |path: &Path| match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    let Some(record) = record else {
        remove(&comments_path)?;
        return remove(&next_path);
    };
    if read_confined(root, &comments_path)?.is_some_and(|bytes| record.matches(&bytes)) {
        return remove(&next_path);
    }
    if read_confined(root, &next_path)?.is_some_and(|bytes| record.matches(&bytes)) {
        return fs::rename(&next_path, &comments_path);
    }
    Err(damaged(
        file_id,
        "the comments are not the ones the manifest names",
    ))
}

/// Before a write: finishes the write `manifest` names as pending when it
/// stopped after renaming its state (it becomes the current one), drops it
/// when it stopped before, and checks that the entry reads whole, so a write
/// never replaces what it could not read (`ENTRY_DAMAGED`). Answers the
/// manifest with nothing pending.
pub(super) fn settle(
    root: &Path,
    dir: &Path,
    file_id: &str,
    mut manifest: Manifest,
) -> io::Result<Manifest> {
    let (_, pending) = state_in_place(root, dir, file_id, &manifest)?;
    let stopped = manifest.pending.take();
    let had_pending = stopped.is_some();
    if let (true, Some(stopped)) = (pending, stopped) {
        manifest.current = stopped;
    }
    if let Some(record) = &manifest.current.blobs
        && blobs::load(root, dir, record)?.is_none()
    {
        return Err(damaged(file_id, "a blob is missing or damaged"));
    }
    place_comments(root, dir, file_id, manifest.current.comments.as_ref())?;
    if had_pending {
        write_manifest(root, dir, &manifest)?;
    }
    Ok(manifest)
}

/// Writes a state (see `Write`). Callers serialise access to the entry.
pub(super) fn write(
    root: &Path,
    dir: &Path,
    file_id: &str,
    input: &Write<'_>,
) -> io::Result<Written> {
    check_meta(file_id, input.meta)?;
    ensure_store(root)?;
    assert_safe(root, dir, true)?;
    if let Some(comments) = input.comments {
        check_comments(file_id, comments)?;
    }
    let current = match current_manifest(root, dir, file_id)? {
        Some(manifest) => Some(settle(root, dir, file_id, manifest)?),
        None => None,
    };
    fs::create_dir_all(dir)?;
    let blobs = match input.blobs {
        Some(bundle) => Some(blobs::store(root, dir, bundle)?),
        None => None,
    };
    let next_path = dir.join(COMMENTS_NEXT);
    assert_safe(root, &next_path, true)?;
    if let Some(comments) = input.comments {
        // Staged before the manifest names it, so a read of the pending
        // write finds it.
        write_atomically(&next_path, comments)?;
    }
    let next = Stored {
        meta: input.meta.clone(),
        state: Some(FileRecord::of(input.snapshot)),
        version: input.version.to_owned(),
        blobs,
        comments: input.comments.map(FileRecord::of),
        file: bound_file(
            root,
            input.meta,
            current.as_ref().map(|manifest| &manifest.current),
        ),
    };
    if let Some(mut manifest) = current {
        // Named before the rename, so the state is never one the manifest
        // does not know.
        manifest.pending = Some(next.clone());
        write_manifest(root, dir, &manifest)?;
    }
    let state_path = dir.join(STATE_FILE);
    assert_safe(root, &state_path, true)?;
    write_atomically(&state_path, input.snapshot)?;
    let comments_path = dir.join(COMMENTS_FILE);
    assert_safe(root, &comments_path, true)?;
    if input.comments.is_some() {
        fs::rename(&next_path, &comments_path)?;
    } else {
        for stale in [&comments_path, &next_path] {
            match fs::remove_file(stale) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    let manifest = Manifest {
        format: FORMAT,
        current: next,
        pending: None,
    };
    write_manifest(root, dir, &manifest)?;
    Ok(Written {
        version: manifest.current.version,
        blobs: manifest.current.blobs,
    })
}

/// Checks a comments part with kition-sdk's parser (`kition-comments/1`: the
/// format, ids, anchors, mentions against their body, the sizes).
pub(super) fn check_comments(file_id: &str, comments: &[u8]) -> io::Result<()> {
    kition_kdm::comments_part::parse(comments)
        .map(|_| ())
        .map_err(|why| invalid(format!("the comments part of {file_id}: {why}")))
}

/// The blobs the stored state names, so they survive a collection.
pub(super) fn blob_records(root: &Path, dir: &Path, file_id: &str) -> io::Result<Vec<BlobRecord>> {
    Ok(read_manifest(root, dir, file_id)?
        .map(|manifest| {
            [Some(manifest.current), manifest.pending]
                .into_iter()
                .flatten()
                .filter_map(|stored| stored.blobs)
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    const DOC: &str = "doc-1";

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("workspace");
        ok(fs::create_dir_all(&root));
        let dir = root.join(".kition/data").join(DOC);
        (temp, root, dir)
    }

    fn meta(n: u64) -> Value {
        json!({ "fileId": DOC, "kit": "kit.test", "path": "a.test", "n": n })
    }

    fn put(root: &Path, dir: &Path, n: u64, bytes: &[u8], version: &str) -> Written {
        ok(write(
            root,
            dir,
            DOC,
            &Write {
                meta: &meta(n),
                snapshot: bytes,
                version,
                blobs: None,
                comments: None,
            },
        ))
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn replaces_the_state_whole() {
        let (_temp, root, dir) = setup();
        assert_eq!(put(&root, &dir, 1, b"one", "v1").version, "v1");
        put(&root, &dir, 2, b"two", "v2");
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (
                entry.meta,
                entry.snapshot,
                entry.version,
                entry.blobs,
                entry.comments
            ),
            (meta(2), b"two".to_vec(), "v2".to_owned(), None, None)
        );
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
    }

    #[test]
    fn reads_a_write_that_stopped_at_any_step() {
        let (_temp, root, dir) = setup();
        put(&root, &dir, 1, b"one", "v1");
        let before = ok(fs::read(dir.join(META_FILE)));
        // Step 1 done: the manifest names the pending state; the old one is still in place.
        let mut manifest =
            ok(read_manifest(&root, &dir, DOC)).unwrap_or_else(|| panic!("no manifest"));
        manifest.pending = Some(Stored {
            meta: meta(2),
            state: Some(FileRecord::of(b"two")),
            version: "v2".into(),
            blobs: None,
            comments: None,
            file: None,
        });
        ok(write_manifest(&root, &dir, &manifest));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.version),
            (b"one".to_vec(), "v1".into())
        );
        // Step 2 done: the new state is in place, the manifest not yet rewritten.
        ok(fs::write(dir.join(STATE_FILE), b"two"));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.version, entry.meta),
            (b"two".to_vec(), "v2".into(), meta(2))
        );
        // A state the manifest does not know (no pending) is damage: it is
        // neither read as no entry nor written over.
        ok(fs::write(dir.join(META_FILE), &before));
        assert!(is_damaged(read(&root, &dir, DOC)));
        let files = contents(&dir);
        assert!(is_damaged(try_put(&root, &dir, 3, b"three", None)));
        assert_eq!(contents(&dir), files);
    }

    fn is_damaged<T>(result: io::Result<T>) -> bool {
        result
            .err()
            .is_some_and(|error| error.to_string().starts_with(ENTRY_DAMAGED))
    }

    fn try_put(
        root: &Path,
        dir: &Path,
        n: u64,
        bytes: &[u8],
        comments: Option<&[u8]>,
    ) -> io::Result<Written> {
        write(
            root,
            dir,
            DOC,
            &Write {
                meta: &meta(n),
                snapshot: bytes,
                version: &n.to_string(),
                blobs: None,
                comments,
            },
        )
    }

    /// Each file of the folder (blobs too) and its bytes.
    fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        for name in names(dir) {
            let path = dir.join(&name);
            if path.is_dir() {
                files.extend(
                    contents(&path)
                        .into_iter()
                        .map(|(inner, bytes)| (format!("{name}/{inner}"), bytes)),
                );
            } else {
                files.push((name, ok(fs::read(&path))));
            }
        }
        files
    }

    /// A missing state is damage too, read and written alike.
    #[test]
    fn a_missing_state_is_damage() {
        let (_temp, root, dir) = setup();
        put(&root, &dir, 1, b"one", "v1");
        ok(fs::remove_file(dir.join(STATE_FILE)));
        assert!(is_damaged(read(&root, &dir, DOC)));
        let files = contents(&dir);
        assert!(is_damaged(try_put(&root, &dir, 2, b"two", None)));
        assert_eq!(contents(&dir), files);
    }

    #[test]
    fn leaves_another_layout_and_refuses_to_write_over_it() {
        let (_temp, root, dir) = setup();
        ok(fs::create_dir_all(dir.join("changes")));
        let old = json!({ "format": 2, "meta": meta(1), "snapshot": { "sha256": sha256_hex(b"s"), "size": 1, "seq": 1 } });
        ok(fs::write(dir.join(META_FILE), old.to_string()));
        ok(fs::write(dir.join("snapshot.bin"), b"s"));
        ok(fs::write(dir.join("changes/2.bin"), b"c"));
        ok(fs::write(
            dir.join("history.json"),
            b"{\"format\":1,\"checkpoints\":[{\"id\":\"x\"}]}",
        ));
        let before = names(&dir);
        assert_eq!(ok(read(&root, &dir, DOC)), None);
        let refused = write(
            &root,
            &dir,
            DOC,
            &Write {
                meta: &meta(2),
                snapshot: b"new",
                version: "v",
                blobs: None,
                comments: None,
            },
        );
        assert!(
            refused
                .err()
                .is_some_and(|error| error.to_string().starts_with(ENTRY_OTHER_FORMAT))
        );
        assert_eq!(names(&dir), before);
        assert_eq!(
            ok(fs::read(dir.join(META_FILE))),
            old.to_string().into_bytes()
        );
        // A manifest that does not read is left too.
        ok(fs::write(dir.join(META_FILE), b"garbage"));
        let refused = write(
            &root,
            &dir,
            DOC,
            &Write {
                meta: &meta(2),
                snapshot: b"new",
                version: "v",
                blobs: None,
                comments: None,
            },
        );
        assert!(
            refused
                .err()
                .is_some_and(|error| error.to_string().starts_with(ENTRY_DAMAGED))
        );
        assert_eq!(ok(fs::read(dir.join(META_FILE))), b"garbage".to_vec());
    }

    #[test]
    fn a_missing_blob_is_damage() {
        let (_temp, root, dir) = setup();
        let bundle = blobs::bundle(&[b"pixels"]);
        let written = ok(write(
            &root,
            &dir,
            DOC,
            &Write {
                meta: &meta(1),
                snapshot: b"s",
                version: "v",
                blobs: Some(&bundle),
                comments: None,
            },
        ));
        assert!(written.blobs.is_some());
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(entry.blobs, Some(bundle));
        ok(fs::remove_dir_all(dir.join(blobs::BLOBS_DIR)));
        assert!(is_damaged(read(&root, &dir, DOC)));
        // A write keeps it as it is: no comments part, blobs, or state go.
        let files = contents(&dir);
        assert!(is_damaged(try_put(&root, &dir, 2, b"two", None)));
        assert_eq!(contents(&dir), files);
    }

    fn comments(sha: char) -> Vec<u8> {
        let sha: String = std::iter::repeat_n(sha, 64).collect();
        json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": sha }, "threads": [
            { "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Why?" }] }
        ] })
        .to_string()
        .into_bytes()
    }

    /// Standard D5: the comments read without the state, the ones the
    /// manifest names; with no manifest that reads, a `comments.json` that
    /// reads as a part; nothing of another layout.
    #[test]
    fn the_comments_read_without_the_state() {
        let (_temp, root, dir) = setup();
        let (first, second) = (comments('a'), comments('b'));
        put_with(&root, &dir, 1, b"one", Some(&first));
        ok(fs::write(dir.join(STATE_FILE), b"not the state"));
        assert!(
            is_damaged(read(&root, &dir, DOC)),
            "the state is not the one named"
        );
        assert_eq!(
            ok(read_comments_only(&root, &dir, DOC)),
            Some(first.clone())
        );
        ok(fs::remove_file(dir.join(STATE_FILE)));
        assert_eq!(
            ok(read_comments_only(&root, &dir, DOC)),
            Some(first.clone())
        );
        // Comments the manifest does not name are damage while it reads.
        ok(fs::write(dir.join(COMMENTS_FILE), &second));
        assert!(is_damaged(read_comments_only(&root, &dir, DOC)));
        // A manifest that does not read is damage for a whole read; its
        // comments.json still reads as a part.
        ok(fs::write(dir.join(META_FILE), b"{ not json"));
        assert!(is_damaged(read(&root, &dir, DOC)));
        assert_eq!(
            ok(read_comments_only(&root, &dir, DOC)),
            Some(second.clone())
        );
        ok(fs::remove_file(dir.join(META_FILE)));
        assert_eq!(ok(read_comments_only(&root, &dir, DOC)), Some(second));
        ok(fs::write(dir.join(COMMENTS_FILE), b"{}"));
        assert!(
            is_damaged(read_comments_only(&root, &dir, DOC)),
            "not a comments part"
        );
        ok(fs::write(
            dir.join(META_FILE),
            json!({ "format": FORMAT + 1 }).to_string(),
        ));
        assert_eq!(
            ok(read_comments_only(&root, &dir, DOC)),
            None,
            "another layout"
        );
    }

    /// A comments part stored alone, as kition-sdk's store writes it (a
    /// manifest naming the part and no state, standard D5): no entry, its
    /// comments read, and the first state write takes the folder over.
    #[test]
    fn a_comments_part_stored_alone_reads_and_a_state_write_takes_it_over() {
        let (_temp, root, dir) = setup();
        let part = comments('a');
        ok(fs::create_dir_all(&dir));
        ok(fs::write(dir.join(COMMENTS_FILE), &part));
        let manifest = json!({ "format": FORMAT, "meta": meta(1), "version": "", "comments": FileRecord::of(&part) });
        ok(fs::write(dir.join(META_FILE), manifest.to_string()));
        assert_eq!(ok(read(&root, &dir, DOC)), None, "no state: no entry");
        assert_eq!(ok(read_comments_only(&root, &dir, DOC)), Some(part.clone()));
        // Its comments missing is damage, as for a state's.
        ok(fs::rename(dir.join(COMMENTS_FILE), dir.join("moved")));
        assert!(is_damaged(read(&root, &dir, DOC)));
        ok(fs::rename(dir.join("moved"), dir.join(COMMENTS_FILE)));
        put_with(&root, &dir, 2, b"two", Some(&part));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.comments),
            (b"two".to_vec(), Some(part))
        );
    }

    /// A save into a folder with no manifest keeps the state and comments it
    /// finds there aside, each time in a new folder, instead of writing over
    /// them.
    #[test]
    fn a_state_no_manifest_names_is_set_aside_not_written_over() {
        let (_temp, root, dir) = setup();
        let old = comments('a');
        ok(fs::create_dir_all(dir.join("drafts")));
        ok(fs::write(dir.join(STATE_FILE), b"orphan"));
        ok(fs::write(dir.join(COMMENTS_FILE), &old));
        let kept = ok(set_aside(&root, &dir, DOC)).unwrap_or_else(|| panic!("nothing set aside"));
        assert_eq!(kept, dir.with_file_name(format!("{DOC}.unlisted")));
        assert_eq!(ok(fs::read(kept.join(STATE_FILE))), b"orphan".to_vec());
        assert_eq!(ok(fs::read(kept.join(COMMENTS_FILE))), old);
        assert_eq!(names(&dir), vec!["drafts".to_owned()], "the drafts stay");
        assert_eq!(ok(read_comments_only(&root, &kept, DOC)), Some(old.clone()));
        assert_eq!(
            ok(set_aside(&root, &dir, DOC)),
            None,
            "nothing left to keep"
        );
        ok(fs::write(dir.join(COMMENTS_FILE), comments('b')));
        let again = ok(set_aside(&root, &dir, DOC)).unwrap_or_else(|| panic!("nothing set aside"));
        assert_eq!(again, dir.with_file_name(format!("{DOC}.unlisted.2")));
        assert_eq!(ok(fs::read(kept.join(COMMENTS_FILE))), old);
        // An entry with a manifest is not touched.
        put(&root, &dir, 1, b"one", "v1");
        assert_eq!(ok(set_aside(&root, &dir, DOC)), None);
        assert_eq!(ok(fs::read(dir.join(STATE_FILE))), b"one".to_vec());
    }

    fn put_with(root: &Path, dir: &Path, n: u64, bytes: &[u8], comments: Option<&[u8]>) {
        ok(write(
            root,
            dir,
            DOC,
            &Write {
                meta: &meta(n),
                snapshot: bytes,
                version: &n.to_string(),
                blobs: None,
                comments,
            },
        ));
    }

    /// The comments part is written and read with its state, and a write
    /// without one deletes it.
    #[test]
    fn keeps_the_comments_with_the_state() {
        let (_temp, root, dir) = setup();
        let first = comments('a');
        put_with(&root, &dir, 1, b"one", Some(&first));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.comments),
            (b"one".to_vec(), Some(first))
        );
        assert_eq!(names(&dir), vec![COMMENTS_FILE, META_FILE, STATE_FILE]);
        put_with(&root, &dir, 2, b"two", None);
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(entry.comments, None);
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
        // A part that does not read is refused, and nothing is written.
        let refused = write(
            &root,
            &dir,
            DOC,
            &Write {
                meta: &meta(3),
                snapshot: b"three",
                version: "3",
                blobs: None,
                comments: Some(b"{}"),
            },
        );
        assert!(refused.is_err());
        assert_eq!(
            ok(read(&root, &dir, DOC)).map(|entry| entry.version),
            Some("2".to_owned())
        );
        assert_eq!(names(&dir), vec![META_FILE, STATE_FILE]);
    }

    /// A write that stopped between renaming its state and its comments reads
    /// as that write whole; one that stopped before renaming its state reads
    /// as the write before, comments included.
    #[test]
    fn never_reads_new_comments_with_an_old_state() {
        let (_temp, root, dir) = setup();
        let (old, new) = (comments('a'), comments('b'));
        put_with(&root, &dir, 1, b"one", Some(&old));
        let mut pending =
            ok(read_manifest(&root, &dir, DOC)).unwrap_or_else(|| panic!("no manifest"));
        pending.pending = Some(Stored {
            meta: meta(2),
            state: Some(FileRecord::of(b"two")),
            version: "2".into(),
            blobs: None,
            comments: Some(FileRecord::of(&new)),
            file: None,
        });
        ok(fs::write(dir.join(COMMENTS_NEXT), &new));
        ok(write_manifest(&root, &dir, &pending));
        // Before the state's rename: the old write, its own comments.
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.comments),
            (b"one".to_vec(), Some(old.clone()))
        );
        // After the state's rename, before the comments': the new write, the
        // staged comments.
        ok(fs::write(dir.join(STATE_FILE), b"two"));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.comments),
            (b"two".to_vec(), Some(new.clone()))
        );
        // Comments that are neither the staged nor the named ones are damage,
        // and a write without comments does not delete the ones left.
        ok(fs::remove_file(dir.join(COMMENTS_NEXT)));
        assert!(is_damaged(read(&root, &dir, DOC)));
        let files = contents(&dir);
        assert!(is_damaged(try_put(&root, &dir, 3, b"three", None)));
        assert_eq!(contents(&dir), files);
    }

    /// A write that stopped after renaming its state is finished by the next
    /// write before that one starts, so a second write that stops too leaves
    /// the first one readable, its comments with it.
    #[test]
    fn finishes_a_stopped_write_before_the_next() {
        let (_temp, root, dir) = setup();
        let (a, b, c) = (comments('a'), comments('b'), comments('c'));
        put_with(&root, &dir, 1, b"one", Some(&a));
        // Write 2 stopped after renaming its state, before its comments.
        let mut manifest =
            ok(read_manifest(&root, &dir, DOC)).unwrap_or_else(|| panic!("no manifest"));
        manifest.pending = Some(Stored {
            meta: meta(2),
            state: Some(FileRecord::of(b"two")),
            version: "2".into(),
            blobs: None,
            comments: Some(FileRecord::of(&b)),
            file: None,
        });
        ok(fs::write(dir.join(COMMENTS_NEXT), &b));
        ok(write_manifest(&root, &dir, &manifest));
        ok(fs::write(dir.join(STATE_FILE), b"two"));
        // Write 3 settles it first: write 2 is current, its comments in place.
        let settled = ok(settle(&root, &dir, DOC, manifest));
        assert_eq!(
            (settled.current.version.as_str(), settled.pending.is_none()),
            ("2", true)
        );
        assert_eq!(ok(fs::read(dir.join(COMMENTS_FILE))), b);
        assert!(!dir.join(COMMENTS_NEXT).exists());
        // Write 3 then stops after naming its state pending.
        let mut stopped = settled;
        stopped.pending = Some(Stored {
            meta: meta(3),
            state: Some(FileRecord::of(b"three")),
            version: "3".into(),
            blobs: None,
            comments: Some(FileRecord::of(&c)),
            file: None,
        });
        ok(fs::write(dir.join(COMMENTS_NEXT), &c));
        ok(write_manifest(&root, &dir, &stopped));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.version, entry.comments),
            (b"two".to_vec(), "2".to_owned(), Some(b.clone()))
        );
        // A whole write after both.
        put_with(&root, &dir, 4, b"four", Some(&c));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.snapshot, entry.comments),
            (b"four".to_vec(), Some(c))
        );
        assert_eq!(names(&dir), vec![COMMENTS_FILE, META_FILE, STATE_FILE]);
    }

    /// A write of the same state (a commenter's) that stopped after renaming
    /// its comments reads as that write, not as damage.
    #[test]
    fn reads_a_stopped_comments_only_write() {
        let (_temp, root, dir) = setup();
        let (a, b) = (comments('a'), comments('b'));
        put_with(&root, &dir, 1, b"one", Some(&a));
        let mut manifest =
            ok(read_manifest(&root, &dir, DOC)).unwrap_or_else(|| panic!("no manifest"));
        manifest.pending = Some(Stored {
            meta: meta(2),
            state: Some(FileRecord::of(b"one")),
            version: "2".into(),
            blobs: None,
            comments: Some(FileRecord::of(&b)),
            file: None,
        });
        ok(write_manifest(&root, &dir, &manifest));
        ok(fs::write(dir.join(COMMENTS_FILE), &b));
        let entry = ok(read(&root, &dir, DOC)).unwrap_or_else(|| panic!("no entry"));
        assert_eq!(
            (entry.version, entry.comments),
            ("2".to_owned(), Some(b.clone()))
        );
        put_with(&root, &dir, 3, b"three", None);
        assert!(ok(read(&root, &dir, DOC)).is_some_and(|entry| entry.comments.is_none()));
    }

    /// The child of `survives_being_killed_mid_write`: goes on from the
    /// stored `c1;...c<k>;`, writing `c1;...c<n>;` for ever, after announcing
    /// its first write.
    #[test]
    #[ignore = "run by survives_being_killed_mid_write"]
    fn crash_child() {
        let Ok(base) = std::env::var("KITION_DOCSTORE_CRASH_ROOT") else {
            return;
        };
        let root = PathBuf::from(base);
        let dir = root.join(".kition/data").join(DOC);
        let mut text = ok(read(&root, &dir, DOC))
            .map(|entry| String::from_utf8(entry.snapshot).unwrap_or_default())
            .unwrap_or_default();
        let start = text.matches(';').count() as u64 + 1;
        for n in start..u64::MAX {
            text.push_str(&format!("c{n};"));
            put(&root, &dir, n, text.as_bytes(), &n.to_string());
            if n == start {
                println!("KITION-CRASH-READY");
            }
        }
    }

    /// Kills a writer at random points, then the next writer started on what
    /// it left, and checks after each that the store reads as one of the
    /// versions written, whole, never older than the one read before.
    #[test]
    fn survives_being_killed_mid_write() {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        for round in 0..4u64 {
            let (_temp, root, dir) = setup();
            let mut last = 0;
            for kill in 0..3u64 {
                let count = kill_a_writer(&exe, &root, &dir, 5 + (round * 3 + kill) * 13);
                assert!(count >= last, "round {round}, kill {kill}");
                last = count;
            }
        }
    }

    /// Runs `crash_child` on `root` until `after_ms` past its first write,
    /// kills it, and checks what it left; answers how many writes it holds.
    fn kill_a_writer(exe: &Path, root: &Path, dir: &Path, after_ms: u64) -> u64 {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let mut child = ok(Command::new(exe)
            .args([
                "--exact",
                "workspace::docstore::entry::tests::crash_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("KITION_DOCSTORE_CRASH_ROOT", root)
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
        std::thread::sleep(std::time::Duration::from_millis(after_ms));
        ok(child.kill());
        ok(child.wait());
        let entry = ok(read(root, dir, DOC))
            .unwrap_or_else(|| panic!("after {after_ms} ms: the store reads as no entry"));
        let text = String::from_utf8(entry.snapshot).unwrap_or_default();
        let count = text.matches(';').count() as u64;
        let expected: String = (1..=count).map(|n| format!("c{n};")).collect();
        assert_eq!(text, expected, "after {after_ms} ms");
        assert!(count >= 1, "after {after_ms} ms");
        assert_eq!(entry.version, count.to_string(), "after {after_ms} ms");
        assert_eq!(entry.meta["n"].as_u64(), Some(count), "after {after_ms} ms");
        count
    }
}
