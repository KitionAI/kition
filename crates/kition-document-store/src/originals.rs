// Copied from kition-sdk crates/kition-document-store/src/originals.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A person's file as it was before Kition wrote over it (document-data standard, D20).
//!
//! A kit writes a file again as its model holds it, and an editor saves by itself: what the kit does
//! not know leaves the file with the first change. So the host that replaces a file keeps the one
//! that was there first, unless Kition wrote it itself:
//!
//! ```text
//! <fileId>/
//!   originals.json          { "format": 1, "written": { sha256, size, stamp }, "kept": [ { sha256, size, name, at } ] }
//!   originals/<sha256>      the bytes
//! <fileId>.originals.lock   held while they change
//! ```
//!
//! `written` is the file as Kition last wrote it, so a file with that stamp ([`file_stamp`]) or that
//! hash is not kept. A save calls [`Originals::keep`] just before it replaces the file and
//! [`Originals::written`] just after. What is kept is a copy, never a second name of the file: another
//! program may write into the file itself.
//!
//! Any process may keep an original, the store's writer or not: an agent without an editor saves
//! beside Kition Desktop. No kit reads them, and no package carries them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::lock::FileLock;
use crate::recognize::hash_file;
use crate::safety::{assert_safe, invalid, read_confined, sync_directory, write_atomically};
use crate::{damaged, file_stamp, now_ms};

/// The folder of a document's originals, in its folder.
pub const ORIGINALS_DIR: &str = "originals";
/// The format of `originals.json`.
pub const ORIGINALS_FORMAT: u64 = 1;
/// The originals kept of one document: the first, and the newest others.
pub const MAX_ORIGINALS: usize = 3;
/// No original with that hash is kept of the document.
pub const ORIGINAL_NOT_FOUND: &str = "DOCUMENT_ORIGINAL_NOT_FOUND";

const LIST_FILE: &str = "originals.json";

/// A file as it was before Kition wrote over it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub sha256: String,
    pub size: u64,
    /// The file's name then.
    pub name: String,
    /// When it was kept, in milliseconds since the epoch.
    pub at: u64,
}

/// The file as Kition last wrote it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Written {
    sha256: String,
    size: u64,
    stamp: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct List {
    format: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    written: Option<Written>,
    #[serde(default)]
    kept: Vec<Original>,
}

/// The originals of one document.
#[derive(Clone, Debug)]
pub struct Originals {
    /// The folder nothing here leaves: the workspace, or a host's own data folder.
    root: PathBuf,
    dir: PathBuf,
}

impl Originals {
    pub(crate) fn of_entry(root: &Path, dir: PathBuf) -> Self {
        Self { root: root.to_path_buf(), dir }
    }

    /// The originals of `file`, a file of no workspace, kept in `data`, a folder of the host's own
    /// for them. They are the ones of that path.
    pub fn outside(data: &Path, file: &Path) -> io::Result<Self> {
        let real = fs::canonicalize(file)?;
        fs::create_dir_all(data)?;
        let name = hex::encode(Sha256::digest(real.as_os_str().as_encoded_bytes()));
        Ok(Self { root: data.to_path_buf(), dir: data.join(name) })
    }

