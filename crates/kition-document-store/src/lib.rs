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
//!                            the commit's generation, the bound file's content hash and size
//!                            (`recognize`)
//!     state.bin              the KDM state's snapshot, opaque bytes
//!     comments.json          the comments part (`kition-comments/1`), written with `state.bin`
//!     blobs/<sha256>         the KDM state's blobs
//!     history.json           the checkpoints (format 2)
//!     states/<sha256>        each checkpoint's snapshot, the same bytes once
//!     drafts/                an agent's draft of the document (written by `kition-kits`)
//!     originals.json         the file as it was before Kition wrote over it (`originals`)
//!     originals/<sha256>     its bytes
//!   <fileId>.drafts.lock     held while the draft changes, or the document's data is deleted
//!   <fileId>.originals.lock  held while the originals change, or the document's data is deleted
//! ```
//!
//! The formats are Kition Desktop's (its older `.kition/docs/` store, which opening the writer lock
//! moves here once, `migrate`), so a Desktop store moves here by
//! renaming the folder. A file's id is a random UUID the index gives it the first time a host
//! needs one; it stays with the file when the file is renamed or moved (the host updates the
//! index, or, when the file moved outside Kition, the store recognises its content:
//! [`DocumentStore::recognize`]) and a copy gets its own.
//!
//! Who writes what: the process holding `store.lock` writes `meta.json`, `state.bin`,
//! `comments.json`, `blobs/`, `history.json` and `states/` ([`Access::Writer`]); any process may add
//! to the index and keep a document's drafts and originals, under the short locks `index.lock`,
//! `<fileId>.drafts.lock` and `<fileId>.originals.lock`, so an agent without an editor works beside Kition Desktop. See [`lock`].
//!
//! The store holds user data (comments of files that have no place for them, version history,
//! drafts) and never deletes what it cannot read: a read that fails is an error
//! ([`STORE_DAMAGED`], [`ENTRY_OTHER_FORMAT`]) for the caller to tell the person about
//! (standard D18), not an empty store. A save over a document's data of another format keeps that
//! data aside in `<fileId>.format-<n>/` and writes anew (a state and comments no manifest names, in
//! `<fileId>.unlisted/`); damaged data is not written over. The comments part reads without the
//! state ([`DocumentStore::read_comments`], standard D5).
//!
//! Every commit of a document's state or comments part gets a new [`Generation`], which a read
//! answers ([`Entry::generation`], [`DocumentStore::read_comments_at`]). A writer that names the
//! generation it read ([`Save::expected`], [`DocumentStore::write_comments`]) is refused with
//! [`DATA_CONFLICT`] ([`conflict_of`] answers the generation stored now) when anything was
//! committed since: the comparison and the write run in one critical section of the entry, in the
//! one process that holds `store.lock`, so no writer (an editor page through `kition gateway`, a
//! headless save, a draft's merge) commits over data it did not read. The critical sections are the
//! process's, not one value's: every `DocumentStore` of the same workspace in a process (by its
//! canonical root) shares them. [`DocumentStore::read_data`] answers what is stored with its
//! generation under one section, so a reader never pairs data with a generation it did not read.
//!
//! The workspace's attachment store, `.kition/objects/sha256/`, is [`ObjectStore`].

#![forbid(unsafe_code)]

mod blobs;
mod entry;
mod history;
pub mod lock;
mod migrate;
pub mod objects;
mod originals;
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
pub use entry::{Entry, FORMAT as MANIFEST_FORMAT, Generation, Write, Written};
pub use history::{
    CHECKPOINT_NOT_FOUND, CHECKPOINT_READ_ONLY, CHECKPOINT_TOO_LONG, Checkpoint, CheckpointInput, Edit, HISTORY_FORMAT, KIT_ORIGIN, MAX_CHECKPOINTS,
    MAX_LABELLED_CHECKPOINTS, Page,
};
pub use lock::{FileLock, STORE_BUSY, STORE_READ_ONLY, StoreLock};
pub use objects::ObjectStore;
pub use originals::{MAX_ORIGINALS, ORIGINAL_NOT_FOUND, ORIGINALS_DIR, ORIGINALS_FORMAT, Original, Originals};
pub use recognize::{BoundFile, file_stamp};
pub use safety::{normalize_relative, sync_file};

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
/// A write that named the generation it read found another one stored ([`conflict_of`]).
pub const DATA_CONFLICT: &str = "DOCUMENT_DATA_CONFLICT";
/// A write that named the content of the file its state is of found other content in the file, or no file
/// ([`Save::file`]).
pub const FILE_CHANGED: &str = "DOCUMENT_FILE_CHANGED";
/// A document's generations are used up: no commit can be given a new one.
pub const GENERATIONS_EXHAUSTED: &str = "DOCUMENT_GENERATIONS_EXHAUSTED";
/// The most checkpoints one page lists (Kit UI protocol `CHECKPOINT_LIST_LIMIT`).
pub const LIST_LIMIT: usize = 200;

