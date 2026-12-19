//! The document data of the workspace's files under `.kition/data/` (Kit UI
//! protocol capability `kdm-state`): each document's last written state and its
//! checkpoints, under the file id the index gives the file.
//!
//! ```text
//! .kition/data/
//!   .gitignore                 keeps the store out of the workspace's Git history
//!   index.json                 workspace paths to file ids
//!   index.lock                 held while the index changes, by any process (`lock::FileLock`)
//!   store.lock                 the store's one writer (`lock`)
//!   <fileId>/                  one document (`entry`, `blobs`, `history`)
//! ```
//!
//! `checkpoints` serves the history to kits (Kit UI protocol section 7m);
//! `compare` compares two of a document's states for the version history;
//! `migrate` moves the store of an older Kition (`.kition/docs/`) here once;
//! `recognize` gives a file renamed or moved outside Kition its document back
//! by the content hash each entry's `meta.json` records (document-data
//! standard section 6).
//! Where the person was in a document (its view state, section 7n) is not
//! kept here but in the app's own data: see `super::viewstate`.
//!
//! The store is local to this machine and holds user data: deleting it never
//! loses document text (the workspace file is the document), but it loses the
//! version history, the object ids that links and checkpoints name, and the
//! comment threads of files whose format has no place for comments (`.md`,
//! `.html`, `.dxf`, ...) and of people who may only comment, which live here
//! alone. It is not a cache. Reads and writes of one document, and of the index,
//! are serialised; only the Kition that holds the store lock writes.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub mod blobs;
pub mod checkpoints;
pub mod compare;
pub mod entry;
pub mod history;
pub mod lock;
pub mod migrate;
pub mod recognize;

pub use entry::{ENTRY_DAMAGED, Entry, Write, Written};
pub use history::{Checkpoint, CheckpointInput};
pub use lock::{STORE_READ_ONLY, StoreLock, StoreLocks};

use super::files::{check_expected_root, ensure_initialized};
use super::guarded::GuardedWrites;
use super::safety::{assert_safe, invalid, join_relative, normalize_relative, write_atomically};
use crate::request::Request;

/// The error a guarded index write fails with when the index changed since
/// the version the renderer expected.
pub const INDEX_CONFLICT: &str = "DOCUMENT_INDEX_CONFLICT";

const STORE_DIR: &str = ".kition/data";
const INDEX_FILE: &str = "index.json";
const INDEX_LOCK: &str = "index.lock";
const GITIGNORE_FILE: &str = ".gitignore";
const GITIGNORE: &str = "*\n!.gitignore\n";
const INDEX_FORMAT: u64 = 1;
const MAX_FILE_ID_LEN: usize = 128;

/// Whether this Kition may write the store (it holds the store lock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Writer,
    ReadOnly,
}

impl Access {
    pub fn of(lock: &StoreLock) -> Self {
        if lock.is_writer() {
            Self::Writer
        } else {
            Self::ReadOnly
        }
    }

    fn check(self) -> io::Result<()> {
        match self {
            Self::Writer => Ok(()),
            Self::ReadOnly => Err(io::Error::other(STORE_READ_ONLY)),
        }
    }
}

/// The path-to-file-id index and the version a guarded write must name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    pub entries: BTreeMap<String, String>,
    pub version: Option<String>,
}

/// A file id (the store's key for a document): accepts
/// `^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$`.
pub fn validate_file_id(file_id: &str) -> io::Result<()> {
    let bytes = file_id.as_bytes();
    let valid = !bytes.is_empty()
        && bytes.len() <= MAX_FILE_ID_LEN
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(invalid("invalid document id"))
    }
}

/// The folder name of a document: its id, with `:` (not allowed in Windows
/// file names) written as `%3A`.
fn entry_folder_name(file_id: &str) -> String {
    file_id.replace(':', "%3A")
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn store_dir(root: &Path) -> PathBuf {
    join_relative(root, STORE_DIR)
}

fn entry_dir(root: &Path, file_id: &str) -> io::Result<PathBuf> {
    validate_file_id(file_id)?;
    Ok(store_dir(root).join(entry_folder_name(file_id)))
}

fn index_path(root: &Path) -> PathBuf {
    store_dir(root).join(INDEX_FILE)
}

/// Reads a file inside the workspace, or `None` when it does not exist.
fn read_confined(root: &Path, path: &Path) -> io::Result<Option<Vec<u8>>> {
    assert_safe(root, path, true)?;
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Creates `.kition/data/` inside the workspace, with the `.gitignore` that
/// keeps it local, and returns it.
fn ensure_store(root: &Path) -> io::Result<PathBuf> {
    let dir = store_dir(root);
    assert_safe(root, &dir, true)?;
    fs::create_dir_all(&dir)?;
    assert_safe(root, &dir, false)?;
    let gitignore = dir.join(GITIGNORE_FILE);
    match fs::symlink_metadata(&gitignore) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            write_atomically(&gitignore, GITIGNORE.as_bytes())?;
        }
        Err(error) => return Err(error),
    }
    Ok(dir)
}