    /// Keeps `file` as it is now, just before a save replaces it, unless Kition wrote it or it is
    /// kept already. A file that is not there is nothing to keep.
    pub fn keep(&self, file: &Path) -> io::Result<()> {
        let stamp = match fs::metadata(file) {
            Ok(metadata) => file_stamp(&metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let ours = |list: &List| list.written.as_ref().is_some_and(|written| written.stamp == stamp);
        if ours(&self.read()?) {
            return Ok(());
        }
        let _lock = self.lock()?;
        let mut list = self.read()?;
        if ours(&list) {
            return Ok(());
        }
        let folder = self.folder()?;
        fs::create_dir_all(&folder)?;
        let taken = folder.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let kept = (|| {
            take(file, &taken)?;
            let (sha256, size) = hash_file(&taken)?;
            if list.written.as_ref().is_some_and(|written| written.sha256 == sha256) || list.kept.iter().any(|kept| kept.sha256 == sha256) {
                return Ok(());
            }
            fs::rename(&taken, folder.join(&sha256))?;
            sync_directory(&folder);
            let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            list.kept.push(Original { sha256, size, name, at: now_ms() });
            let dropped: Vec<Original> = match list.kept.len().checked_sub(MAX_ORIGINALS) {
                Some(more) => list.kept.drain(1..=more).collect(),
                None => Vec::new(),
            };
            self.write(&list)?;
            for original in dropped {
                let _ = fs::remove_file(folder.join(original.sha256));
            }
            Ok(())
        })();
        // Not there any more when it was moved into place.
        let _ = fs::remove_file(&taken);
        kept
    }

    /// Records `file` as Kition's own, just after a save wrote it.
    pub fn written(&self, file: &Path) -> io::Result<()> {
        let stamp = file_stamp(&fs::metadata(file)?);
        let (sha256, size) = hash_file(file)?;
        // Another program wrote it since: not ours.
        if file_stamp(&fs::metadata(file)?) != stamp {
            return Ok(());
        }
        let _lock = self.lock()?;
        let mut list = self.read()?;
        list.written = Some(Written { sha256, size, stamp });
        self.write(&list)
    }

    /// The originals kept, the first one first.
    pub fn list(&self) -> io::Result<Vec<Original>> {
        Ok(self.read()?.kept)
    }

    /// Writes the original `sha256` as the new file `target`; a file that is there is never
    /// replaced (`AlreadyExists`). [`ORIGINAL_NOT_FOUND`] when none is kept under that hash.
    pub fn copy_to(&self, sha256: &str, target: &Path) -> io::Result<()> {
        if !self.list()?.iter().any(|original| original.sha256 == sha256) {
            return Err(io::Error::other(ORIGINAL_NOT_FOUND));
        }
        let kept = assert_safe(&self.root, &self.folder()?.join(sha256), false)?;
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(target)?;
        let copied = io::copy(&mut fs::File::open(&kept)?, &mut file).and_then(|_| crate::safety::sync_file(&file)).and_then(|()| hash_file(target));
        drop(file);
        match copied {
            Ok((copy, _)) if copy == sha256 => Ok(()),
            failed => {
                let _ = fs::remove_file(target);
                Err(failed.err().unwrap_or_else(|| damaged("an original does not have the bytes it was kept with")))
            }
        }
    }

    /// Holds the originals of this document; the lock is beside its folder, as the drafts' is.
    pub(crate) fn lock(&self) -> io::Result<FileLock> {
        let name = self.dir.file_name().ok_or_else(|| invalid("a document folder has a name"))?;
        let path = self.dir.with_file_name(format!("{}.originals.lock", name.to_string_lossy()));
        assert_safe(&self.root, &path, true)?;
        FileLock::acquire(&path)
    }

    /// Whether anything is kept here.
    pub(crate) fn exist(&self) -> bool {
        self.dir.join(LIST_FILE).is_file()
    }

    fn folder(&self) -> io::Result<PathBuf> {
        if !self.dir.exists() {
            fs::create_dir_all(assert_safe(&self.root, &self.dir, true)?)?;
        }
        assert_safe(&self.root, &self.dir.join(ORIGINALS_DIR), true)
    }

    /// The list; one that does not read, or is another format's, is an error, so it is never
    /// written over.
    fn read(&self) -> io::Result<List> {
        let path = self.dir.join(LIST_FILE);
        if !self.dir.exists() {
            return Ok(List { format: ORIGINALS_FORMAT, written: None, kept: Vec::new() });
        }
        let Some(bytes) = read_confined(&self.root, &path)? else {
            return Ok(List { format: ORIGINALS_FORMAT, written: None, kept: Vec::new() });
        };
        let list: List = serde_json::from_slice(&bytes).map_err(|error| damaged(format!("{LIST_FILE} does not read: {error}")))?;
        if list.format != ORIGINALS_FORMAT || list.kept.iter().any(|kept| !is_hash(&kept.sha256)) {
            return Err(damaged(format!("{LIST_FILE} is not of format {ORIGINALS_FORMAT}")));
        }
        Ok(list)
    }

    fn write(&self, list: &List) -> io::Result<()> {
        let path = assert_safe(&self.root, &self.dir, true)?.join(LIST_FILE);
        write_atomically(&path, &serde_json::to_vec(list).map_err(io::Error::other)?)
    }
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A copy of `file` of its own (a clone where the system makes one): under a second name of the same
/// file it would change with it, when the save after it fails or a program holds the file open.
fn take(file: &Path, taken: &Path) -> io::Result<()> {
    use crate::safety::sync_file;
    if cfg!(target_vendor = "apple") {
        // Clones the file, which takes no time and no space however large it is.
        fs::copy(file, taken)?;
        return sync_file(&fs::File::open(taken)?);
    }
    // Synced through the handle that wrote it: Windows syncs no file open for reading only, and one
    // with the mode of a file nobody may write could not be opened again.
    let mut from = fs::File::open(file)?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut copy = options.open(taken)?;
    io::copy(&mut from, &mut copy)?;
    // Who may read it stays as it was. Not on Windows, where a read-only copy could not be dropped later.
    #[cfg(unix)]
    copy.set_permissions(from.metadata()?.permissions())?;
    sync_file(&copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Access, DocumentStore};

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    /// A save as a host makes it: the file is replaced by a rename.
    fn save(originals: &Originals, file: &Path, bytes: &[u8]) {
        ok(originals.keep(file));
        ok(write_atomically(file, bytes));
        ok(originals.written(file));
    }

    /// Another program's save, with a time of its own.
    fn elsewhere(file: &Path, bytes: &[u8], seconds: u64) {
        ok(fs::write(file, bytes));
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + seconds);
        ok(ok(fs::OpenOptions::new().write(true).open(file)).set_modified(at));
    }

    fn kept(originals: &Originals) -> Vec<Vec<u8>> {
        ok(originals.list()).iter().map(|original| ok(fs::read(originals.dir.join(ORIGINALS_DIR).join(&original.sha256)))).collect()
    }

    fn document() -> (tempfile::TempDir, DocumentStore, PathBuf, Originals) {
        let dir = ok(tempfile::tempdir());
        let file = dir.path().join("Report.docx");
        ok(fs::write(&file, b"as another program wrote it"));
        let store = DocumentStore::new(dir.path());
        let originals = ok(store.originals("Report.docx"));
        (dir, store, file, originals)
    }

    #[test]
    fn the_first_save_keeps_the_file_and_the_next_ones_nothing() {
        let (_dir, _store, file, originals) = document();
        save(&originals, &file, b"ours");
        save(&originals, &file, b"ours again");
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec()]);
        assert_eq!(ok(originals.list())[0].name, "Report.docx");
        assert_eq!(ok(fs::read(&file)), b"ours again");
    }

