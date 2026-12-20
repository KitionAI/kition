// Copied from kition-sdk crates/kition-document-store/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A workspace's document data (document-data standard, section 2): what belongs to one document
//! and its file cannot hold, one folder per document, keyed by the file's id.
//!
//! ```text
//! <workspace>/.kition/data/
//!   .gitignore               keeps the store out of the workspace's Git history
//!   index.json               workspace path -> fileId (`{ "format": 1, "entries": { path: fileId } }`)
//!   index.lock               held while the index changes (`lock::FileLock`)
//!   store.lock               the one writer of the host's parts (`lock::StoreLock`)
//!   <fileId>/                one document (`:` written `%3A`)
//!     meta.json              the manifest (format 3): the writer's meta, the state's hash and version,
//!                            the bound file's content hash and size (`recognize`)
//!     state.bin              the KDM state's snapshot, opaque bytes
//!     comments.json          the comments part (`kition-comments/1`), written with `state.bin`
//!     blobs/<sha256>         the KDM state's blobs
//!     history.json           the checkpoints (format 2)
//!     states/<sha256>        each checkpoint's snapshot, the same bytes once
//!     drafts/                an agent's draft of the document (written by `kition-kits`)
//!     drafts.lock            held while the draft changes
//! ```
//!
//! The formats are Kition Desktop's (its `.kition/docs/` store), so a Desktop store moves here by
//! renaming the folder. A file's id is a random UUID the index gives it the first time a host
//! needs one; it stays with the file when the file is renamed or moved (the host updates the
//! index, or, when the file moved outside Kition, the store recognises its content:
//! [`DocumentStore::recognize`]) and a copy gets its own.
//!
//! Who writes what: the process holding `store.lock` writes `meta.json`, `state.bin`,
//! `comments.json`, `blobs/`, `history.json` and `states/` ([`Access::Writer`]); any process may add
//! to the index and keep a document's drafts, under the short locks `index.lock` and `drafts.lock`, so an agent without an
//! editor works beside Kition Desktop. See [`lock`].
//!
//! The store holds user data (comments of files that have no place for them, version history,
//! drafts) and never deletes what it cannot read: a read that fails is an error
//! ([`STORE_DAMAGED`], [`ENTRY_OTHER_FORMAT`]) for the caller to tell the person about
//! (standard D18), not an empty store. A save over a document's data of another format keeps that
//! data aside in `<fileId>.format-<n>/` and writes anew (a state and comments no manifest names, in
//! `<fileId>.unlisted/`); damaged data is not written over. The comments part reads without the
//! state ([`DocumentStore::read_comments`], standard D5).
//!
//! The workspace's attachment store, `.kition/objects/sha256/`, is [`ObjectStore`].

#![forbid(unsafe_code)]

mod blobs;
mod entry;
mod history;
pub mod lock;
pub mod objects;
mod recognize;
mod safety;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub use blobs::BlobRecord;
pub use entry::{Entry, FORMAT as MANIFEST_FORMAT, Write, Written};
pub use history::{
    CHECKPOINT_NOT_FOUND, CHECKPOINT_READ_ONLY, CHECKPOINT_TOO_LONG, Checkpoint, CheckpointInput, Edit, HISTORY_FORMAT, KIT_ORIGIN, MAX_CHECKPOINTS,
    MAX_LABELLED_CHECKPOINTS, Page,
};
pub use lock::{FileLock, STORE_BUSY, STORE_READ_ONLY, StoreLock};
pub use objects::ObjectStore;
pub use recognize::{BoundFile, file_stamp};
pub use safety::normalize_relative;

use safety::{assert_safe, invalid, join_relative, read_confined, remove_folder, write_atomically};

