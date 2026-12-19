//! Recognising a file renamed, moved, or restored outside Kition by its
//! content (document-data standard section 6, plan I1 and C5).
//!
//! Each write records in the entry's manifest (`meta.json`, field `file`) the
//! SHA-256 and size of the workspace file the entry is bound to, as of that
//! write (`bound_file`). The file is hashed only when its path or stamp
//! changed since the previous write; a write that keeps both (a commenter's,
//! a checkpoint label) keeps the recorded hash.
//!
//! When a workspace path has no index entry (`recognize`), before the
//! renderer gives the file a new id: the entries no existing file holds (their
//! index paths are all gone, including the deleted paths the renderer keeps
//! for 30 days) whose recorded file has the same size and hash as
//! this file are candidates. One → the index binds this path to it (and
//! forgets its old paths); several → the one written last; none → the file is
//! a new document. An entry whose path still exists is never a candidate: a
//! file with the same content as a live document is a copy, and a copy is a
//! new document (I1). Of two copies of a file renamed away, the first opened
//! gets the document back, the other is new (C5).
//!
//! The file is hashed (streaming) only when a candidate has its size; opening
//! an indexed file hashes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::entry::{self, Stored};
use super::{
    Access, INDEX_CONFLICT, entry_dir, is_index_path, lock::now_ms, prepare, read_index,
    write_index,
};
use crate::request::Request;
use crate::workspace::files::resolve_safe;
use crate::workspace::guarded::GuardedWrites;
use crate::workspace::safety::{invalid, join_relative};

/// How often a recognition re-reads the index after another writer changed it.
const INDEX_RETRIES: usize = 3;
const READ_CHUNK: usize = 64 * 1024;

/// The workspace file an entry was bound to as of its last write: the hash and
/// size of its content, and when the write was (milliseconds since the epoch).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundFile {
    pub sha256: String,
    pub size: u64,
    pub written: u64,
}

/// The hash and size of the file at `path`, read in chunks.
fn hash_file(path: &Path) -> io::Result<(String, u64)> {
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
fn workspace_file(root: &Path, path: &str) -> Option<std::path::PathBuf> {
    let resolved = resolve_safe(root, path, false, false).ok()?;
    fs::metadata(&resolved.absolute)
        .is_ok_and(|metadata| metadata.is_file())
        .then_some(resolved.absolute)
}

/// What a write records about the file `meta` names (`meta.path`): the hash of
/// `previous`, the entry's last write, when that named the same path and file
/// stamp, otherwise the file's hash now. `None` when the meta names no file or
/// it cannot be read (the write goes on without one; the document is then
/// recognised by its path only).
pub(super) fn bound_file(
    root: &Path,
    meta: &Value,
    previous: Option<&Stored>,
) -> Option<BoundFile> {
    let text = |meta: &Value, key: &str| meta.get(key).and_then(Value::as_str).map(str::to_owned);
    let path = text(meta, "path")?;
    let written = now_ms();
    if let Some(previous) = previous
        && let Some(file) = &previous.file
        && text(&previous.meta, "path").as_deref() == Some(path.as_str())
        && text(meta, "fileStamp").is_some()
        && text(&previous.meta, "fileStamp") == text(meta, "fileStamp")
    {
        return Some(BoundFile {
            written,
            ..file.clone()
        });
    }
    let absolute = workspace_file(root, &path)?;
    match hash_file(&absolute) {
        Ok((sha256, size)) => Some(BoundFile {
            sha256,
            size,
            written,
        }),
        Err(error) => {
            eprintln!("[document-store] could not hash {path} to record it: {error}");
            None
        }
    }
}

/// The ids no existing file holds: every index path naming them is gone.
fn orphans(root: &Path, entries: &BTreeMap<String, String>) -> BTreeSet<String> {
    let mut live = BTreeSet::new();
    let mut gone = BTreeSet::new();
    for (path, file_id) in entries {
        let exists = fs::metadata(join_relative(root, path)).is_ok_and(|meta| meta.is_file());
        if exists {
            live.insert(file_id.clone());
        } else {
            gone.insert(file_id.clone());
        }
    }
    gone.retain(|file_id| !live.contains(file_id));
    gone
}

/// The file an entry's manifest records, or `None` (no entry, none recorded).
fn recorded_file(root: &Path, locks: &GuardedWrites, file_id: &str) -> Option<BoundFile> {
    let dir = entry_dir(root, file_id).ok()?;
    locks
        .exclusive(&dir, || entry::read_manifest(root, &dir, file_id))
        .ok()
        .flatten()
        .and_then(|manifest| manifest.current.file)
}

/// The id of the workspace file at `path`: the index's, or the id of the
/// document whose file went away with the same content (see the module), now
/// bound to `path`; `None` when it is a new document. A Kition that does not
/// hold the store lock only answers the index's.
pub fn recognize(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    path: &str,
) -> io::Result<Option<String>> {
    let absolute = resolve_safe(root, path, false, false)?.absolute;
    if !is_index_path(path) {
        return Err(invalid("invalid document path"));
    }
    let mut content: Option<(String, u64)> = None;
    for _ in 0..=INDEX_RETRIES {
        let index = read_index(root, locks)?;
        if let Some(file_id) = index.entries.get(path) {
            return Ok(Some(file_id.clone()));
        }
        if access != Access::Writer {
            return Ok(None);
        }
        let size = fs::metadata(&absolute)?.len();
        let candidates: Vec<(String, BoundFile)> = orphans(root, &index.entries)
            .into_iter()
            .filter_map(|file_id| {
                let file = recorded_file(root, locks, &file_id)?;
                (file.size == size).then_some((file_id, file))
            })
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }
        let (sha256, size) = match &content {
            Some(known) => known.clone(),
            None => content.insert(hash_file(&absolute)?).clone(),
        };
        let Some((file_id, _)) = candidates
            .into_iter()
            .filter(|(_, file)| file.sha256 == sha256 && file.size == size)
            .max_by(|(a_id, a), (b_id, b)| a.written.cmp(&b.written).then(b_id.cmp(a_id)))
        else {
            return Ok(None);
        };
        let mut entries = index.entries.clone();
        let before: Vec<String> = entries
            .iter()
            .filter(|(_, id)| **id == file_id)
            .map(|(old, _)| old.clone())
            .collect();
        for old in &before {
            entries.remove(old);
        }
        entries.insert(path.to_owned(), file_id.clone());
        match write_index(root, locks, access, &entries, index.version.as_deref()) {
            Ok(_) => {
                eprintln!(
                    "[document-store] {path} has the content {} last had: it is that document again ({file_id})",
                    before.join(", ")
                );
                return Ok(Some(file_id));
            }
            Err(error) if error.to_string().contains(INDEX_CONFLICT) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(INDEX_CONFLICT))
}

/// `{ path, expected_root? }` to `{ file_id }`, `null` for a new document.
pub fn recognize_request(
    root: &Path,
    locks: &GuardedWrites,
    access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let file_id = recognize(root, locks, access, &request.str("path"))?;
    Ok(json!({ "file_id": file_id }))
}

/// Which of `paths` name something in the workspace: a file, a link, a
/// folder, whatever the workspace's file tree leaves out (hidden names,
/// links, formats no kit opens). A path that is not a workspace path names
/// nothing. What prunes the index asks this before it takes a path's file for
/// gone, so a document whose file is there never loses its data.
pub fn existing(root: &Path, paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| {
            is_index_path(path) && fs::symlink_metadata(join_relative(root, path)).is_ok()
        })
        .cloned()
        .collect()
}