    #[test]
    fn a_file_another_program_changed_is_kept_and_one_only_touched_is_not() {
        let (_dir, _store, file, originals) = document();
        save(&originals, &file, b"ours");
        elsewhere(&file, b"ours", 1);
        save(&originals, &file, b"ours 2");
        assert_eq!(kept(&originals).len(), 1, "the same bytes with another time are ours");
        elsewhere(&file, b"theirs", 2);
        save(&originals, &file, b"ours 3");
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec(), b"theirs".to_vec()]);
    }

    #[test]
    fn the_first_and_the_newest_stay() {
        let (_dir, _store, file, originals) = document();
        save(&originals, &file, b"ours");
        for (at, theirs) in [b"theirs 1", b"theirs 2", b"theirs 3"].into_iter().enumerate() {
            elsewhere(&file, theirs, at as u64);
            save(&originals, &file, b"ours");
        }
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec(), b"theirs 2".to_vec(), b"theirs 3".to_vec()]);
        assert_eq!(ok(fs::read_dir(originals.dir.join(ORIGINALS_DIR))).count(), MAX_ORIGINALS, "and nothing else is left");
    }

    #[test]
    fn a_kept_file_does_not_change_with_the_one_in_place() {
        let (_dir, _store, file, originals) = document();
        save(&originals, &file, b"ours");
        elsewhere(&file, b"written into the file, not over it", 5);
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec()]);
    }

    #[test]
    fn a_kept_file_stays_when_the_save_after_it_fails() {
        let (_dir, _store, file, originals) = document();
        ok(originals.keep(&file));
        // No save replaced the file, and another program writes into it.
        ok(fs::write(&file, b"written into the file"));
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec()]);
    }

    /// regressions/issue-save-beside-another-program: the copy was synced through a handle that only
    /// reads, which Windows refuses, so nothing was kept there. A file nobody may write is kept too.
    #[test]
    fn a_file_only_to_be_read_is_kept_and_dropped_like_any_other() {
        let (_dir, _store, file, originals) = document();
        let only_read = |yes: bool| {
            let mut permissions = ok(fs::metadata(&file)).permissions();
            permissions.set_readonly(yes);
            ok(fs::set_permissions(&file, permissions));
        };
        only_read(true);
        ok(originals.keep(&file));
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let copy = originals.dir.join(ORIGINALS_DIR).join(&ok(originals.list())[0].sha256);
            assert_eq!(ok(fs::metadata(copy)).permissions().mode() & 0o777, ok(fs::metadata(&file)).permissions().mode() & 0o777);
        }
        only_read(false);
        for (at, theirs) in [b"theirs 1", b"theirs 2", b"theirs 3"].into_iter().enumerate() {
            elsewhere(&file, theirs, at as u64);
            only_read(true);
            ok(originals.keep(&file));
            only_read(false);
        }
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec(), b"theirs 2".to_vec(), b"theirs 3".to_vec()]);
        assert_eq!(ok(fs::read_dir(originals.dir.join(ORIGINALS_DIR))).count(), MAX_ORIGINALS, "and nothing else is left");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_another_name_is_copied() {
        let (dir, _store, file, originals) = document();
        let other = dir.path().join("same.docx");
        ok(fs::hard_link(&file, &other));
        save(&originals, &file, b"ours");
        elsewhere(&other, b"written through the other name", 5);
        assert_eq!(kept(&originals), [b"as another program wrote it".to_vec()]);
    }

    #[test]
    fn an_original_is_copied_out_and_never_over_a_file() {
        let (dir, _store, file, originals) = document();
        save(&originals, &file, b"ours");
        let sha256 = ok(originals.list())[0].sha256.clone();
        let copy = dir.path().join("Report (original).docx");
        ok(originals.copy_to(&sha256, &copy));
        assert_eq!(ok(fs::read(&copy)), b"as another program wrote it");
        assert_eq!(originals.copy_to(&sha256, &file).map_err(|error| error.kind()), Err(io::ErrorKind::AlreadyExists));
        let unknown = originals.copy_to(&"0".repeat(64), &dir.path().join("none.docx")).map_err(|error| error.to_string());
        assert_eq!(unknown, Err(ORIGINAL_NOT_FOUND.to_owned()));
        assert!(!dir.path().join("none.docx").exists());
    }

    #[test]
    fn a_list_that_does_not_read_is_not_written_over() {
        let (_dir, _store, file, originals) = document();
        save(&originals, &file, b"ours");
        ok(fs::write(originals.dir.join(LIST_FILE), b"{"));
        elsewhere(&file, b"theirs", 5);
        assert!(originals.keep(&file).is_err());
        assert!(originals.written(&file).is_err());
        assert_eq!(ok(fs::read(originals.dir.join(LIST_FILE))), b"{");
    }

    #[test]
    fn originals_follow_a_rename_and_go_with_the_documents_data() {
        let (dir, store, file, originals) = document();
        save(&originals, &file, b"ours");
        let index = ok(store.read_index());
        let file_id = index.entries["Report.docx"].clone();
        let moved = std::collections::BTreeMap::from([("Renamed.docx".to_owned(), file_id.clone())]);
        ok(store.write_index(&moved, index.version.as_deref()));
        assert_eq!(ok(ok(store.originals("Renamed.docx")).list()).len(), 1);
        ok(store.delete_entry(Access::Writer, &file_id, None));
        assert!(!dir.path().join(crate::DATA_DIR).join(&file_id).exists());
    }

    #[test]
    fn a_file_outside_a_workspace_has_originals_by_its_path() {
        let dir = ok(tempfile::tempdir());
        let (data, file) = (dir.path().join("app/originals"), dir.path().join("Letter.docx"));
        ok(fs::write(&file, b"theirs"));
        save(&ok(Originals::outside(&data, &file)), &file, b"ours");
        assert_eq!(kept(&ok(Originals::outside(&data, &file))), [b"theirs".to_vec()]);
        let other = dir.path().join("Other.docx");
        ok(fs::write(&other, b"other"));
        assert_eq!(ok(ok(Originals::outside(&data, &other)).list()), []);
    }

    #[test]
    fn a_file_that_is_not_there_is_nothing_to_keep() {
        let (dir, _store, _file, originals) = document();
        ok(originals.keep(&dir.path().join("new.docx")));
        assert_eq!(ok(originals.list()), []);
    }
}