fn check_meta(file_id: &str, meta: &Value) -> io::Result<()> {
    let Some(object) = meta.as_object() else {
        return Err(invalid("document store meta must be an object"));
    };
    if object.get("fileId").and_then(Value::as_str) != Some(file_id) {
        return Err(invalid("document store meta names another document"));
    }
    Ok(())
}

/// Reads `file_id`'s stored state, or `None` when there is none or it is of
/// another layout; `ENTRY_DAMAGED` when it does not read.
pub fn read_entry(root: &Path, locks: &GuardedWrites, file_id: &str) -> io::Result<Option<Entry>> {
    let dir = entry_dir(root, file_id)?;
    locks.exclusive(&dir, || entry::read(root, &dir, file_id))
}

/// `file_id`'s comments part alone, read without its state (document-data
/// standard D5), for a reader whose [`read_entry`] answers `ENTRY_DAMAGED`:
/// `None` for no comments.
pub fn read_comments(
    root: &Path,
    locks: &GuardedWrites,
    file_id: &str,
) -> io::Result<Option<Vec<u8>>> {
    let dir = entry_dir(root, file_id)?;
    locks.exclusive(&dir, || entry::read_comments_only(root, &dir, file_id))
}

/// A state write and the checkpoint asked with it.
pub struct Save<'a> {
    pub write: Write<'a>,
    pub checkpoint: Option<CheckpointInput>,
}

#[derive(Debug)]
pub struct Saved {
    pub written: Written,
    /// The checkpoint recorded (or the newest one, at the same version);
    /// `None` when none was asked or the state is too large for it.
    pub checkpoint: Option<Checkpoint>,
}

/// Removes the blob and state files that neither the stored state nor a
/// checkpoint names.
pub(super) fn collect(root: &Path, dir: &Path, file_id: &str) -> io::Result<()> {
    let mut keep = history::blob_records(root, dir)?;
    keep.extend(entry::blob_records(root, dir, file_id)?);
    blobs::collect_garbage(root, dir, keep.iter())
}

pub fn write_entry(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    file_id: &str,
    save: Save<'_>,
) -> io::Result<Saved> {
    let dir = entry_dir(root, file_id)?;
    check_meta(file_id, save.write.meta)?;
    history::check_version(save.write.version)?;
    if let Some(input) = &save.checkpoint {
        history::check_input(input)?;
    }
    access.check()?;
    locks.exclusive(&dir, || {
        ensure_store(root)?;
        // Data of another format is kept aside, so the document saves anew.
        entry::set_aside(root, &dir, file_id)?;
        // A history this Kition cannot read is never replaced (nor its states collected).
        history::check_writable(root, &dir)?;
        let written = entry::write(root, &dir, file_id, &save.write)?;
        let checkpoint = match save.checkpoint {
            Some(input) => history::record(
                root,
                &dir,
                input,
                history::State {
                    snapshot: save.write.snapshot,
                    version: &written.version,
                    blobs: written.blobs.clone(),
                },
            )?,
            None => None,
        };
        collect(root, &dir, file_id)?;
        Ok(Saved {
            written,
            checkpoint,
        })
    })
}

pub fn delete_entry(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    file_id: &str,
) -> io::Result<()> {
    let dir = entry_dir(root, file_id)?;
    access.check()?;
    locks.exclusive(&dir, || {
        assert_safe(root, &dir, true)?;
        match fs::remove_dir_all(&dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    })
}

/// Gives `file_id`, an entry with no history yet, the checkpoints it came with
/// (`history::receive`); how many were kept.
pub fn receive_history(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    file_id: &str,
    history: &[u8],
    states: &BTreeMap<String, Vec<u8>>,
) -> io::Result<usize> {
    let dir = entry_dir(root, file_id)?;
    access.check()?;
    locks.exclusive(&dir, || {
        ensure_store(root)?;
        let kept = history::receive(root, &dir, history, states)?;
        collect(root, &dir, file_id)?;
        Ok(kept)
    })
}

/// The document's checkpoints, newest first.
pub fn read_history(
    root: &Path,
    locks: &GuardedWrites,
    file_id: &str,
) -> io::Result<Vec<Checkpoint>> {
    let dir = entry_dir(root, file_id)?;
    locks.exclusive(&dir, || history::list(root, &dir))
}

/// A stored index path is a normalized workspace path.
fn is_index_path(path: &str) -> bool {
    normalize_relative(path, false).is_ok_and(|normalized| normalized == path)
}

/// The error of an index that does not read: it is left as it is, neither
/// read as empty nor written over, so its bindings are never lost (document-data
/// plan A5); the person is told, and deleting it is the way out.
fn index_damaged(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{}: the document index {what}; it is left as it is (delete {STORE_DIR}/{INDEX_FILE} to start a new one)",
            entry::ENTRY_DAMAGED
        ),
    )
}

