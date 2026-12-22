// Copied from kition-sdk crates/kition-document-store/src/migrate.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Moves the store of an older Kition, `.kition/docs/`, to `.kition/data/`
//! once, when a host opens the workspace's writer lock ([`crate::StoreLock`]).
//! Nothing reads the old place afterwards.
//!
//! The move holds the old store's lock (and the new one's, when there is one),
//! then checks the old index and each document's manifest, then:
//!
//! - writes each document's id into its meta as `fileId` (the store's key: a
//!   document's folder name is its file id) and, when the manifest records
//!   none, the hash and size of the file the old index binds it to (`file`, so
//!   a file renamed outside Kition is recognised, `recognize`), and a commit
//!   generation when it has none (so a session that read the file before the
//!   move, when the store held nothing for it, does not write over it), leaving
//!   everything else as it is, the manifest's modification time too (it is
//!   what a merge compares, at this run as at the next), and rewrites the
//!   index paths that named the old place
//!   (`.kition/docs/deleted/<id>`, where the index keeps deleted files);
//! - renames `.kition/docs/` to `.kition/data/` in one step (same folder, same
//!   file system) when there is no `.kition/data/` yet;
//! - otherwise moves each document the new store lacks, keeps the newer of a
//!   document both have (by when its manifest was last written) and leaves the
//!   older one in `.kition/docs/`, adds the index paths the new index lacks,
//!   and removes `.kition/docs/` only once nothing of a document is left in it.
//!   What stays is recorded there (`merged.json`) and merged again only when an
//!   older Kition changed it, and a path of a document the new index knows is
//!   never added, so a file renamed or deleted since does not get its old
//!   document back.
//!
//! One process moves at a time: `.kition/move.lock`, outside both stores, is held
//! for the whole of it.
//!
//! A swap of the two copies is three renames through `.kition/docs/.<id>.swap`
//! (store copy aside, older store's copy in, store copy back to the older
//! store). A run that stopped between them leaves that folder; the next run
//! puts it right first (`recover_swaps`): of the two copies it keeps in the
//! store the one that reads whole (its manifest names the state
//! in place, current or pending, as `entry` writes it), the newer one when
//! both or neither do, and the other one in `.kition/docs/`. It only renames,
//! so both copies are kept, and says what it did.
//!
//! On any doubt (a lock another Kition holds, an index that does not read, a
//! link, an error) both stay where they are and the caller opens the store
//! read-only and tells the person (document-data standard D18); nothing of
//! the old store is deleted. Each step can be run again: a move that stopped
//! halfway finishes at the next opening.
//!
//! Once the store is in place, what no Kition uses any more is deleted: the
//! gateway's `.kition/replicas/`, the headless agent's `.kition/drafts/` and
//! `.kition/dsh-reviews.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::entry::{self, FORMAT, META_FILE};
use crate::lock::{self, LOCK_FILE, LockRecord};
use crate::recognize;
use crate::safety::{assert_safe, join_relative, read_confined, write_atomically, write_atomically_at};
use crate::{DATA_DIR, Data, GITIGNORE_FILE, INDEX_FILE, INDEX_FORMAT, INDEX_LOCK, store_dir, validate_file_id};

/// Where an older Kition kept the store.
pub(crate) const OLD_STORE_DIR: &str = ".kition/docs";
/// Held for the whole move, outside both stores: one process moves at a time.
const MOVE_LOCK: &str = ".kition/move.lock";
/// In the older store, what merges took from it so far ([`Merged`]).
const MERGED_FILE: &str = "merged.json";
const MERGED_FORMAT: u64 = 1;
/// What no Kition uses any more, deleted once the store is in place.
const REPLACED: [&str; 3] = [".kition/replicas", ".kition/drafts", ".kition/dsh-reviews.json"];

fn doubt(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

/// Moves `.kition/docs/` into place (see the module); `Ok` when there was
/// nothing to move or the move is done.
pub(crate) fn run(root: &Path, me: &LockRecord) -> io::Result<()> {
    let old = join_relative(root, OLD_STORE_DIR);
    if fs::symlink_metadata(&old).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return Ok(());
    }
    let path = join_relative(root, MOVE_LOCK);
    assert_safe(root, &path, true)?;
    let _moving = lock::FileLock::acquire(&path)?;
    run_alone(root, &old, me)
}