/// The store's folder in the workspace.
pub const DATA_DIR: &str = ".kition/data";
/// The folder of a document's drafts, in its folder.
pub const DRAFTS_DIR: &str = "drafts";
/// The stores this one replaced, deleted when a host opens a workspace that still has them
/// ([`remove_replaced`]): `kition gateway`'s KDM states by path hash, and the headless drafts by
/// path hash (owner decision D-1, 2026-12-18: not moved).
pub const REPLACED: [&str; 2] = [".kition/replicas", ".kition/drafts"];
/// The format of `index.json`.
pub const INDEX_FORMAT: u64 = 1;
/// A guarded index write found the index changed since the version it expected.
pub const INDEX_CONFLICT: &str = "DOCUMENT_INDEX_CONFLICT";
/// Something the store holds does not read (an error of kind `InvalidData`).
pub const STORE_DAMAGED: &str = "DOCUMENT_STORE_DAMAGED";
/// A document's stored state or history is of a format this store does not write; it is left in
/// place and not written over (a save sets it aside first, [`DocumentStore::write_entry`]).
pub const ENTRY_OTHER_FORMAT: &str = "DOCUMENT_ENTRY_OTHER_FORMAT";
/// The most checkpoints one page lists (Kit UI protocol `CHECKPOINT_LIST_LIMIT`).
pub const LIST_LIMIT: usize = 200;

const INDEX_FILE: &str = "index.json";
const INDEX_LOCK: &str = "index.lock";
pub(crate) const DRAFTS_LOCK: &str = "drafts.lock";
const GITIGNORE_FILE: &str = ".gitignore";
const GITIGNORE: &str = "*\n!.gitignore\n";
const MAX_FILE_ID_LEN: usize = 128;

/// Whether this process may write the host's parts (it holds the store lock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Writer,
    ReadOnly,
}

impl Access {
    pub fn of(lock: &StoreLock) -> Self {
        if lock.is_writer() { Self::Writer } else { Self::ReadOnly }
    }

    fn check(self) -> io::Result<()> {
        match self {
            Self::Writer => Ok(()),
            Self::ReadOnly => Err(io::Error::other(STORE_READ_ONLY)),
        }
    }
}

/// The path-to-file-id index and the version a guarded write names (the SHA-256 of the file;
/// `None`: no index yet).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    pub entries: BTreeMap<String, String>,
    pub version: Option<String>,
}

/// A state write and the checkpoint asked with it.
pub struct Save<'a> {
    pub write: Write<'a>,
    pub checkpoint: Option<CheckpointInput>,
}

#[derive(Debug)]
pub struct Saved {
    pub written: Written,
    /// The checkpoint recorded (or the newest one, at the same version); `None` when none was
    /// asked or the state is too large for it.
    pub checkpoint: Option<Checkpoint>,
}

/// A checkpoint's state: what it is, its snapshot, and its blob bundle (empty without blobs).
#[derive(Debug)]
pub struct CheckpointState {
    pub checkpoint: Checkpoint,
    pub snapshot: Vec<u8>,
    pub blobs: Vec<u8>,
}

/// Whether `error` says the store holds something that does not read.
pub fn is_damaged(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::InvalidData
}

pub(crate) fn damaged(what: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{STORE_DAMAGED}: {what}"))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default()
}

/// Accepts `^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$` (a UUID, or an id Kition Desktop gave).
pub fn validate_file_id(file_id: &str) -> io::Result<()> {
    let bytes = file_id.as_bytes();
    let valid = !bytes.is_empty()
        && bytes.len() <= MAX_FILE_ID_LEN
        && bytes[0].is_ascii_alphanumeric()
        && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-'));
    if valid { Ok(()) } else { Err(invalid("invalid file id")) }
}

/// The folder name of a document: its id, with `:` (not allowed in Windows file names) written
/// as `%3A`.
fn folder_name(file_id: &str) -> String {
    file_id.replace(':', "%3A")
}

pub(crate) fn store_dir(root: &Path) -> PathBuf {
    join_relative(root, DATA_DIR)
}

/// Creates `.kition/data/` inside the workspace, with the `.gitignore` that keeps it local, and
/// returns it.
pub(crate) fn ensure_store(root: &Path) -> io::Result<PathBuf> {
    let dir = store_dir(root);
    assert_safe(root, &dir, true)?;
    fs::create_dir_all(&dir)?;
    assert_safe(root, &dir, false)?;
    let gitignore = dir.join(GITIGNORE_FILE);
    match fs::symlink_metadata(&gitignore) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => write_atomically(&gitignore, GITIGNORE.as_bytes())?,
        Err(error) => return Err(error),
    }
    Ok(dir)
}