const INDEX_FILE: &str = "index.json";
const INDEX_LOCK: &str = "index.lock";
/// Beside the document's folder, not in it: whoever deletes the folder holds this lock, and Windows
/// deletes no folder with an open file in it.
fn drafts_lock_path(dir: &Path) -> io::Result<PathBuf> {
    let name = dir.file_name().ok_or_else(|| invalid("a document folder has a name"))?;
    Ok(dir.with_file_name(format!("{}.drafts.lock", name.to_string_lossy())))
}
const GITIGNORE_FILE: &str = ".gitignore";
const GITIGNORE: &str = "*\n!.gitignore\n";
const MAX_FILE_ID_LEN: usize = 128;

/// Moves the store of an older Kition into place when the workspace `root` still has one, as opening
/// its writer lock does. A process that reads without holding that lock calls it before its first
/// read, or it would find no data of a document that has some. When the move cannot be made now, the
/// lock's next opening says why and gives no writer.
pub fn move_older_store(root: &Path) {
    if fs::symlink_metadata(join_relative(root, migrate::OLD_STORE_DIR)).is_ok() {
        StoreLock::open(root).release();
    }
}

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
    /// The generation the writer read (`Generation::NONE`: nothing was stored): the write is
    /// refused ([`DATA_CONFLICT`]) when another one is stored now. `None` writes whatever is stored.
    pub expected: Option<Generation>,
    /// The SHA-256 (lower-case hex) of the content of the file the state is of. The file `write.meta` names
    /// (`path`) is compared with it when the write has its turn, before anything is written: the write is
    /// refused ([`FILE_CHANGED`], [`is_file_changed`]) when it holds other content then, whatever its size and
    /// time say. `None` compares nothing.
    pub file: Option<&'a str>,
}

/// Why a write that named the generation it read was refused: what is stored now.
#[derive(Debug)]
pub(crate) struct Conflict {
    pub(crate) current: Generation,
    /// The file the write named, when the index gives it to another document now.
    pub(crate) rebound: Option<String>,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(path) = &self.rebound {
            return write!(formatter, "{DATA_CONFLICT}: {path} is another document since the data was read");
        }
        write!(formatter, "{DATA_CONFLICT}: the document data was committed since it was read (generation {} is stored now)", self.current)
    }
}

impl std::error::Error for Conflict {}

/// The generation stored now, when `error` is a write refused over data committed since the
/// generation it named ([`DATA_CONFLICT`]).
pub fn conflict_of(error: &io::Error) -> Option<Generation> {
    error.get_ref()?.downcast_ref::<Conflict>().map(|conflict| conflict.current)
}

/// A write that committed the entry and then failed a step after it (recording the checkpoint asked
/// with it, collecting unused blobs, renaming the staged comments, rewriting the manifest): what is
/// stored now is the commit, `generation`.
#[derive(Debug)]
pub(crate) struct Committed {
    pub(crate) generation: Generation,
    pub(crate) source: io::Error,
}

impl std::fmt::Display for Committed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "the document data was committed (generation {}), then a later step failed: {}", self.generation, self.source)
    }
}

impl std::error::Error for Committed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// The generation a failed write committed before it failed, when it did: the caller holds that
/// generation from then on (a retry over the one it named before is refused as a conflict with
/// its own commit).
pub fn committed_of(error: &io::Error) -> Option<Generation> {
    error.get_ref()?.downcast_ref::<Committed>().map(|committed| committed.generation)
}