/// [`run`] while no other process moves this workspace's store (one that did may be done by now).
fn run_alone(root: &Path, old: &Path, me: &LockRecord) -> io::Result<()> {
    match fs::symlink_metadata(old) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
        Ok(metadata) if !metadata.is_dir() => {
            return Err(doubt(format!("{OLD_STORE_DIR} is not a folder")));
        }
        Ok(_) => {}
    }
    assert_safe(root, old, false)?;
    let new = store_dir(root);
    let new_exists = match fs::symlink_metadata(&new) {
        Ok(_) => {
            assert_safe(root, &new, false)?;
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    let old_lock = old.join(LOCK_FILE);
    let new_lock = new.join(LOCK_FILE);
    if !lock::claim(root, &old_lock, me)? {
        return Err(doubt("another Kition is using this workspace's document data in its older folder"));
    }
    if new_exists && !lock::claim(root, &new_lock, me)? {
        lock::unclaim(root, &old_lock, me);
        return Err(doubt("another Kition is using this workspace's document data"));
    }
    let moved = (|| {
        if new_exists {
            recover_swaps(root, old, &new)?;
        }
        let mut folders = check(root, old)?;
        let merged = Merged::read(root, old)?;
        if new_exists {
            folders.retain(|folder| !merged.took(root, old, folder));
        }
        let old_index = match read_confined(root, &old.join(INDEX_FILE))? {
            Some(bytes) => read_index(&bytes)?,
            None => BTreeMap::new(),
        };
        name_file_ids(root, old, &folders, &old_index)?;
        if new_exists {
            merge(root, old, &new, &folders, &merged)
        } else {
            move_index_paths(root, old)?;
            fs::rename(old, &new)?;
            eprintln!("document data: moved {OLD_STORE_DIR}/ to {DATA_DIR}/ ({} documents)", folders.len());
            Ok(())
        }
    })();
    match moved {
        Ok(()) => {
            // Gone with the rename, or kept with the older copies a merge left.
            lock::unclaim(root, &old_lock, me);
            remove_replaced(root);
            Ok(())
        }
        Err(error) => {
            lock::unclaim(root, &old_lock, me);
            if new_exists {
                lock::unclaim(root, &new_lock, me);
            }
            Err(error)
        }
    }
}

/// What merges took from an older store that still holds older copies: its index paths, and the
/// manifest of each copy left there. What is as it was then is not merged again, so a path renamed
/// or a document deleted in the store since does not come back; what an older Kition wrote there
/// since is merged.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Merged {
    format: u64,
    entries: BTreeMap<String, String>,
    /// The SHA-256 of each folder's manifest.
    documents: BTreeMap<String, String>,
}

impl Merged {
    /// The record of `old`; an empty one when there is none that reads (a merge again is then safe,
    /// only not free: `merge` gives no path back to a document the store's index knows).
    fn read(root: &Path, old: &Path) -> io::Result<Self> {
        let bytes = read_confined(root, &old.join(MERGED_FILE))?;
        Ok(bytes.and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok()).filter(|merged| merged.format == MERGED_FORMAT).unwrap_or_default())
    }

    fn manifest(root: &Path, old: &Path, folder: &str) -> Option<String> {
        read_confined(root, &old.join(folder).join(META_FILE)).ok().flatten().map(|bytes| crate::sha256_hex(&bytes))
    }

    fn took(&self, root: &Path, old: &Path, folder: &Folder) -> bool {
        self.documents.get(&folder.name).is_some_and(|taken| Self::manifest(root, old, &folder.name).as_ref() == Some(taken))
    }

    /// Records that everything in `old` was taken: `entries`, its index, and the copies in it now.
    fn write(root: &Path, old: &Path, entries: BTreeMap<String, String>) -> io::Result<()> {
        let documents =
            check(root, old)?.into_iter().filter_map(|folder| Self::manifest(root, old, &folder.name).map(|manifest| (folder.name, manifest)));
        let merged = Self { format: MERGED_FORMAT, entries, documents: documents.collect() };
        let path = old.join(MERGED_FILE);
        assert_safe(root, &path, true)?;
        let mut bytes = serde_json::to_vec_pretty(&merged).map_err(io::Error::other)?;
        bytes.push(b'\n');
        write_atomically(&path, &bytes)
    }
}

/// A document folder of a store: its name and the file id it stands for.
#[derive(Clone, Debug)]
struct Folder {
    name: String,
    file_id: String,
    /// When its manifest was last written, before the move touched it.
    written: Option<SystemTime>,
}

fn file_id_of(folder: &str) -> Option<String> {
    let file_id = folder.replace("%3A", ":");
    validate_file_id(&file_id).ok().map(|()| file_id)
}

/// Checks the old store: its index reads, and it holds only folders and the
/// store's own files, no links. Answers the document folders.
fn check(root: &Path, old: &Path) -> io::Result<Vec<Folder>> {
    if let Some(bytes) = read_confined(root, &old.join(INDEX_FILE))? {
        read_index(&bytes)?;
    }
    let mut folders = Vec::new();
    for item in fs::read_dir(old)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        let kind = item.file_type()?;
        if kind.is_symlink() {
            return Err(doubt(format!("{OLD_STORE_DIR}/{name} is a link")));
        }
        if kind.is_dir() {
            match file_id_of(&name) {
                Some(file_id) => {
                    let written = written_at(root, &item.path())?;
                    folders.push(Folder { name, file_id, written });
                }
                None => {
                    return Err(doubt(format!("{OLD_STORE_DIR}/{name} is not a document of the store")));
                }
            }
        }
    }
    folders.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(folders)
}

/// The entries of an index; fails when it does not read.
fn read_index(bytes: &[u8]) -> io::Result<BTreeMap<String, String>> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| doubt("the document index does not read"))?;
    if value.get("format").and_then(Value::as_u64) != Some(INDEX_FORMAT) {
        return Err(doubt("the document index is of another format"));
    }
    let Some(entries) = value.get("entries").and_then(Value::as_object) else {
        return Err(doubt("the document index has no entries"));
    };
    entries
        .iter()
        .map(|(path, file_id)| match file_id.as_str() {
            Some(file_id) => Ok((path.clone(), file_id.to_owned())),
            None => Err(doubt("the document index names something other than an id")),
        })
        .collect()
}

fn write_index(root: &Path, path: &Path, entries: &BTreeMap<String, String>) -> io::Result<()> {
    assert_safe(root, path, true)?;
    let mut bytes = serde_json::to_vec_pretty(&json!({ "format": INDEX_FORMAT, "entries": entries })).map_err(io::Error::other)?;
    bytes.push(b'\n');
    write_atomically(path, &bytes)
}

/// An index path that named the old place, as it names the new one.
fn moved_path(path: &str) -> Option<String> {
    path.strip_prefix(OLD_STORE_DIR).filter(|rest| rest.starts_with('/')).map(|rest| format!("{DATA_DIR}{rest}"))
}