/// `{ paths, expected_root? }` to `{ existing }` (see `existing`).
pub fn existing_request(
    root: &Path,
    _locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let Some(paths) = request.value("paths").and_then(Value::as_array) else {
        return Err(invalid("paths must be a list"));
    };
    let paths: Vec<String> = paths
        .iter()
        .filter_map(|path| path.as_str().map(str::to_owned))
        .collect();
    Ok(json!({ "existing": existing(root, &paths) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::docstore::{Save, Write, write_entry};

    const W: Access = Access::Writer;

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn workspace() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path().join("workspace");
        ok(fs::create_dir_all(&root));
        (dir, root)
    }

    /// Hidden files, links, and formats the file tree does not list exist;
    /// paths outside the workspace do not.
    #[test]
    fn answers_the_paths_that_exist_whatever_the_tree_lists() {
        let (_dir, root) = workspace();
        ok(fs::create_dir_all(root.join(".notes")));
        ok(fs::write(root.join(".notes/a.md"), b"a"));
        ok(fs::write(root.join("data.unknownformat"), b"b"));
        #[cfg(unix)]
        ok(std::os::unix::fs::symlink(
            root.join("data.unknownformat"),
            root.join("link.md"),
        ));
        let paths = [
            ".notes/a.md",
            "data.unknownformat",
            "gone.md",
            "../outside.md",
            "link.md",
        ]
        .map(str::to_owned);
        let mut expected = vec![".notes/a.md".to_owned(), "data.unknownformat".to_owned()];
        if cfg!(unix) {
            expected.push("link.md".to_owned());
        }
        assert_eq!(existing(&root, &paths), expected);
    }

    /// Writes `content` to `path`, a KDM state for it under `file_id`, and the index entry.
    fn document(
        root: &Path,
        locks: &GuardedWrites,
        file_id: &str,
        path: &str,
        content: &[u8],
        stamp: &str,
    ) {
        ok(fs::write(root.join(path), content));
        let meta =
            json!({ "fileId": file_id, "kit": "kit.note", "path": path, "fileStamp": stamp });
        let save = Save {
            write: Write {
                meta: &meta,
                snapshot: b"state",
                version: "v",
                blobs: None,
                comments: None,
            },
            checkpoint: None,
        };
        ok(write_entry(root, locks, W, file_id, save));
        let mut index = ok(read_index(root, locks));
        index.entries.insert(path.to_owned(), file_id.to_owned());
        ok(write_index(
            root,
            locks,
            W,
            &index.entries,
            index.version.as_deref(),
        ));
    }

    fn entries(root: &Path, locks: &GuardedWrites) -> Vec<(String, String)> {
        ok(read_index(root, locks)).entries.into_iter().collect()
    }

    fn pair(path: &str, file_id: &str) -> (String, String) {
        (path.to_owned(), file_id.to_owned())
    }

    #[test]
    fn records_the_bound_file_in_the_manifest() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-a", "a.md", b"hello", "s1");
        let file = recorded_file(&root, &locks, "doc-a").unwrap_or_else(|| panic!("no file"));
        assert_eq!(
            (file.sha256.as_str(), file.size),
            (
                "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
                5
            )
        );
        // The same stamp keeps the recorded hash; another stamp hashes the file again.
        ok(fs::write(root.join("a.md"), b"changed"));
        document(&root, &locks, "doc-a", "a.md", b"changed", "s1");
        assert_eq!(
            recorded_file(&root, &locks, "doc-a").map(|file| file.size),
            Some(5)
        );
        document(&root, &locks, "doc-a", "a.md", b"changed", "s2");
        assert_eq!(
            recorded_file(&root, &locks, "doc-a").map(|file| file.size),
            Some(7)
        );
    }

    #[test]
    fn recognises_a_file_renamed_outside_kition() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-a", "a.md", b"hello", "s1");
        ok(fs::rename(root.join("a.md"), root.join("b.md")));
        assert_eq!(
            ok(recognize(&root, &locks, W, "b.md")).as_deref(),
            Some("doc-a")
        );
        assert_eq!(entries(&root, &locks), vec![pair("b.md", "doc-a")]);
        // Indexed now: answered from the index.
        assert_eq!(
            ok(recognize(&root, &locks, W, "b.md")).as_deref(),
            Some("doc-a")
        );
    }

    #[test]
    fn recognises_a_file_the_renderer_marked_deleted() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-a", "a.md", b"hello", "s1");
        let index = ok(read_index(&root, &locks));
        let buried = BTreeMap::from([pair(".kition/data/deleted/doc-a", "doc-a")]);
        ok(write_index(
            &root,
            &locks,
            W,
            &buried,
            index.version.as_deref(),
        ));
        ok(fs::rename(root.join("a.md"), root.join("restored.md")));
        assert_eq!(
            ok(recognize(&root, &locks, W, "restored.md")).as_deref(),
            Some("doc-a")
        );
        assert_eq!(entries(&root, &locks), vec![pair("restored.md", "doc-a")]);
    }

    #[test]
    fn a_copy_or_a_changed_file_is_a_new_document() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-a", "a.md", b"hello", "s1");
        ok(fs::copy(root.join("a.md"), root.join("copy.md")));
        assert_eq!(ok(recognize(&root, &locks, W, "copy.md")), None);
        ok(fs::rename(root.join("a.md"), root.join("b.md")));
        ok(fs::write(root.join("b.md"), b"hellO"));
        assert_eq!(ok(recognize(&root, &locks, W, "b.md")), None);
        assert_eq!(entries(&root, &locks), vec![pair("a.md", "doc-a")]);
    }

    #[test]
    fn the_first_of_two_copies_gets_the_document_back() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-a", "a.md", b"hello", "s1");
        ok(fs::rename(root.join("a.md"), root.join("b.md")));
        ok(fs::copy(root.join("b.md"), root.join("c.md")));
        assert_eq!(
            ok(recognize(&root, &locks, W, "c.md")).as_deref(),
            Some("doc-a")
        );
        assert_eq!(ok(recognize(&root, &locks, W, "b.md")), None);
    }

    #[test]
    fn of_several_candidates_takes_the_one_written_last() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-old", "old.md", b"same", "s1");
        std::thread::sleep(std::time::Duration::from_millis(5));
        document(&root, &locks, "doc-new", "new.md", b"same", "s1");
        ok(fs::remove_file(root.join("old.md")));
        ok(fs::rename(root.join("new.md"), root.join("moved.md")));
        assert_eq!(
            ok(recognize(&root, &locks, W, "moved.md")).as_deref(),
            Some("doc-new")
        );
        assert_eq!(
            entries(&root, &locks),
            vec![pair("moved.md", "doc-new"), pair("old.md", "doc-old")]
        );
    }

    #[test]
    fn a_read_only_kition_only_answers_the_index() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        document(&root, &locks, "doc-a", "a.md", b"hello", "s1");
        ok(fs::rename(root.join("a.md"), root.join("b.md")));
        assert_eq!(ok(recognize(&root, &locks, Access::ReadOnly, "b.md")), None);
        assert_eq!(entries(&root, &locks), vec![pair("a.md", "doc-a")]);
    }
}