/// A writer's meta names the document it is written for.
pub(crate) fn check_meta(file_id: &str, meta: &Value) -> io::Result<()> {
    let Some(object) = meta.as_object() else {
        return Err(invalid("a document's meta is an object"));
    };
    if object.get("fileId").and_then(Value::as_str) != Some(file_id) {
        return Err(invalid("a document's meta names another file"));
    }
    Ok(())
}

/// A stored index path is a normalized workspace path.
fn is_index_path(path: &str) -> bool {
    normalize_relative(path).is_ok_and(|normalized| normalized == path)
}

/// The index's entries; unreadable entries are left out. An index that does not read, or of
/// another format, is an error.
fn parse_index(bytes: &[u8]) -> io::Result<BTreeMap<String, String>> {
    let stored: Value = serde_json::from_slice(bytes).map_err(|_| damaged("the document index does not read"))?;
    if stored.get("format").and_then(Value::as_u64) != Some(INDEX_FORMAT) {
        return Err(damaged("the document index is of another format"));
    }
    let entries = stored.get("entries").and_then(Value::as_object).ok_or_else(|| damaged("the document index has no entries"))?;
    Ok(entries
        .iter()
        .filter_map(|(path, file_id)| {
            let file_id = file_id.as_str()?;
            (is_index_path(path) && validate_file_id(file_id).is_ok()).then(|| (path.clone(), file_id.to_owned()))
        })
        .collect())
}