/// The index's entries; unreadable entries are left out. An index that does
/// not read, or of another format, is an error (`index_damaged`).
fn parse_index(bytes: &[u8]) -> io::Result<BTreeMap<String, String>> {
    let stored =
        serde_json::from_slice::<Value>(bytes).map_err(|_| index_damaged("does not read"))?;
    if stored.get("format").and_then(Value::as_u64) != Some(INDEX_FORMAT) {
        return Err(index_damaged("is of another format"));
    }
    let Some(entries) = stored.get("entries").and_then(Value::as_object) else {
        return Err(index_damaged("has no entries"));
    };
    Ok(entries
        .iter()
        .filter_map(|(path, file_id)| {
            let file_id = file_id.as_str()?;
            (is_index_path(path) && validate_file_id(file_id).is_ok())
                .then(|| (path.clone(), file_id.to_owned()))
        })
        .collect())
}

/// The index; unreadable entries are left out, and the version is the hash of
/// the file. An index that does not read is an error (`index_damaged`).
pub fn read_index(root: &Path, locks: &GuardedWrites) -> io::Result<Index> {
    let path = index_path(root);
    locks.exclusive(&path, || {
        Ok(match read_confined(root, &path)? {
            None => Index::default(),
            Some(bytes) => Index {
                entries: parse_index(&bytes)?,
                version: Some(sha256_hex(&bytes)),
            },
        })
    })
}

/// Runs `work` on the index while this process (`locks`) and every other one
/// (`index.lock`, which kition-sdk's store takes too) leave it alone.
pub(super) fn with_index_lock<T>(
    root: &Path,
    locks: &GuardedWrites,
    work: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let path = index_path(root);
    locks.exclusive(&path, || {
        let dir = ensure_store(root)?;
        let _lock = lock::FileLock::acquire(root, &dir.join(INDEX_LOCK))?;
        work(&path)
    })
}

/// Replaces the index when it is still at `expected_version` (`None`: no index
/// yet) and returns the new version.
pub fn write_index(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    entries: &BTreeMap<String, String>,
    expected_version: Option<&str>,
) -> io::Result<String> {
    for (path, file_id) in entries {
        if !is_index_path(path) {
            return Err(invalid("invalid document path in the document index"));
        }
        validate_file_id(file_id)?;
    }
    access.check()?;
    let mut bytes =
        serde_json::to_vec_pretty(&json!({ "format": INDEX_FORMAT, "entries": entries }))
            .map_err(io::Error::other)?;
    bytes.push(b'\n');
    with_index_lock(root, locks, |path| {
        let current = read_confined(root, path)?;
        // Never written over: what does not read may be the only record of
        // which file is which document.
        if let Some(current) = &current {
            parse_index(current)?;
        }
        if current.map(|current| sha256_hex(&current)).as_deref() != expected_version {
            return Err(io::Error::other(INDEX_CONFLICT));
        }
        write_atomically(path, &bytes)?;
        Ok(sha256_hex(&bytes))
    })
}

// --- Renderer requests --------------------------------------------------

fn prepare(root: &Path, request: &Request) -> io::Result<()> {
    ensure_initialized(root)?;
    check_expected_root(root, request)
}

fn decode(request: &Request, key: &str, what: &str) -> io::Result<Option<Vec<u8>>> {
    match request.value(key).filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => BASE64
            .decode(value.as_str().unwrap_or_default().trim())
            .map(Some)
            .map_err(|_| invalid(format!("document store {what} is not base64"))),
    }
}

fn checkpoint_input(value: &Value) -> io::Result<CheckpointInput> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let Some(origin) = text("origin") else {
        return Err(invalid("a checkpoint needs an origin"));
    };
    Ok(CheckpointInput {
        origin,
        author: text("author"),
        label: text("label"),
        description: text("description"),
        time: value.get("time").and_then(Value::as_u64),
    })
}