/// What is stored for one file id, with the generation of the commit it is of
/// ([`DocumentStore::read_data`]).
#[derive(Debug)]
pub enum Data {
    /// Nothing is stored (or data of another format, which a save sets aside): `generation` is what
    /// a writer that read this names ([`Generation::NONE`] unless a record without a state or
    /// comments is there).
    Nothing { generation: Generation },
    /// A state and what was written with it (its comments part, its generation).
    Entry(Entry),
    /// A comments part stored alone, before any state (standard D5).
    Comments { comments: Vec<u8>, generation: Generation },
    /// What is stored does not read (`error`); its comments part, with the generation of the
    /// record that names it, when it reads without the state (standard D5).
    Unreadable { error: io::Error, comments: Option<(Vec<u8>, Generation)> },
}

impl Data {
    /// The generation a writer that read this names; `None` when it did not read.
    pub fn generation(&self) -> Option<Generation> {
        match self {
            Self::Nothing { generation } | Self::Comments { generation, .. } => Some(*generation),
            Self::Entry(entry) => Some(entry.generation),
            Self::Unreadable { .. } => None,
        }
    }

    /// The comments part read with it (`None`: none, or it did not read).
    pub fn comments(&self) -> Option<&[u8]> {
        match self {
            Self::Entry(entry) => entry.comments.as_deref(),
            Self::Comments { comments, .. } => Some(comments),
            Self::Unreadable { comments, .. } => comments.as_ref().map(|(bytes, _)| bytes.as_slice()),
            Self::Nothing { .. } => None,
        }
    }
}

/// Whether `error` is a write refused since the document's file does not hold the content it named
/// ([`FILE_CHANGED`]); nothing was written.
pub fn is_file_changed(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|source| source.to_string() == FILE_CHANGED)
}

/// Refuses a write that names `expected` when `dir` holds another generation now. Callers hold the
/// entry's critical section across this and the write.
fn check_expected(root: &Path, dir: &Path, file_id: &str, expected: Option<Generation>) -> io::Result<()> {
    let Some(expected) = expected else { return Ok(()) };
    let current = entry::generation(root, dir, file_id)?;
    if current == expected { Ok(()) } else { Err(io::Error::other(Conflict { current, rebound: None })) }
}

/// Refuses a write over data that was read (`expected`) when the index gives the file it names
/// (`meta.path`) to another document since: written, it would be data nobody finds by that file. An
/// index that does not read refuses nothing: which file is which document is then unknown.
fn check_bound(root: &Path, file_id: &str, meta: &Value, expected: Option<Generation>) -> io::Result<()> {
    let (Some(expected), Some(path)) = (expected, meta.get("path").and_then(Value::as_str).and_then(|path| normalize_relative(path).ok())) else {
        return Ok(());
    };
    let index = match read_confined(root, &store_dir(root).join(INDEX_FILE))? {
        Some(bytes) => parse_index(&bytes).unwrap_or_default(),
        None => return Ok(()),
    };
    if index.get(&path).is_none_or(|bound| bound == file_id) {
        return Ok(());
    }
    Err(io::Error::other(Conflict { current: expected, rebound: Some(path) }))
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

/// Runs work on one entry (by its folder's name, or the index's file name) at a time within this
/// process.
#[derive(Default)]
struct Guards {
    held: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Who of this process commits next.
    commits: lock::Line,
}

impl Guards {
    fn exclusive<T>(&self, key: &str, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let lock = self.held.lock().unwrap_or_else(PoisonError::into_inner).entry(key.to_owned()).or_default().clone();
        let result = {
            let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            work()
        };
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.get(key).is_some_and(|current| Arc::ptr_eq(current, &lock) && Arc::strong_count(&lock) <= 2) {
            held.remove(key);
        }
        result
    }
}

/// The guards of every workspace a store of this process was made for, by canonical root, so two
/// stores made independently for one workspace serialise their writes as clones do.
static GUARDS: std::sync::LazyLock<Mutex<HashMap<PathBuf, std::sync::Weak<Guards>>>> = std::sync::LazyLock::new(Mutex::default);

/// `root` with its existing part resolved (links, `..`), so one workspace named two ways is one key.
fn canonical_root(root: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut existing = root;
    loop {
        if let Ok(resolved) = fs::canonicalize(existing) {
            return missing.iter().rev().fold(resolved, |path: PathBuf, part| path.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_owned());
                existing = parent;
            }
            _ => return root.to_path_buf(),
        }
    }
}