/// Rewrites the paths of the old index that named the old place.
fn move_index_paths(root: &Path, old: &Path) -> io::Result<()> {
    let path = old.join(INDEX_FILE);
    let Some(bytes) = read_confined(root, &path)? else {
        return Ok(());
    };
    let entries = read_index(&bytes)?;
    if !entries.keys().any(|key| moved_path(key).is_some()) {
        return Ok(());
    }
    let entries = entries.into_iter().map(|(key, file_id)| (moved_path(&key).unwrap_or(key), file_id)).collect();
    write_index(root, &path, &entries)
}

/// Writes `fileId` into the meta of each format-3 manifest that names its
/// folder's document by its older key, `docId`, and the file `index` binds it
/// to into a manifest that records none (`file`), and a generation into each
/// record that has none. A manifest of another
/// format, or one that does not read, is left as it is (it reads as no
/// entry). A rewritten manifest keeps its modification time.
fn name_file_ids(root: &Path, store: &Path, folders: &[Folder], index: &BTreeMap<String, String>) -> io::Result<()> {
    let mut left = 0usize;
    for folder in folders {
        let path = store.join(&folder.name).join(META_FILE);
        let Some(bytes) = read_confined(root, &path)? else {
            continue;
        };
        let Some(mut manifest) =
            serde_json::from_slice::<Value>(&bytes).ok().filter(|value| value.get("format").and_then(Value::as_u64) == Some(FORMAT))
        else {
            left += 1;
            continue;
        };
        let mut changed = false;
        for stored in ["meta", "pending"] {
            let meta =
                if stored == "meta" { manifest.get_mut("meta") } else { manifest.get_mut("pending").and_then(|pending| pending.get_mut("meta")) };
            let Some(meta) = meta.and_then(Value::as_object_mut) else {
                continue;
            };
            let names_it = meta.get("docId").and_then(Value::as_str) == Some(&folder.file_id);
            if names_it && meta.get("fileId").and_then(Value::as_str) != Some(&folder.file_id) {
                meta.insert("fileId".into(), Value::String(folder.file_id.clone()));
                changed = true;
            }
        }
        changed |= name_generations(&mut manifest);
        if let Some(object) = manifest.as_object_mut()
            && !object.contains_key("file")
            && let Some(file) = bound_file_of(root, index, &folder.file_id)
        {
            object.insert("file".into(), serde_json::to_value(file).map_err(io::Error::other)?);
            changed = true;
        }
        if changed {
            let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?;
            bytes.push(b'\n');
            assert_safe(root, &path, true)?;
            write_atomically_at(&path, &bytes, folder.written)?;
        }
    }
    if left > 0 {
        eprintln!("document data: {left} documents are of an older layout; they are moved as they are");
    }
    Ok(())
}

/// Gives the manifest's record and its write in flight a generation when they have none (written
/// before generations were kept), the one in flight the greater; answers whether it gave one.
fn name_generations(manifest: &mut Value) -> bool {
    let has = |record: &Value| record.get("generation").and_then(Value::as_u64).is_some_and(|generation| generation > 0);
    let now = crate::now_ms().max(1);
    let mut given = false;
    let mut current = manifest.get("generation").and_then(Value::as_u64).unwrap_or_default();
    if !has(manifest)
        && let Some(object) = manifest.as_object_mut()
    {
        object.insert("generation".into(), json!(now));
        (current, given) = (now, true);
    }
    if let Some(pending) = manifest.get_mut("pending").filter(|pending| !has(pending)).and_then(Value::as_object_mut) {
        pending.insert("generation".into(), json!(now.max(current.saturating_add(1))));
        given = true;
    }
    given
}

/// The hash and size of the workspace file `index` binds `file_id` to (not a
/// deleted path), as a write records them (`recognize::bound_file`); `None`
/// when it binds none or the file does not read.
fn bound_file_of(root: &Path, index: &BTreeMap<String, String>, file_id: &str) -> Option<recognize::BoundFile> {
    let path = index.iter().filter(|(path, id)| *id == file_id && moved_path(path).is_none()).map(|(path, _)| path).next()?;
    recognize::bound_file(root, &json!({ "path": path }), None)
}