/// `{ file_id, expected_root? }` to `null`, or `{ meta, snapshot_base64,
/// version, blobs_base64?, comments_json? }`, `comments_json` the comments
/// part stored with the state (UI-R8), as written.
pub fn read_entry_request(
    root: &Path,
    locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    Ok(match read_entry(root, locks, &request.str("file_id"))? {
        None => Value::Null,
        Some(entry) => {
            let mut payload = json!({
                "meta": entry.meta,
                "snapshot_base64": BASE64.encode(&entry.snapshot),
                "version": entry.version,
            });
            if let Some(blobs) = entry.blobs {
                payload["blobs_base64"] = Value::String(BASE64.encode(blobs));
            }
            if let Some(comments) = entry.comments {
                payload["comments_json"] =
                    Value::String(String::from_utf8(comments).map_err(|_| {
                        io::Error::other(format!(
                            "{}: the comments part is not UTF-8",
                            entry::ENTRY_DAMAGED
                        ))
                    })?);
            }
            payload
        }
    })
}

/// `{ file_id, expected_root? }` to `{ comments_json }`, the comments part
/// stored for `file_id` read without its state (standard D5: a kit whose
/// stored state does not read opens from the file and these comments), or
/// `{ comments_json: null }` for none.
pub fn read_comments_request(
    root: &Path,
    locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let comments = match read_comments(root, locks, &request.str("file_id"))? {
        None => Value::Null,
        Some(comments) => Value::String(String::from_utf8(comments).map_err(|_| {
            io::Error::other(format!(
                "{}: the comments part is not UTF-8",
                entry::ENTRY_DAMAGED
            ))
        })?),
    };
    Ok(json!({ "comments_json": comments }))
}

/// `{ file_id, meta, snapshot_base64, version, blobs_base64?, comments_json?,
/// checkpoint?: { origin, author?, label?, description? }, expected_root? }`
/// to `{ version, checkpoint? }`, the checkpoint as a kit sees it (Kit UI
/// protocol `host/kdmStateWrite`). `version` is the version the snapshot
/// holds, as the writer names it (base64 of the kit's bytes); the store keeps
/// it as it is. `comments_json` is the comments part (`kition-comments/1`),
/// committed with the state; absent or `null` deletes the stored one (UI-R8).
pub fn write_entry_request(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let meta = request.value("meta").cloned().unwrap_or(Value::Null);
    let Some(snapshot) = decode(request, "snapshot_base64", "snapshot")? else {
        return Err(invalid("a document store write carries a snapshot"));
    };
    let blobs = decode(request, "blobs_base64", "blobs")?;
    let comments = match request.value("comments_json") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.as_bytes()),
        Some(_) => return Err(invalid("a document store comments part is JSON text")),
    };
    let Some(version) = request
        .value("version")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Err(invalid(
            "a document store write names the version its snapshot holds",
        ));
    };
    let checkpoint = match request.value("checkpoint").filter(|value| !value.is_null()) {
        Some(value) => Some(checkpoint_input(value)?),
        None => None,
    };
    let saved = write_entry(
        root,
        locks,
        access,
        &request.str("file_id"),
        Save {
            write: Write {
                meta: &meta,
                snapshot: &snapshot,
                version: &version,
                blobs: blobs.as_deref(),
                comments,
            },
            checkpoint,
        },
    )?;
    let mut answer = json!({ "version": saved.written.version });
    if let Some(checkpoint) = &saved.checkpoint {
        answer["checkpoint"] = checkpoints::kit_checkpoint_json(checkpoint);
    }
    Ok(answer)
}

/// `{ file_id, expected_root? }`.
pub fn delete_entry_request(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    delete_entry(root, locks, access, &request.str("file_id"))?;
    Ok(Value::Null)
}

/// `{ file_id, expected_root? }` to `{ checkpoints }`, newest first, each as a
/// kit sees it.
pub fn read_history_request(
    root: &Path,
    locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let checkpoints = read_history(root, locks, &request.str("file_id"))?;
    Ok(
        json!({ "checkpoints": checkpoints.iter().map(checkpoints::kit_checkpoint_json).collect::<Vec<_>>() }),
    )
}

/// `{ expected_root? }` to `{ entries, version }`.
pub fn read_index_request(
    root: &Path,
    locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let index = read_index(root, locks)?;
    Ok(json!({ "entries": index.entries, "version": index.version }))
}

/// `{ entries, expected_version, expected_root? }` to `{ version }`.
pub fn write_index_request(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let Some(raw) = request.value("entries").and_then(Value::as_object) else {
        return Err(invalid("document index entries must be an object"));
    };
    let entries = raw
        .iter()
        .map(|(path, file_id)| match file_id.as_str() {
            Some(file_id) => Ok((path.clone(), file_id.to_owned())),
            None => Err(invalid("document index entries map paths to file ids")),
        })
        .collect::<io::Result<BTreeMap<_, _>>>()?;
    let expected = request.exact_string("expected_version");
    let version = write_index(root, locks, access, &entries, expected.as_deref())?;
    Ok(json!({ "version": version }))
}

#[cfg(test)]
mod tests;