fn index_bytes(entries: &BTreeMap<String, String>) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(&json!({ "format": INDEX_FORMAT, "entries": entries })).map_err(io::Error::other)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Removes the stores this one replaced ([`REPLACED`]) from `root` and answers the ones it
/// removed, for the host to log.
pub fn remove_replaced(root: &Path) -> io::Result<Vec<&'static str>> {
    let mut removed = Vec::new();
    for relative in REPLACED {
        let dir = join_relative(root, relative);
        match fs::symlink_metadata(&dir) {
            Ok(_) => {
                remove_folder(root, &dir)?;
                removed.push(relative);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(removed)
}

/// Runs work on one path at a time within this process.
#[derive(Default)]
struct Guards {
    held: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
}

impl Guards {
    fn exclusive<T>(&self, path: &Path, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let lock = self.held.lock().unwrap_or_else(PoisonError::into_inner).entry(path.to_path_buf()).or_default().clone();
        let result = {
            let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            work()
        };
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.get(path).is_some_and(|current| Arc::ptr_eq(current, &lock) && Arc::strong_count(&lock) <= 2) {
            held.remove(path);
        }
        result
    }
}

/// One workspace's document data. Cloning shares the in-process serialisation.
#[derive(Clone)]
pub struct DocumentStore {
    root: PathBuf,
    guards: Arc<Guards>,
}

impl DocumentStore {
    /// The store of the workspace `root` (nothing is created until something is written).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), guards: Arc::default() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn index_path(&self) -> PathBuf {
        store_dir(&self.root).join(INDEX_FILE)
    }

    fn entry_dir(&self, file_id: &str) -> io::Result<PathBuf> {
        validate_file_id(file_id)?;
        Ok(store_dir(&self.root).join(folder_name(file_id)))
    }

    /// Runs `work` while this process and every other one leave the index alone.
    fn with_index<T>(&self, work: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        let path = self.index_path();
        self.guards.exclusive(&path, || {
            let dir = ensure_store(&self.root)?;
            let _lock = FileLock::acquire(&dir.join(INDEX_LOCK))?;
            work(&path)
        })
    }

    // --- The index ---------------------------------------------------------

    /// The index (empty before the first file got an id).
    pub fn read_index(&self) -> io::Result<Index> {
        let path = self.index_path();
        Ok(match read_confined(&self.root, &path)? {
            None => Index::default(),
            Some(bytes) => Index { entries: parse_index(&bytes)?, version: Some(sha256_hex(&bytes)) },
        })
    }

    /// The id of the workspace file `path`, if it has one.
    pub fn file_id(&self, path: &str) -> io::Result<Option<String>> {
        let path = normalize_relative(path)?;
        Ok(self.read_index()?.entries.remove(&path))
    }

    /// The id of the workspace file `path`, given now when it has none: the id of the document
    /// whose file went away with the same content ([`DocumentStore::recognize`]), else a new UUID.
    pub fn assign_file_id(&self, path: &str) -> io::Result<String> {
        let path = normalize_relative(path)?;
        if let Some(file_id) = self.read_index()?.entries.remove(&path) {
            return Ok(file_id);
        }
        self.with_index(|index| self.bind(index, &path, true))?.ok_or_else(|| io::Error::other("no file id was given"))
    }

    /// The id of the workspace file `path`: the index's, or the id of the document whose file was
    /// renamed, moved or restored outside Kition with the same content, now bound to `path` (its
    /// old paths forgotten); `None` when it is a new document. Kition Desktop's store recognises
    /// files the same way, from the same manifest field (document-data standard section 6).
    pub fn recognize(&self, path: &str) -> io::Result<Option<String>> {
        let path = normalize_relative(path)?;
        let mut entries = self.read_index()?.entries;
        if let Some(file_id) = entries.remove(&path) {
            return Ok(Some(file_id));
        }
        // No document has an id yet, so none can be recognised: reading writes nothing (an open in
        // a workspace without document data does not create `.kition/data/`).
        if entries.is_empty() || recognize::workspace_file(&self.root, &path).is_none() {
            return Ok(None);
        }
        self.with_index(|index| self.bind(index, &path, false))
    }

    /// Under the index lock: the index's id for `path`, or the recognised one bound now, or (with
    /// `mint`) a new UUID bound now.
    fn bind(&self, index: &Path, path: &str, mint: bool) -> io::Result<Option<String>> {
        let mut entries = match read_confined(&self.root, index)? {
            None => BTreeMap::new(),
            Some(bytes) => parse_index(&bytes)?,
        };
        if let Some(file_id) = entries.get(path) {
            return Ok(Some(file_id.clone()));
        }
        let recognised = match recognize::workspace_file(&self.root, path) {
            Some(absolute) => recognize::recognize(&self.root, &entries, &absolute, |file_id| self.entry_dir(file_id).ok())?,
            None => None,
        };
        let file_id = match recognised {
            Some(file_id) => {
                entries.retain(|_, bound| *bound != file_id);
                file_id
            }
            None if mint => uuid::Uuid::new_v4().to_string(),
            None => return Ok(None),
        };
        entries.insert(path.to_owned(), file_id.clone());
        write_atomically(index, &index_bytes(&entries)?)?;
        Ok(Some(file_id))
    }

    /// Replaces the index when it is still at `expected_version` (`None`: no index yet) and
    /// answers the new version; `INDEX_CONFLICT` when it changed.
    pub fn write_index(&self, entries: &BTreeMap<String, String>, expected_version: Option<&str>) -> io::Result<String> {
        for (path, file_id) in entries {
            if !is_index_path(path) {
                return Err(invalid("invalid document path in the document index"));
            }
            validate_file_id(file_id)?;
        }
        let bytes = index_bytes(entries)?;
        self.with_index(|index| {
            let current = read_confined(&self.root, index)?.map(|current| sha256_hex(&current));
            if current.as_deref() != expected_version {
                return Err(io::Error::other(INDEX_CONFLICT));
            }
            write_atomically(index, &bytes)?;
            Ok(sha256_hex(&bytes))
        })
    }

    // --- A document's KDM state ----------------------------------------------

    /// `file_id`'s stored state: `None` when there is none (or it is of another format, left in
    /// place); an error when it is damaged.
    pub fn read_entry(&self, file_id: &str) -> io::Result<Option<Entry>> {
        let dir = self.entry_dir(file_id)?;
        self.guards.exclusive(&dir, || entry::read(&self.root, &dir, file_id))
    }

    /// `file_id`'s comments part alone, read without its state (document-data standard D5): for a
    /// host whose [`DocumentStore::read_entry`] answers `STORE_DAMAGED` (a state missing or not the
    /// one the manifest names, a manifest that does not read), which then opens the document from
    /// its file and these comments. `None`: none that reads, or the data is of another format.
    pub fn read_comments(&self, file_id: &str) -> io::Result<Option<Vec<u8>>> {
        let dir = self.entry_dir(file_id)?;
        self.guards.exclusive(&dir, || entry::read_comments_only(&self.root, &dir, file_id))
    }

    /// Writes `file_id`'s state, and records the checkpoint asked with it, as the store's writer.
    pub fn write_entry(&self, access: Access, file_id: &str, save: Save<'_>) -> io::Result<Saved> {
        let dir = self.entry_dir(file_id)?;
        check_meta(file_id, save.write.meta)?;
        history::check_version(save.write.version)?;
        if let Some(input) = &save.checkpoint {
            history::check_input(input)?;
        }
        access.check()?;
        self.guards.exclusive(&dir, || {
            ensure_store(&self.root)?;
            // Data of another format, or a state and comments no manifest names, is kept aside,
            // so the document saves anew.
            entry::set_aside(&self.root, &dir, file_id)?;
            // A history that does not read is not written over, nor its blobs collected.
            history::check_readable(&self.root, &dir)?;
            let written = entry::write(&self.root, &dir, file_id, &save.write)?;
            let checkpoint = match save.checkpoint {
                Some(input) => history::record(
                    &self.root,
                    &dir,
                    input,
                    history::State { snapshot: save.write.snapshot, version: &written.version, blobs: written.blobs.clone() },
                )?,
                None => None,
            };
            self.collect(&dir, file_id)?;
            Ok(Saved { written, checkpoint })
        })
    }

    /// Writes `file_id`'s comments part alone, as the store's writer, for a document that has no
    /// state yet (standard D5): a new document of a format whose files hold no comments, made from a
    /// template whose comments were kept, before any editor saved a state for it. [`read_entry`]
    /// answers no entry for it and [`read_comments`] its part; the first state write keeps it unless
    /// it gives its own. A document that has a state refuses it (its comments go with the state).
    ///
    /// [`read_entry`]: DocumentStore::read_entry
    /// [`read_comments`]: DocumentStore::read_comments
    pub fn write_comments(&self, access: Access, file_id: &str, meta: &Value, comments: &[u8]) -> io::Result<()> {
        let dir = self.entry_dir(file_id)?;
        check_meta(file_id, meta)?;
        access.check()?;
        self.guards.exclusive(&dir, || {
            ensure_store(&self.root)?;
            entry::set_aside(&self.root, &dir, file_id)?;
            entry::write_comments(&self.root, &dir, file_id, meta, comments)
        })
    }

    /// Deletes everything `file_id`'s folder holds (its file was deleted, or the person chose to
    /// drop a damaged state), drafts included.
    pub fn delete_entry(&self, access: Access, file_id: &str) -> io::Result<()> {
        let dir = self.entry_dir(file_id)?;
        access.check()?;
        self.guards.exclusive(&dir, || {
            if !dir.is_dir() {
                return Ok(());
            }
            let _drafts = FileLock::acquire(&dir.join(DRAFTS_LOCK))?;
            remove_folder(&self.root, &dir)
        })
    }

    /// Removes the blob and state files that neither the stored state nor a checkpoint names.
    fn collect(&self, dir: &Path, file_id: &str) -> io::Result<()> {
        let mut keep = history::blob_records(&self.root, dir)?;
        keep.extend(entry::blob_records(&self.root, dir, file_id)?);
        blobs::collect_garbage(&self.root, dir, keep.iter())
    }

    // --- Checkpoints (Kit UI protocol capability `checkpoints`, section 7m) ---

    /// The document's checkpoints, newest first.
    pub fn history(&self, file_id: &str) -> io::Result<Vec<Checkpoint>> {
        let dir = self.entry_dir(file_id)?;
        self.guards.exclusive(&dir, || history::list(&self.root, &dir))
    }

    /// One page of the checkpoints, newest first, and whether older ones remain; an unknown
    /// `before` is `CHECKPOINT_NOT_FOUND`.
    pub fn checkpoints(&self, file_id: &str, page: &Page) -> io::Result<(Vec<Checkpoint>, bool)> {
        let dir = self.entry_dir(file_id)?;
        let page = Page { limit: page.limit.clamp(1, LIST_LIMIT), ..page.clone() };
        self.guards.exclusive(&dir, || history::list_page(&self.root, &dir, &page))
    }

    /// The checkpoint `id`.
    pub fn find_checkpoint(&self, file_id: &str, id: &str) -> io::Result<Option<Checkpoint>> {
        let dir = self.entry_dir(file_id)?;
        self.guards.exclusive(&dir, || history::find(&self.root, &dir, id))
    }

    /// Renames or redescribes the kit's checkpoint `id` (`CHECKPOINT_READ_ONLY` for another
    /// origin's).
    pub fn update_checkpoint(&self, access: Access, file_id: &str, id: &str, edit: Edit) -> io::Result<Checkpoint> {
        let dir = self.entry_dir(file_id)?;
        access.check()?;
        self.guards.exclusive(&dir, || {
            let updated = history::update(&self.root, &dir, id, edit)?;
            self.collect(&dir, file_id)?;
            Ok(updated)
        })
    }

    /// Deletes the kit's checkpoint `id`.
    pub fn delete_checkpoint(&self, access: Access, file_id: &str, id: &str) -> io::Result<()> {
        let dir = self.entry_dir(file_id)?;
        access.check()?;
        self.guards.exclusive(&dir, || {
            history::delete(&self.root, &dir, id)?;
            self.collect(&dir, file_id)
        })
    }

    /// The state the checkpoint `id` keeps; `CHECKPOINT_NOT_FOUND`, or `STORE_DAMAGED` when its
    /// snapshot or blobs are missing or damaged.
    pub fn read_checkpoint(&self, file_id: &str, id: &str) -> io::Result<CheckpointState> {
        let dir = self.entry_dir(file_id)?;
        self.guards.exclusive(&dir, || {
            let Some(checkpoint) = history::find(&self.root, &dir, id)? else {
                return Err(io::Error::other(CHECKPOINT_NOT_FOUND));
            };
            let lost = || damaged(format!("the store lost checkpoint {id}'s state"));
            let snapshot = history::read_state(&self.root, &dir, &checkpoint)?.ok_or_else(lost)?;
            let blobs = match &checkpoint.blobs {
                Some(record) => blobs::load(&self.root, &dir, record)?.ok_or_else(lost)?,
                None => Vec::new(),
            };
            Ok(CheckpointState { checkpoint, snapshot, blobs })
        })
    }

    // --- Drafts -------------------------------------------------------------

    /// The folder of `file_id`'s drafts (it may not exist).
    pub fn drafts_dir(&self, file_id: &str) -> io::Result<PathBuf> {
        Ok(self.entry_dir(file_id)?.join(DRAFTS_DIR))
    }

    /// Takes `file_id`'s drafts lock, held until the answer is dropped; any process may, the
    /// store's writer or not. Creates the document's folder.
    pub fn lock_drafts(&self, file_id: &str) -> io::Result<FileLock> {
        let dir = self.entry_dir(file_id)?;
        ensure_store(&self.root)?;
        assert_safe(&self.root, &dir, true)?;
        fs::create_dir_all(&dir)?;
        FileLock::acquire(&dir.join(DRAFTS_LOCK))
    }

    /// The documents that have a drafts folder: their ids and the folders.
    pub fn draft_folders(&self) -> io::Result<Vec<(String, PathBuf)>> {
        let dir = store_dir(&self.root);
        assert_safe(&self.root, &dir, true)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_id = entry.file_name().to_string_lossy().replace("%3A", ":");
            let drafts = entry.path().join(DRAFTS_DIR);
            if validate_file_id(&file_id).is_ok() && fs::symlink_metadata(&drafts).is_ok_and(|metadata| metadata.is_dir()) {
                found.push((file_id, drafts));
            }
        }
        found.sort();
        Ok(found)
    }

    /// Removes `file_id`'s drafts, under its drafts lock.
    pub fn remove_drafts(&self, file_id: &str) -> io::Result<()> {
        let drafts = self.drafts_dir(file_id)?;
        if !drafts.exists() {
            return Ok(());
        }
        let _lock = self.lock_drafts(file_id)?;
        remove_folder(&self.root, &drafts)
    }
}

/// A checkpoint as a kit sees it (`KitCheckpoint`: `{ id, time, origin, author?, label?,
/// description?, version }`).
pub fn kit_checkpoint_json(checkpoint: &Checkpoint) -> Value {
    let mut value = json!({
        "id": checkpoint.id,
        "time": checkpoint.time,
        "origin": checkpoint.origin,
        "version": checkpoint.version,
    });
    for (key, field) in [("author", &checkpoint.author), ("label", &checkpoint.label), ("description", &checkpoint.description)] {
        if let Some(text) = field {
            value[key] = Value::String(text.clone());
        }
    }
    value
}

#[cfg(test)]
mod tests;