/// When a document's manifest was last written.
fn written_at(root: &Path, folder: &Path) -> io::Result<Option<SystemTime>> {
    let path = folder.join(META_FILE);
    assert_safe(root, &path, true)?;
    match fs::metadata(&path) {
        Ok(metadata) => Ok(Some(metadata.modified()?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Moves into `new` what it lacks of `old` (see the module); `folders` and the index paths `merged`
/// does not name are what no merge took yet.
fn merge(root: &Path, old: &Path, new: &Path, folders: &[Folder], merged: &Merged) -> io::Result<()> {
    let new_index_path = new.join(INDEX_FILE);
    // Held from the first read of the store's index to its write, against
    // another process giving a file an id meanwhile.
    let _index_lock = lock::FileLock::acquire(&new.join(INDEX_LOCK))?;
    let mut index = match read_confined(root, &new_index_path)? {
        Some(bytes) => read_index(&bytes)?,
        None => BTreeMap::new(),
    };
    let old_index = match read_confined(root, &old.join(INDEX_FILE))? {
        Some(bytes) => read_index(&bytes)?,
        None => BTreeMap::new(),
    };
    let mut paths = old_index.clone();
    paths.retain(|path, file_id| merged.entries.get(path) != Some(file_id));
    if folders.is_empty() && paths.is_empty() {
        return remove_old_store(root, old);
    }
    // The store's index has these somewhere: a path of theirs it does not name was renamed or
    // deleted in it since.
    let known: BTreeSet<String> = index.values().cloned().collect();
    let (mut moved, mut replaced, mut kept) = (0usize, 0usize, 0usize);
    for folder in folders {
        let from = old.join(&folder.name);
        let to = new.join(&folder.name);
        assert_safe(root, &to, true)?;
        match fs::symlink_metadata(&to) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::rename(&from, &to)?;
                moved += 1;
            }
            Err(error) => return Err(error),
            Ok(metadata) if !metadata.is_dir() => {
                return Err(doubt(format!("{DATA_DIR}/{} is not a folder", folder.name)));
            }
            Ok(_) => {
                if prefer(root, &from, &to, &folder.file_id, folder.written)? {
                    // The older copy goes where the newer one was, so both are kept.
                    let aside = old.join(swap_name(&folder.name));
                    fs::rename(&to, &aside)?;
                    fs::rename(&from, &to)?;
                    fs::rename(&aside, &from)?;
                    replaced += 1;
                } else {
                    kept += 1;
                }
            }
        }
    }
    let mut added = 0usize;
    for (path, file_id) in paths {
        if known.contains(&file_id) {
            continue;
        }
        let path = moved_path(&path).unwrap_or(path);
        let bound = match index.get(&path) {
            None => {
                index.insert(path, file_id);
                added += 1;
                continue;
            }
            Some(bound) => bound.clone(),
        };
        added += 1;
        if holds_document_data(root, new, &bound)? {
            // Both are documents: the path keeps the store's, and the older
            // store's stays reachable, kept like a deleted file's.
            eprintln!(
                "document data: {path} names {bound} in {DATA_DIR}/ and {file_id} in {OLD_STORE_DIR}/; {file_id} is kept as a deleted document"
            );
            index.insert(deleted_path(&file_id), file_id);
        } else {
            // The store gave the path an id it keeps nothing under (or only
            // drafts) since the older store was left: the path gets its
            // document back.
            eprintln!(
                "document data: {path} names {bound} in {DATA_DIR}/, which holds no document data, and {file_id} in {OLD_STORE_DIR}/; {path} is {file_id} again"
            );
            if folder_exists(root, new, &bound)? {
                index.insert(deleted_path(&bound), bound);
            }
            index.insert(path, file_id);
        }
    }
    if added > 0 {
        write_index(root, &new_index_path, &index)?;
    }
    eprintln!(
        "document data: merged {OLD_STORE_DIR}/ into {DATA_DIR}/: {moved} documents moved, {replaced} replaced by a newer copy, {kept} already newer, {added} index paths added"
    );
    remove_old_store(root, old)?;
    if old.exists() {
        Merged::write(root, old, old_index)?;
        eprintln!("document data: {} older copies stay in {OLD_STORE_DIR}/", replaced + kept);
    }
    Ok(())
}

/// Where the index keeps a document whose file is gone (`documentIndex.ts`).
fn deleted_path(file_id: &str) -> String {
    format!("{DATA_DIR}/deleted/{file_id}")
}

/// Whether `store` has a folder for `file_id`.
fn folder_exists(root: &Path, store: &Path, file_id: &str) -> io::Result<bool> {
    is_folder(root, &store.join(file_id.replace(':', "%3A")))
}

/// What a document folder may hold without holding the document's data: the
/// drafts an agent keeps before the document is opened.
const DRAFTS_ONLY: [&str; 2] = ["drafts", "drafts.lock"];

/// Whether `store` keeps data of `file_id`: its folder holds anything but drafts.
fn holds_document_data(root: &Path, store: &Path, file_id: &str) -> io::Result<bool> {
    if !folder_exists(root, store, file_id)? {
        return Ok(false);
    }
    for item in fs::read_dir(store.join(file_id.replace(':', "%3A")))? {
        let name = item?.file_name().to_string_lossy().into_owned();
        if !DRAFTS_ONLY.contains(&name.as_str()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether what is in `dir` is whole: its manifest reads and names the state
/// in place, or the comments stored alone (see `entry`).
fn is_whole(root: &Path, dir: &Path, file_id: &str) -> bool {
    matches!(entry::read_data(root, dir, file_id), Data::Entry(_) | Data::Comments { .. })
}

/// Whether `candidate` should be the store's copy rather than `other`: the
/// one that reads whole, else the newer by its manifest
/// (`candidate_written`, or when its manifest was last written).
fn prefer(root: &Path, candidate: &Path, other: &Path, file_id: &str, candidate_written: Option<SystemTime>) -> io::Result<bool> {
    Ok(match (is_whole(root, candidate, file_id), is_whole(root, other, file_id)) {
        (true, false) => true,
        (false, true) => false,
        _ => candidate_written > written_at(root, other)?,
    })
}

/// The name a document folder is set aside under during a swap.
fn swap_name(folder: &str) -> String {
    format!(".{folder}.swap")
}

/// Whether `path` is a folder; `false` when there is nothing; a doubt when it
/// is something else.
fn is_folder(root: &Path, path: &Path) -> io::Result<bool> {
    assert_safe(root, path, true)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(doubt(format!("{} is not a folder", path.display()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Puts right each swap a run stopped in (see the module).
fn recover_swaps(root: &Path, old: &Path, new: &Path) -> io::Result<()> {
    let mut swapped = Vec::new();
    for item in fs::read_dir(old)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        let folder = name.strip_prefix('.').and_then(|rest| rest.strip_suffix(".swap")).filter(|folder| file_id_of(folder).is_some());
        if let Some(folder) = folder
            && item.file_type()?.is_dir()
        {
            swapped.push(folder.to_owned());
        }
    }
    swapped.sort();
    for folder in swapped {
        recover_swap(root, old, new, &folder)?;
    }
    Ok(())
}

/// Puts right the swap of one document. The swap renames, in order, the
/// store's copy to `aside`, the older store's copy to the store, `aside` to the
/// older store; whatever step it stopped at, two copies are left and each is
/// only renamed here.
fn recover_swap(root: &Path, old: &Path, new: &Path, folder: &str) -> io::Result<()> {
    let Some(file_id) = file_id_of(folder) else {
        return Ok(());
    };
    let aside = old.join(swap_name(folder));
    let older = old.join(folder);
    let store = new.join(folder);
    assert_safe(root, &aside, false)?;
    let said = |what: &str| {
        eprintln!("document data: a move of {folder} stopped halfway; {what} (both copies are kept)");
    };
    match (is_folder(root, &older)?, is_folder(root, &store)?) {
        (true, true) => Err(doubt(format!(
            "{OLD_STORE_DIR}/{} is left from a move that stopped, and both {OLD_STORE_DIR}/{folder} and {DATA_DIR}/{folder} are there too",
            swap_name(folder)
        ))),
        (false, false) => {
            fs::rename(&aside, &store)?;
            said("its only copy is put back in the store");
            Ok(())
        }
        // Stopped after the first rename: the older store's copy was to come in.
        (true, false) => {
            let written = written_at(root, &older)?;
            if prefer(root, &older, &aside, &file_id, written)? {
                fs::rename(&older, &store)?;
                fs::rename(&aside, &older)?;
                said("the swap is finished");
            } else {
                fs::rename(&aside, &store)?;
                said("the swap is undone");
            }
            Ok(())
        }
        // Stopped after the second rename: the store's copy was to go to the older store.
        (false, true) => {
            let written = written_at(root, &store)?;
            if prefer(root, &store, &aside, &file_id, written)? {
                fs::rename(&aside, &older)?;
                said("the swap is finished");
            } else {
                fs::rename(&store, &older)?;
                fs::rename(&aside, &store)?;
                said("the swap is undone");
            }
            Ok(())
        }
    }
}

/// Removes the old store once it holds no document, only its own files.
fn remove_old_store(root: &Path, old: &Path) -> io::Result<()> {
    for item in fs::read_dir(old)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        let own = name == INDEX_FILE
            || name == LOCK_FILE
            || name == GITIGNORE_FILE
            || name == MERGED_FILE
            || (name.starts_with('.') && name.ends_with(".tmp"));
        if !own || item.file_type()?.is_dir() {
            return Ok(());
        }
    }
    assert_safe(root, old, false)?;
    fs::remove_dir_all(old)
}

/// Deletes what no Kition uses any more (`REPLACED`), saying what went.
fn remove_replaced(root: &Path) {
    for relative in REPLACED {
        let path: PathBuf = join_relative(root, relative);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        let removed = assert_safe(root, &path, true).and_then(|_| if metadata.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) });
        match removed {
            Ok(()) => eprintln!("document data: removed {relative}, which Kition no longer uses"),
            Err(error) => eprintln!("document data: could not remove {relative}: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::STATE_FILE;

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("workspace");
        ok(fs::create_dir_all(&root));
        (temp, root)
    }

    fn me() -> LockRecord {
        LockRecord { format: 1, instance: "me".into(), pid: std::process::id(), host: "here".into(), started: 0, heartbeat: 0 }
    }

    fn put_entry(store: &Path, file_id: &str, state: &[u8]) {
        let folder = store.join(file_id.replace(':', "%3A"));
        let manifest = json!({
            "format": FORMAT,
            "meta": { "docId": file_id, "kit": "kit.note", "path": "a.md", "fileStamp": "v1" },
            "state": { "sha256": crate::sha256_hex(state), "size": state.len() },
            "version": "v",
        });
        put_folder(&folder, &manifest, state);
    }

    fn put_folder(folder: &Path, manifest: &Value, state: &[u8]) {
        ok(fs::create_dir_all(folder));
        ok(fs::write(folder.join(STATE_FILE), state));
        ok(fs::write(folder.join(META_FILE), manifest.to_string()));
    }

    /// A copy of `file_id` in `folder` as the store writes it; with `whole`
    /// false, its manifest names another state than the one in place.
    fn put_copy(folder: &Path, file_id: &str, state: &[u8], whole: bool) {
        let named: &[u8] = if whole { state } else { b"something else" };
        let manifest = json!({
            "format": FORMAT,
            "meta": { "fileId": file_id, "docId": file_id, "kit": "kit.note", "path": "a.md" },
            "state": { "sha256": crate::sha256_hex(named), "size": named.len() },
            "version": "v",
        });
        put_folder(folder, &manifest, state);
        // Manifest times are compared: keep the copies apart.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    fn state_in(folder: &Path) -> Vec<u8> {
        ok(fs::read(folder.join(STATE_FILE)))
    }

    fn put_index(store: &Path, entries: Value) {
        ok(fs::create_dir_all(store));
        ok(fs::write(store.join(INDEX_FILE), json!({ "format": 1, "entries": entries }).to_string()));
    }

    fn meta_of(store: &Path, folder: &str) -> Value {
        let bytes = ok(fs::read(store.join(folder).join(META_FILE)));
        serde_json::from_slice::<Value>(&bytes).unwrap_or_default()["meta"].clone()
    }

    #[test]
    fn renames_the_old_store_and_names_file_ids() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        put_index(&old, json!({ "a.md": "d1", ".kition/docs/deleted/urn:x": "urn:x" }));
        put_entry(&old, "d1", b"one");
        put_entry(&old, "urn:x", b"two");
        ok(fs::create_dir_all(root.join(".kition/replicas/abc")));
        ok(fs::write(root.join(".kition/dsh-reviews.json"), b"{}"));
        ok(run(&root, &me()));
        let new = store_dir(&root);
        assert!(!old.exists());
        assert_eq!(meta_of(&new, "d1")["fileId"], json!("d1"));
        assert_eq!(meta_of(&new, "d1")["docId"], json!("d1"));
        assert_eq!(meta_of(&new, "urn%3Ax")["fileId"], json!("urn:x"));
        let index = ok(read_index(&ok(fs::read(new.join(INDEX_FILE)))));
        assert_eq!(index.get(".kition/data/deleted/urn:x"), Some(&"urn:x".to_owned()));
        assert_eq!(ok(fs::read(new.join("d1").join(STATE_FILE))), b"one".to_vec());
        assert!(!root.join(".kition/replicas").exists());
        assert!(!root.join(".kition/dsh-reviews.json").exists());
        // Nothing left to move: a second run changes nothing.
        ok(run(&root, &me()));
        assert!(new.join("d1").exists());
    }

    #[test]
    fn merges_into_an_existing_store_and_keeps_older_copies() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        let new = store_dir(&root);
        put_index(&old, json!({ "a.md": "d1", "b.md": "d2" }));
        put_index(&new, json!({ "a.md": "d1" }));
        put_entry(&new, "d1", b"new");
        std::thread::sleep(std::time::Duration::from_millis(20));
        put_entry(&old, "d1", b"old but newer");
        put_entry(&old, "d2", b"only old");
        ok(run(&root, &me()));
        assert_eq!(ok(fs::read(new.join("d1").join(STATE_FILE))), b"old but newer".to_vec());
        assert_eq!(ok(fs::read(old.join("d1").join(STATE_FILE))), b"new".to_vec());
        assert_eq!(ok(fs::read(new.join("d2").join(STATE_FILE))), b"only old".to_vec());
        let index = ok(read_index(&ok(fs::read(new.join(INDEX_FILE)))));
        assert_eq!(index.len(), 2);
        assert!(!old.join(LOCK_FILE).exists());
    }

    /// The older store's copy that a merge kept out keeps losing at the next
    /// runs: naming its file id does not make it look newer.
    #[test]
    fn keeps_the_same_copy_run_after_run() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        let new = store_dir(&root);
        put_index(&old, json!({ "a.md": "d1" }));
        put_index(&new, json!({ "a.md": "d1" }));
        put_entry(&old, "d1", b"older");
        std::thread::sleep(std::time::Duration::from_millis(20));
        put_copy(&new.join("d1"), "d1", b"newer", true);
        for run_number in 0..3 {
            ok(run(&root, &me()));
            assert_eq!(state_in(&new.join("d1")), b"newer".to_vec(), "run {run_number}");
            assert_eq!(state_in(&old.join("d1")), b"older".to_vec(), "run {run_number}");
            assert_eq!(meta_of(&old, "d1")["fileId"], json!("d1"));
        }
    }

    /// A document written before generations were kept has one once it is moved, its write in flight
    /// too: whoever read the file before the move, when the store held nothing for it, does not
    /// write over it.
    #[test]
    fn a_moved_document_is_not_written_over_by_who_read_nothing() {
        for merged in [false, true] {
            let (_temp, root) = workspace();
            let old = root.join(OLD_STORE_DIR);
            if merged {
                put_index(&store_dir(&root), json!({}));
            }
            put_index(&old, json!({ "a.md": "d1", "b.md": "d2" }));
            put_entry(&old, "d1", b"one");
            // Stopped after renaming its state: the folder holds the pending record.
            put_entry(&old, "d2", b"before");
            let path = old.join("d2").join(META_FILE);
            let mut manifest: Value = serde_json::from_slice(&ok(fs::read(&path))).unwrap_or_default();
            let mut pending = manifest.clone();
            pending["state"] = json!({ "sha256": crate::sha256_hex(b"after"), "size": 5 });
            manifest["pending"] = pending;
            ok(fs::write(&path, manifest.to_string()));
            ok(fs::write(old.join("d2").join(STATE_FILE), b"after"));
            let written = ok(written_at(&root, &old.join("d1")));

            let store = crate::DocumentStore::new(&root);
            assert!(ok(store.generation("d1")).is_none(), "nothing read before the move");
            ok(run(&root, &me()));
            assert_eq!(ok(written_at(&root, &store_dir(&root).join("d1"))), written, "a merge still compares its own time");
            // Another process, whose lock the move took in its name, has gone.
            ok(fs::remove_file(store_dir(&root).join(LOCK_FILE)));
            for (file_id, state) in [("d1", &b"one"[..]), ("d2", b"after")] {
                assert!(!ok(store.generation(file_id)).is_none(), "{file_id}");
                let meta = json!({ "fileId": file_id, "kit": "kit.note", "path": "a.md" });
                let refused = store.write_comments(crate::Access::Writer, file_id, &meta, b"{}", Some(crate::Generation::NONE));
                assert!(refused.is_err_and(|error| crate::conflict_of(&error).is_some()), "{file_id}");
                assert_eq!(ok(store.read_entry(file_id)).map(|entry| entry.snapshot).as_deref(), Some(state));
            }
        }
    }

    /// A document the migration moves records the hash of the file the old
    /// index binds it to, so a file renamed outside Kition is recognised.
    #[test]
    fn records_the_bound_file_of_a_moved_document() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        ok(fs::write(root.join("a.md"), b"# A\n"));
        put_index(&old, json!({ "a.md": "d1", ".kition/docs/deleted/d2": "d2" }));
        put_entry(&old, "d1", b"one");
        put_entry(&old, "d2", b"two");
        ok(run(&root, &me()));
        let manifest = |folder: &str| {
            let bytes = ok(fs::read(store_dir(&root).join(folder).join(META_FILE)));
            serde_json::from_slice::<Value>(&bytes).unwrap_or_default()
        };
        let file = manifest("d1")["file"].clone();
        assert_eq!((file["sha256"].clone(), file["size"].clone()), (json!(crate::sha256_hex(b"# A\n")), json!(4)));
        assert_eq!(manifest("d2").get("file"), None);
    }

    /// A path the store already gave another id: the older store's document
    /// gets it back when that id keeps nothing (or only drafts), else stays
    /// reachable as a deleted document.
    #[test]
    fn a_path_bound_to_a_new_id_keeps_the_older_document_reachable() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        let new = store_dir(&root);
        put_index(&old, json!({ "a.md": "d1", "b.md": "d2" }));
        put_index(&new, json!({ "a.md": "n1", "b.md": "n2" }));
        put_entry(&old, "d1", b"one");
        put_entry(&old, "d2", b"two");
        // n1: only an agent's drafts; n2: a document.
        ok(fs::create_dir_all(new.join("n1/drafts")));
        put_copy(&new.join("n2"), "n2", b"n2", true);
        ok(run(&root, &me()));
        let index = ok(read_index(&ok(fs::read(new.join(INDEX_FILE)))));
        assert_eq!(index.get("a.md"), Some(&"d1".to_owned()));
        assert_eq!(index.get(".kition/data/deleted/n1"), Some(&"n1".to_owned()));
        assert_eq!(index.get("b.md"), Some(&"n2".to_owned()));
        assert_eq!(index.get(".kition/data/deleted/d2"), Some(&"d2".to_owned()));
        assert_eq!(state_in(&new.join("d2")), b"two".to_vec());
    }

    #[test]
    fn leaves_both_in_place_on_doubt() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        put_entry(&old, "d1", b"one");
        ok(fs::write(old.join(INDEX_FILE), b"garbage"));
        assert!(run(&root, &me()).is_err());
        assert!(old.join("d1").join(STATE_FILE).exists());
        assert!(!store_dir(&root).exists());
        // Another live Kition holding the old store's lock.
        put_index(&old, json!({}));
        let other = LockRecord { instance: "other".into(), heartbeat: crate::now_ms(), host: "elsewhere".into(), ..me() };
        ok(fs::write(old.join(LOCK_FILE), ok(serde_json::to_vec(&other).map_err(io::Error::other))));
        assert!(run(&root, &me()).is_err());
        assert!(old.join("d1").exists());
        assert!(!store_dir(&root).exists());
    }

    /// A workspace with both stores, as a merge that stopped in a swap of
    /// `d1` finds it.
    fn stopped_swap() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let (temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        let new = store_dir(&root);
        put_index(&old, json!({ "a.md": "d1" }));
        put_index(&new, json!({ "a.md": "d1" }));
        (temp, root, old, new)
    }

    #[test]
    fn finishes_a_swap_that_stopped_after_setting_the_store_copy_aside() {
        let (_temp, root, old, new) = stopped_swap();
        put_copy(&old.join(".d1.swap"), "d1", b"store copy", true);
        put_copy(&old.join("d1"), "d1", b"newer copy", true);
        ok(run(&root, &me()));
        assert_eq!(state_in(&new.join("d1")), b"newer copy".to_vec());
        assert_eq!(state_in(&old.join("d1")), b"store copy".to_vec());
        assert!(!old.join(".d1.swap").exists());
    }

    #[test]
    fn finishes_a_swap_that_stopped_after_moving_the_newer_copy_in() {
        let (_temp, root, old, new) = stopped_swap();
        put_copy(&old.join(".d1.swap"), "d1", b"store copy", true);
        put_copy(&new.join("d1"), "d1", b"newer copy", true);
        ok(run(&root, &me()));
        assert_eq!(state_in(&new.join("d1")), b"newer copy".to_vec());
        assert_eq!(state_in(&old.join("d1")), b"store copy".to_vec());
        assert!(!old.join(".d1.swap").exists());
    }

    #[test]
    fn undoes_a_swap_whose_incoming_copy_is_not_whole() {
        // Stopped after the first rename.
        let (_temp, root, old, new) = stopped_swap();
        put_copy(&old.join(".d1.swap"), "d1", b"store copy", true);
        put_copy(&old.join("d1"), "d1", b"newer but broken", false);
        ok(run(&root, &me()));
        assert_eq!(state_in(&new.join("d1")), b"store copy".to_vec());
        assert_eq!(state_in(&old.join("d1")), b"newer but broken".to_vec());
        assert!(!old.join(".d1.swap").exists());
        // Stopped after the second rename.
        let (_temp, root, old, new) = stopped_swap();
        put_copy(&old.join(".d1.swap"), "d1", b"store copy", true);
        put_copy(&new.join("d1"), "d1", b"newer but broken", false);
        ok(run(&root, &me()));
        assert_eq!(state_in(&new.join("d1")), b"store copy".to_vec());
        assert_eq!(state_in(&old.join("d1")), b"newer but broken".to_vec());
        assert!(!old.join(".d1.swap").exists());
    }

    #[test]
    fn puts_back_a_swapped_copy_that_is_the_only_one() {
        let (_temp, root, old, new) = stopped_swap();
        put_copy(&old.join(".d1.swap"), "d1", b"only copy", true);
        ok(run(&root, &me()));
        assert_eq!(state_in(&new.join("d1")), b"only copy".to_vec());
        assert!(!old.exists());
    }

    #[test]
    fn leaves_three_copies_as_they_are() {
        let (_temp, root, old, new) = stopped_swap();
        put_copy(&old.join(".d1.swap"), "d1", b"one", true);
        put_copy(&old.join("d1"), "d1", b"two", true);
        put_copy(&new.join("d1"), "d1", b"three", true);
        assert!(run(&root, &me()).is_err());
        assert_eq!(state_in(&old.join(".d1.swap")), b"one".to_vec());
        assert_eq!(state_in(&old.join("d1")), b"two".to_vec());
        assert_eq!(state_in(&new.join("d1")), b"three".to_vec());
    }

    /// A file renamed after a merge that left an older copy behind: a new file at its old path is a
    /// new document, at this Kition's merge and in a workspace merged before merges were recorded.
    #[test]
    fn a_path_the_store_renamed_is_not_bound_again() {
        for recorded in [true, false] {
            let (_temp, root) = workspace();
            let old = root.join(OLD_STORE_DIR);
            let new = store_dir(&root);
            put_index(&old, json!({ "a.md": "d1" }));
            put_index(&new, json!({ "a.md": "d1" }));
            put_copy(&old.join("d1"), "d1", b"older", true);
            put_copy(&new.join("d1"), "d1", b"newer", true);
            if recorded {
                ok(run(&root, &me()));
            }
            put_index(&new, json!({ "b.md": "d1" }));
            ok(fs::write(root.join("a.md"), b"unrelated"));
            ok(run(&root, &me()));
            let index = ok(read_index(&ok(fs::read(new.join(INDEX_FILE)))));
            assert_eq!(index, BTreeMap::from([("b.md".to_owned(), "d1".to_owned())]), "recorded: {recorded}");
        }
    }

    /// A document deleted for good after a merge does not come back from the copy the merge left; one
    /// an older Kition wrote there since is merged.
    #[test]
    fn a_merged_copy_is_taken_again_only_when_it_changed() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        let new = store_dir(&root);
        put_index(&old, json!({ "a.md": "d1" }));
        put_index(&new, json!({ "a.md": "d1" }));
        put_copy(&old.join("d1"), "d1", b"older", true);
        put_copy(&new.join("d1"), "d1", b"newer", true);
        ok(run(&root, &me()));
        ok(fs::remove_dir_all(new.join("d1")));
        put_index(&new, json!({}));
        ok(run(&root, &me()));
        assert!(!new.join("d1").exists());
        assert_eq!(state_in(&old.join("d1")), b"older".to_vec());
        assert!(ok(read_index(&ok(fs::read(new.join(INDEX_FILE))))).is_empty());

        put_copy(&old.join("d1"), "d1", b"written since", true);
        put_index(&old, json!({ "a.md": "d1", "c.md": "d3" }));
        put_copy(&old.join("d3"), "d3", b"three", true);
        ok(run(&root, &me()));
        assert_eq!(state_in(&new.join("d1")), b"written since".to_vec());
        assert_eq!(state_in(&new.join("d3")), b"three".to_vec());
        let index = ok(read_index(&ok(fs::read(new.join(INDEX_FILE)))));
        assert_eq!(index.get("c.md"), Some(&"d3".to_owned()));
    }

    /// Comments stored alone, without a state (standard D5), are whole: an older state does not take
    /// their place.
    #[test]
    fn newer_comments_stored_alone_are_kept_over_an_older_state() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        put_index(&old, json!({ "a.md": "d1" }));
        put_copy(&old.join("d1"), "d1", b"older state", true);
        let store = crate::DocumentStore::new(&root);
        let meta = json!({ "fileId": "d1", "kit": "kit.note", "path": "a.md" });
        let part = json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": "a".repeat(64) }, "threads": [] }).to_string();
        ok(store.write_comments(crate::Access::Writer, "d1", &meta, part.as_bytes(), None));
        put_index(&store_dir(&root), json!({ "a.md": "d1" }));
        ok(run(&root, &me()));
        assert_eq!(ok(store.read_comments("d1")), Some(part.into_bytes()));
        assert_eq!(state_in(&old.join("d1")), b"older state".to_vec());
    }

    /// One process moves at a time: another waits until it is done, whatever the two stores' own
    /// locks say.
    #[test]
    fn a_second_process_waits_for_the_move() {
        let (_temp, root) = workspace();
        let old = root.join(OLD_STORE_DIR);
        put_index(&old, json!({ "a.md": "d1" }));
        put_entry(&old, "d1", b"one");
        let moving = ok(lock::FileLock::acquire(&join_relative(&root, MOVE_LOCK)));
        let second = {
            let root = root.clone();
            std::thread::spawn(move || run(&root, &me()))
        };
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!second.is_finished());
        assert!(old.join("d1").exists() && !old.join(LOCK_FILE).exists(), "nothing touched meanwhile");
        drop(moving);
        assert!(second.join().is_ok_and(|moved| moved.is_ok()));
        assert_eq!(state_in(&store_dir(&root).join("d1")), b"one".to_vec());
        assert!(!join_relative(&root, MOVE_LOCK).exists());
    }
}