fn guards_for(root: &Path) -> Arc<Guards> {
    let key = canonical_root(root);
    let mut registry = GUARDS.lock().unwrap_or_else(PoisonError::into_inner);
    registry.retain(|_, guards| guards.strong_count() > 0);
    if let Some(guards) = registry.get(&key).and_then(std::sync::Weak::upgrade) {
        return guards;
    }
    let guards = Arc::new(Guards::default());
    registry.insert(key, Arc::downgrade(&guards));
    guards
}

const INDEX_GUARD: &str = INDEX_FILE;

/// One workspace's document data. Every store of one workspace in this process (clones, or made
/// apart for the same root) shares the in-process serialisation.
#[derive(Clone)]
pub struct DocumentStore {
    root: PathBuf,
    guards: Arc<Guards>,
}

impl DocumentStore {
    /// The store of the workspace `root` (nothing is created until something is written).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self { guards: guards_for(&root), root }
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

    /// Runs `work` on `file_id`'s folder while no other work of this process touches the entry.
    fn with_entry<T>(&self, file_id: &str, work: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        let dir = self.entry_dir(file_id)?;
        self.guards.exclusive(&folder_name(file_id), || work(&dir))
    }

    /// Reads `file_id`'s folder with `read`, consistent with other processes' commits. `read` takes the
    /// manifest once and the files only as it names them, so what it answers whole is one commit's.
    /// While another process commits (or deletes the entry) the files may be neither the ones the
    /// manifest names nor damaged: an answer that is `doubtful` is read again, once, while no process
    /// commits. `STORE_BUSY` when another process's commit does not end; where no commit lock can be
    /// had (a folder this process may only read), the second reading stands.
    fn read_settled<T>(&self, file_id: &str, read: impl Fn(&Path) -> io::Result<T>, doubtful: impl Fn(&T) -> bool) -> io::Result<T> {
        let first = self.with_entry(file_id, &read);
        let settled = match &first {
            Ok(answer) => !doubtful(answer),
            Err(error) => !is_damaged(error),
        };
        if settled {
            return first;
        }
        // The commit lock before the entry's guard, as `commit` takes them.
        let mut turn = self.guards.commits.turn()?;
        let _commit = match lock::CommitLock::hold(&self.root) {
            Ok(held) => {
                turn.got_on();
                Some(held)
            }
            Err(error) if error.to_string().starts_with(STORE_BUSY) => return Err(error),
            Err(_) => None,
        };
        self.with_entry(file_id, read)
    }

    /// Runs `work`, a commit to `file_id`'s folder, as the store's one writer: alone in this process,
    /// and alone among this computer's processes from what it compares to what it writes. Waiting for
    /// another process's commit keeps no reader of this one waiting.
    fn commit<T>(&self, access: Access, file_id: &str, work: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        validate_file_id(file_id)?;
        access.check()?;
        let mut turn = self.guards.commits.turn()?;
        let _commit = lock::CommitLock::take(&self.root)?;
        turn.got_on();
        self.with_entry(file_id, work)
    }

