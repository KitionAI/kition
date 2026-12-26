// Copied from kition-sdk crates/kition-document-store/src/recognize.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Recognising a file renamed, moved, or restored outside Kition by its content (document-data
//! standard section 6, plan I1 and C5), the way Kition Desktop's store does, so a gateway or
//! headless host gives such a file its document back too.
//!
//! Each write records in the entry's manifest (`meta.json`, field `file`) the SHA-256 and size of
//! the workspace file the entry is bound to (the meta's `path`), as of that write
//! ([`bound_file`]). A write that keeps the previous write's path and stamp (`fileStamp`) keeps the
//! recorded hash only while the file still has that stamp ([`file_stamp`]); otherwise (another
//! path, another stamp, no stamp, or the file changed since, as when a headless save rewrites only
//! the comments over an editor's KDM state) the file is hashed again.
//!
//! When a workspace path has no index entry ([`recognize`]), before the host gives the file a new
//! id: the entries no existing file holds (every index path naming them is gone) whose recorded
//! file has the same size and hash as this file are candidates. One: the index binds this path to
//! it (and forgets its old paths); several: the one written last; none: the file is a new
//! document. An entry whose path still exists is never a candidate: a file with the same content as
//! a live document is a copy, and a copy is a new document (I1). Of two copies of a file renamed
//! away, the first one asked about gets the document back, the other is new (C5).
//!
//! The file is hashed (streaming) only when a candidate has its size.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::entry::{Found, Stored, read_manifest};
use crate::safety::{assert_safe, join_relative};
use crate::{normalize_relative, now_ms};

const READ_CHUNK: usize = 64 * 1024;

/// The workspace file an entry was bound to as of its last write: the hash and size of its
/// content, and when the write was (milliseconds since the epoch). Kition Desktop records the same.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundFile {
    pub sha256: String,
    pub size: u64,
    pub written: u64,
}

/// A workspace file's version stamp: its size and modification time to the nanosecond, as
/// `kition serve` gives it (the file's `ETag`) and its editors record it as a KDM state's
/// `fileStamp`.
pub fn file_stamp(metadata: &fs::Metadata) -> String {
    let modified = metadata.modified().ok().and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |since| since.as_nanos());
    format!("\"{:x}-{modified:x}\"", metadata.len())
}

/// The hash and size of the file at `path`, read in chunks.
pub(crate) fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; READ_CHUNK];
    let mut size = 0u64;
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((hex::encode(hasher.finalize()), size))
}

/// The workspace file at `path` when it is a regular file inside the workspace.
pub(crate) fn workspace_file(root: &Path, path: &str) -> Option<PathBuf> {
    let normalized = normalize_relative(path).ok()?;
    let absolute = assert_safe(root, &join_relative(root, &normalized), false).ok()?;
    fs::metadata(&absolute).is_ok_and(|metadata| metadata.is_file()).then_some(absolute)
}

/// What a write records about the file `meta` names (`meta.path`): the hash of `previous`, the
/// entry's last write, when that named the same path and the same, non-empty file stamp and the
/// file still has that stamp; otherwise the file's hash now. `None` when the meta names no file or
/// it cannot be read (the write goes on without one; the document is then recognised by its path
/// only).
pub(crate) fn bound_file(root: &Path, meta: &Value, previous: Option<&Stored>) -> Option<BoundFile> {
    let text = |meta: &Value, key: &str| meta.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned);
    let path = text(meta, "path")?;
    let absolute = workspace_file(root, &path)?;
    let written = now_ms();
    if let Some(previous) = previous
        && let Some(file) = &previous.file
        && text(&previous.meta, "path").as_deref() == Some(path.as_str())
        && let Some(stamp) = text(meta, "fileStamp")
        && text(&previous.meta, "fileStamp").as_deref() == Some(stamp.as_str())
        && fs::metadata(&absolute).is_ok_and(|metadata| file_stamp(&metadata) == stamp)
    {
        return Some(BoundFile { written, ..file.clone() });
    }
    hash_file(&absolute).ok().map(|(sha256, size)| BoundFile { sha256, size, written })
}

/// The ids no existing file holds: every index path naming them is gone.
fn orphans(root: &Path, entries: &BTreeMap<String, String>) -> BTreeSet<String> {
    let mut live = BTreeSet::new();
    let mut gone = BTreeSet::new();
    for (path, file_id) in entries {
        if fs::metadata(join_relative(root, path)).is_ok_and(|metadata| metadata.is_file()) {
            live.insert(file_id.clone());
        } else {
            gone.insert(file_id.clone());
        }
    }
    gone.retain(|file_id| !live.contains(file_id));
    gone
}

/// The file `file_id`'s manifest records, or `None` (no entry, none recorded, another format).
fn recorded_file(root: &Path, dir: &Path, file_id: &str) -> Option<BoundFile> {
    match read_manifest(root, dir, file_id).ok()? {
        Found::Current(manifest) => manifest.current.file,
        _ => None,
    }
}

/// Of `entries` (the index), the id whose recorded file is the content of `absolute` and that no
/// existing file holds (see the module); `None`: the file is a new document. `entry_dir` names a
/// document's folder.
pub(crate) fn recognize(
    root: &Path,
    entries: &BTreeMap<String, String>,
    absolute: &Path,
    entry_dir: impl Fn(&str) -> Option<PathBuf>,
) -> io::Result<Option<String>> {
    let size = fs::metadata(absolute)?.len();
    let candidates: Vec<(String, BoundFile)> = orphans(root, entries)
        .into_iter()
        .filter_map(|file_id| {
            let file = recorded_file(root, &entry_dir(&file_id)?, &file_id)?;
            (file.size == size).then_some((file_id, file))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }
    let (sha256, size) = hash_file(absolute)?;
    Ok(candidates
        .into_iter()
        .filter(|(_, file)| file.sha256 == sha256 && file.size == size)
        .max_by(|(a_id, a), (b_id, b)| a.written.cmp(&b.written).then(b_id.cmp(a_id)))
        .map(|(file_id, _)| file_id))
}