    /// Runs `work` while this process and every other one leave the index alone.
    fn with_index<T>(&self, work: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        let path = self.index_path();
        self.guards.exclusive(INDEX_GUARD, || {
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

    /// Gives the workspace file `path`, which a host just made as a new document (an instance of a
    /// template, a copy), an id of its own, so its content does not have it recognised as a deleted
    /// document with the same content. A path the index names keeps its id. `None`, nothing written,
    /// while no document has an id: there is none to be taken for.
    pub fn assign_new_file_id(&self, path: &str) -> io::Result<Option<String>> {
        let path = normalize_relative(path)?;
        let entries = self.read_index()?.entries;
        if entries.is_empty() || entries.contains_key(&path) {
            return Ok(entries.get(&path).cloned());
        }
        self.with_index(|index| {
            let mut entries = match read_confined(&self.root, index)? {
                None => BTreeMap::new(),
                Some(bytes) => parse_index(&bytes)?,
            };
            if let Some(file_id) = entries.get(&path) {
                return Ok(Some(file_id.clone()));
            }
            let file_id = uuid::Uuid::new_v4().to_string();
            entries.insert(path, file_id.clone());
            write_atomically(index, &index_bytes(&entries)?)?;
            Ok(Some(file_id))
        })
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
            let current = read_confined(&self.root, index)?;
            // Never written over: what does not read may be the only record of which file is which
            // document.
            if let Some(current) = &current {
                parse_index(current)?;
            }
            let current = current.map(|current| sha256_hex(&current));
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
        self.read_settled(file_id, |dir| entry::read(&self.root, dir, file_id), |_| false)
    }

    /// What is stored for `file_id`, read as one with its generation (both are of one commit, also
    /// while another process commits): the entry, or a comments part stored alone, or nothing, or,
    /// when it does not read, the error with
    /// the comments part that reads without the state. A writer that names the generation read here
    /// commits only over this data. An invalid file id is an error.
    pub fn read_data(&self, file_id: &str) -> io::Result<Data> {
        self.read_settled(file_id, |dir| Ok(entry::read_data(&self.root, dir, file_id)), entry::doubtful)
    }

    /// `file_id`'s comments part alone, read without its state (document-data standard D5): for a
    /// host whose [`DocumentStore::read_entry`] answers `STORE_DAMAGED` (a state missing or not the
    /// one the manifest names, a manifest that does not read), which then opens the document from
    /// its file and these comments. `None`: none that reads, or the data is of another format.
    pub fn read_comments(&self, file_id: &str) -> io::Result<Option<Vec<u8>>> {
        Ok(self.read_comments_at(file_id)?.map(|(bytes, _)| bytes))
    }

    /// [`DocumentStore::read_comments`] with the generation of the commit that wrote them, read
    /// together ([`Generation::NONE`] when no manifest reads).
    pub fn read_comments_at(&self, file_id: &str) -> io::Result<Option<(Vec<u8>, Generation)>> {
        Ok(self.read_comments_part(file_id)?.part)
    }

    /// Whether the store holds comments of `file_id` that do not read ([`Self::read_comments`] answers
    /// `None` for them too), so a host says so rather than going on as if there were none.
    pub fn comments_lost(&self, file_id: &str) -> io::Result<bool> {
        Ok(self.read_comments_part(file_id)?.lost)
    }

    fn read_comments_part(&self, file_id: &str) -> io::Result<entry::CommentsRead> {
        self.read_settled(file_id, |dir| entry::read_comments_part(&self.root, dir, file_id), entry::CommentsRead::doubtful)
    }

    /// The generation of what is stored for `file_id` now ([`Generation::NONE`]: nothing, or data of
    /// another format); `STORE_DAMAGED` when it does not read.
    pub fn generation(&self, file_id: &str) -> io::Result<Generation> {
        self.read_settled(file_id, |dir| entry::generation(&self.root, dir, file_id), |_| false)
    }

    /// The generation the manifest of `file_id` names now, read from the manifest alone (the state, blobs and comments are not read; only a manifest naming a
    /// write in flight is resolved from the files): a cheap check of whether the data moved on, for
    /// callers that poll it. It does not say the data reads: a reader reads it
    /// ([`DocumentStore::read_data`]), and a writer's guarded write checks it whole.
    /// [`Generation::NONE`]: nothing, or data of another format; `STORE_DAMAGED` when the manifest does
    /// not read.
    pub fn named_generation(&self, file_id: &str) -> io::Result<Generation> {
        self.read_settled(file_id, |dir| entry::named_generation(&self.root, dir, file_id), |_| false)
    }

    /// Writes `file_id`'s state, and records the checkpoint asked with it, as the store's writer;
    /// with [`Save::expected`], only when that generation is the one stored ([`DATA_CONFLICT`]
    /// otherwise, nothing written), and with [`Save::file`], only when the document's file holds that
    /// content ([`FILE_CHANGED`] otherwise, nothing written). A step after the commit that fails (the
    /// checkpoint, the collection of unused blobs) is an error that carries the committed generation
    /// ([`committed_of`]).
    pub fn write_entry(&self, access: Access, file_id: &str, save: Save<'_>) -> io::Result<Saved> {
        check_meta(file_id, save.write.meta)?;
        history::check_version(save.write.version)?;
        if let Some(input) = &save.checkpoint {
            history::check_input(input)?;
        }
        self.commit(access, file_id, |dir| {
            check_expected(&self.root, dir, file_id, save.expected)?;
            check_bound(&self.root, file_id, save.write.meta, save.expected)?;
            let changed = || io::Error::other(FILE_CHANGED);
            let file = save.file.map(|sha256| recognize::file_of(&self.root, save.write.meta, sha256).ok_or_else(changed)).transpose()?;
            // Data of another format, or a state and comments no manifest names, is kept aside,
            // so the document saves anew.
            entry::set_aside(&self.root, dir, file_id)?;
            // A history that does not read is not written over, nor its blobs collected.
            history::check_readable(&self.root, dir)?;
            let written = entry::write_of(&self.root, dir, file_id, &save.write, save.expected, file)?;
            let generation = written.generation;
            let after = || {
                let checkpoint = match save.checkpoint {
                    Some(input) => history::record(
                        &self.root,
                        dir,
                        input,
                        history::State { snapshot: save.write.snapshot, version: &written.version, blobs: written.blobs.clone() },
                    )?,
                    None => None,
                };
                self.collect(dir, file_id)?;
                Ok(checkpoint)
            };
            match after() {
                Ok(checkpoint) => Ok(Saved { written, checkpoint }),
                Err(source) => Err(io::Error::other(Committed { generation, source })),
            }
        })
    }

    /// Writes `file_id`'s comments part alone, as the store's writer, for a document that has no
    /// state yet (standard D5): a new document of a format whose files hold no comments, made from a
    /// template whose comments were kept, before any editor saved a state for it. [`read_entry`]
    /// answers no entry for it and [`read_comments`] its part; the first state write keeps it unless
    /// it gives its own. A document that has a state refuses it (its comments go with the state).
    /// With `expected`, only when that generation is the one stored ([`DATA_CONFLICT`] otherwise).
    /// Answers the commit's generation.
    ///
    /// [`read_entry`]: DocumentStore::read_entry
    /// [`read_comments`]: DocumentStore::read_comments
    pub fn write_comments(
        &self,
        access: Access,
        file_id: &str,
        meta: &Value,
        comments: &[u8],
        expected: Option<Generation>,
    ) -> io::Result<Generation> {
        check_meta(file_id, meta)?;
        self.commit(access, file_id, |dir| {
            check_expected(&self.root, dir, file_id, expected)?;
            check_bound(&self.root, file_id, meta, expected)?;
            entry::set_aside(&self.root, dir, file_id)?;
            entry::write_comments(&self.root, dir, file_id, meta, comments, expected)
        })
    }

    /// Deletes everything `file_id`'s folder holds (its file was deleted, or the person chose to
    /// drop a damaged state), drafts included. With `expected`, only when that generation is the one
    /// stored ([`DATA_CONFLICT`] otherwise); `None` deletes whatever is stored, as for data that does
    /// not read.
    pub fn delete_entry(&self, access: Access, file_id: &str, expected: Option<Generation>) -> io::Result<()> {
        self.commit(access, file_id, |dir| {
            check_expected(&self.root, dir, file_id, expected)?;
            if !dir.is_dir() {
                return Ok(());
            }
            let _drafts = FileLock::acquire(&drafts_lock_path(dir)?)?;
            let originals = Originals::of_entry(&self.root, dir.to_path_buf());
            let _originals = originals.exist().then(|| originals.lock()).transpose()?;
            remove_folder(&self.root, dir)
        })
    }

    /// The originals of the workspace file `path`, which gets an id when it has none.
    pub fn originals(&self, path: &str) -> io::Result<Originals> {
        let file_id = self.assign_file_id(path)?;
        Ok(Originals::of_entry(&self.root, self.entry_dir(&file_id)?))
    }

    /// Removes the blob and state files that neither the stored state nor a checkpoint names.
    fn collect(&self, dir: &Path, file_id: &str) -> io::Result<()> {
        let mut keep = history::blob_records(&self.root, dir)?;
        keep.extend(entry::blob_records(&self.root, dir, file_id)?);
        blobs::collect_garbage(&self.root, dir, keep.iter())
    }

    // --- Checkpoints (Kit UI protocol capability `checkpoints`, section 7m) ---

    /// Gives `file_id`, an entry with no history yet, the checkpoints it came with (another store's
    /// `history.json` and the snapshots it names, by hash); answers how many were kept.
    pub fn receive_history(&self, access: Access, file_id: &str, history: &[u8], states: &BTreeMap<String, Vec<u8>>) -> io::Result<usize> {
        self.commit(access, file_id, |dir| {
            let kept = history::receive(&self.root, dir, history, states)?;
            self.collect(dir, file_id)?;
            Ok(kept)
        })
    }

    /// The document's checkpoints, newest first.
    pub fn history(&self, file_id: &str) -> io::Result<Vec<Checkpoint>> {
        self.with_entry(file_id, |dir| history::list(&self.root, dir))
    }

    /// One page of the checkpoints, newest first, and whether older ones remain; an unknown
    /// `before` is `CHECKPOINT_NOT_FOUND`.
    pub fn checkpoints(&self, file_id: &str, page: &Page) -> io::Result<(Vec<Checkpoint>, bool)> {
        let page = Page { limit: page.limit.clamp(1, LIST_LIMIT), ..page.clone() };
        self.with_entry(file_id, |dir| history::list_page(&self.root, dir, &page))
    }

    /// The checkpoint `id`.
    pub fn find_checkpoint(&self, file_id: &str, id: &str) -> io::Result<Option<Checkpoint>> {
        self.with_entry(file_id, |dir| history::find(&self.root, dir, id))
    }

    /// Renames or redescribes the kit's checkpoint `id` (`CHECKPOINT_READ_ONLY` for another
    /// origin's).
    pub fn update_checkpoint(&self, access: Access, file_id: &str, id: &str, edit: Edit) -> io::Result<Checkpoint> {
        self.commit(access, file_id, |dir| {
            let updated = history::update(&self.root, dir, id, edit)?;
            self.collect(dir, file_id)?;
            Ok(updated)
        })
    }

    /// Deletes the kit's checkpoint `id`.
    pub fn delete_checkpoint(&self, access: Access, file_id: &str, id: &str) -> io::Result<()> {
        self.commit(access, file_id, |dir| {
            history::delete(&self.root, dir, id)?;
            self.collect(dir, file_id)
        })
    }

    /// The state the checkpoint `id` keeps; `CHECKPOINT_NOT_FOUND`, or `STORE_DAMAGED` when its
    /// snapshot or blobs are missing or damaged.
    pub fn read_checkpoint(&self, file_id: &str, id: &str) -> io::Result<CheckpointState> {
        let read = |dir: &Path| {
            let Some(checkpoint) = history::find(&self.root, dir, id)? else {
                return Err(io::Error::other(CHECKPOINT_NOT_FOUND));
            };
            let lost = || damaged(format!("the store lost checkpoint {id}'s state"));
            let snapshot = history::read_state(&self.root, dir, &checkpoint)?.ok_or_else(lost)?;
            let blobs = match &checkpoint.blobs {
                Some(record) => blobs::load(&self.root, dir, record)?.ok_or_else(lost)?,
                None => Vec::new(),
            };
            Ok(CheckpointState { checkpoint, snapshot, blobs })
        };
        self.read_settled(file_id, read, |_| false)
    }

    // --- Drafts -------------------------------------------------------------

    /// The folder of `file_id`'s drafts (it may not exist); refused when it, or a folder it is in,
    /// is a link out of the store.
    pub fn drafts_dir(&self, file_id: &str) -> io::Result<PathBuf> {
        assert_safe(&self.root, &self.entry_dir(file_id)?.join(DRAFTS_DIR), true)
    }

    /// Takes `file_id`'s drafts lock, held until the answer is dropped; any process may, the
    /// store's writer or not. The lock is beside the document's folder, which is checked too
    /// ([`DocumentStore::drafts_dir`]).
    pub fn lock_drafts(&self, file_id: &str) -> io::Result<FileLock> {
        let dir = self.entry_dir(file_id)?;
        self.drafts_dir(file_id)?;
        ensure_store(&self.root)?;
        let path = drafts_lock_path(&dir)?;
        assert_safe(&self.root, &path, true)?;
        FileLock::acquire(&path)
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
            // A folder reached through a link is somebody else's, as for [`DocumentStore::drafts_dir`].
            if validate_file_id(&file_id).is_ok() && assert_safe(&self.root, &drafts, false).is_ok_and(|drafts| drafts.is_dir()) {
                found.push((file_id, drafts));
            }
        }
        found.sort();
        Ok(found)
    }

    /// Removes `file_id`'s drafts, under its drafts lock, when `still` (given the drafts folder,
    /// under the lock) says they are the ones the caller means to remove: `Ok(false)`, nothing
    /// removed, when they changed since.
    pub fn remove_drafts_when(&self, file_id: &str, still: impl FnOnce(&Path) -> bool) -> io::Result<bool> {
        let drafts = self.drafts_dir(file_id)?;
        if !drafts.exists() {
            return Ok(true);
        }
        let _lock = self.lock_drafts(file_id)?;
        if !still(&drafts) {
            return Ok(false);
        }
        remove_folder(&self.root, &drafts).map(|()| true)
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
