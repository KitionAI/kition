// Copied from kition-sdk crates/kition-kit-host/src/content.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What a workspace file holds, by the hash of the bytes a kit read of it or a commit wrote.
//!
//! A file's version is its modification time and size ([`version_of`]). A program can change the file
//! and keep both: one that puts an older copy back with its old time, or one that saves twice within
//! one tick of a coarse clock. So a file of the same time and size is looked through as well, once for as
//! long as it stays as it is ([`kition_resources::file_hash`]), and the content decides: a change of its
//! permissions, an extended attribute or a link is no new version. What the kit reads from its start to its
//! end is hashed as it passes, so nothing is read for it.

use std::fs::Metadata;
use std::path::Path;

use kition_resources::{FileState, file_hash};
use sha2::{Digest, Sha256};

use crate::files::version_of;

/// The hash and the size of a file's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    /// SHA-256, lower-case hex.
    pub sha256: String,
    pub size: u64,
}

/// The bytes of a file that passed so far, from its start.
#[derive(Clone, Default)]
pub(crate) struct Passed {
    hash: Sha256,
    size: u64,
}

impl Passed {
    pub(crate) fn take(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
        self.size += bytes.len() as u64;
    }

    fn content(&self) -> Content {
        Content { sha256: hex::encode(self.hash.clone().finalize()), size: self.size }
    }
}

/// The version of a file of the time and size `stamp` that holds other bytes than the one known of them.
pub fn version_of_content(stamp: &str, sha256: &str) -> String {
    format!("\"{}-{}\"", stamp.trim_matches('"'), &sha256[..16])
}

/// The file as the kit knows it.
pub(crate) struct Known {
    /// Its time and size then ([`version_of`]).
    stamp: String,
    /// The version the kit was given.
    version: String,
    passed: Passed,
    /// The file when the kit began to read it.
    begun: Option<FileState>,
    /// [`FileState::before_read`] then, until all of it passed.
    reading: Option<FileState>,
}

impl Known {
    /// A file the kit starts to read at `version`.
    pub(crate) fn reading(metadata: &Metadata, version: String) -> Self {
        Self {
            stamp: version_of(metadata),
            version,
            passed: Passed::default(),
            begun: FileState::of(metadata),
            reading: FileState::before_read(metadata),
        }
    }

    /// The file a commit moved into place, `written` before the move, of the bytes that `passed`.
    pub(crate) fn wrote(written: &Metadata, passed: Passed) -> Self {
        let stamp = version_of(written);
        Self { version: stamp.clone(), stamp, passed, begun: None, reading: None }
    }

    pub(crate) fn version(&self) -> &str {
        &self.version
    }

    /// Takes the bytes the kit read at `offset`, when all before them passed; `after` is the file's
    /// metadata since.
    pub(crate) fn pass(&mut self, offset: u64, bytes: &[u8], after: &Metadata) {
        if offset != self.passed.size {
            return;
        }
        self.passed.take(bytes);
        if self.is_whole(after.len())
            && let Some(reading) = self.reading.take()
        {
            reading.was_read(after, &self.passed.content().sha256);
        }
    }

    /// Whether all of the file's `size` bytes passed.
    pub(crate) fn is_whole(&self, size: u64) -> bool {
        self.passed.size == size
    }

    /// The version of the file at `path` now, whose metadata is `metadata`, and what it holds when that is
    /// what the kit knows of it, all of it. Where the system says nothing of a file's last change
    /// ([`FileState::of`]) the version is its time and size alone.
    pub(crate) fn now(&self, path: &Path, metadata: &Metadata) -> (String, Option<Content>) {
        let stamp = version_of(metadata);
        if stamp != self.stamp {
            return (stamp, None);
        }
        let Some(state) = FileState::of(metadata) else { return (self.version.clone(), None) };
        let known = self.is_whole(metadata.len()).then(|| self.passed.content());
        // The kit has not read all of it yet.
        if known.is_none() && self.begun.as_ref() == Some(&state) {
            return (self.version.clone(), None);
        }
        match file_hash(path) {
            Ok((sha256, _)) if known.as_ref().is_some_and(|known| known.sha256 == sha256) => (self.version.clone(), known),
            Ok((sha256, _)) => (version_of_content(&stamp, &sha256), None),
            // Its next reader is told that it does not read.
            Err(_) => (format!("\"{}-changed\"", stamp.trim_matches('"')), None),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs::File;

    use super::*;
    use crate::files::{FileError, FilesManifest, GrantStore, Right, SessionRequest, WriteChunk};

    const PERSON: &str = "person:local";

    fn content_of(bytes: &[u8]) -> Content {
        let mut passed = Passed::default();
        passed.take(bytes);
        passed.content()
    }

    /// regressions/issue-same-size-and-time: another program puts content of the same size in the file and
    /// sets its old time again, as a tool that restores a copy does. The kit reads it again, and does
    /// not save over it.
    #[test]
    fn a_change_that_keeps_the_size_and_the_time_is_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let file = root.join("a.grid");
        std::fs::write(&file, b"before").unwrap();
        let store = GrantStore::new(Some(root.clone()));
        let request = SessionRequest { kit: "kit.grid", principal: PERSON, document: None, manifest: FilesManifest::default(), read_only: false };
        let session = store.open_session(request).unwrap();
        let handle = store.grant_document(&session, PERSON, "a.grid", &[Right::Read, Right::Write], false).unwrap().handle;
        let version = || store.stat(&session, PERSON, &handle).unwrap().version.unwrap();
        let content = || store.document_now(&session, PERSON, "a.grid").unwrap().1;
        let read = || {
            // In two parts, as a kit reads a large file.
            let first = store.read(&session, PERSON, &handle, 0, Some(4)).unwrap();
            let rest = store.read(&session, PERSON, &handle, 4, None).unwrap();
            assert_eq!(first.version, rest.version);
            ([first.bytes, rest.bytes].concat(), rest.version)
        };
        let save = |bytes: &[u8], expected: &str| {
            store.write(&session, PERSON, &handle, WriteChunk { bytes, offset: 0, last: true, expected: Some(expected), protects: false }, false)
        };
        let change_unseen = |bytes: &[u8]| {
            let time = std::fs::metadata(&file).unwrap().modified().unwrap();
            // Past the tick of the file system's clock.
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(&file, bytes).unwrap();
            File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
        };

        let (bytes, first) = read();
        assert_eq!((bytes.as_slice(), &first), (b"before".as_slice(), &version()));
        assert_eq!(content(), Some(content_of(b"before")));
        change_unseen(b"theirs");
        assert!(matches!(save(b"mine", &first), Err(FileError::Conflict(_))));
        assert_ne!(version(), first);
        assert_eq!(content(), None, "what the kit read is not what the file holds");
        let (bytes, second) = read();
        assert_eq!((bytes.as_slice(), &second), (b"theirs".as_slice(), &version()));

        // The same after a save of the kit's own.
        let saved = save(b"mine!!", &second).unwrap().unwrap();
        assert_eq!((version(), content()), (saved.clone(), Some(content_of(b"mine!!"))));
        change_unseen(b"others");
        assert!(matches!(save(b"again!", &saved), Err(FileError::Conflict(_))));
        assert_eq!(std::fs::read(&file).unwrap(), b"others");
    }

    /// The other program does so the moment the kit's save put the file there, before the save has answered:
    /// what is known of the file is what the save wrote, never what is there now.
    #[test]
    fn a_change_right_after_a_save_is_a_change() {
        struct After;
        impl crate::files::Commits for After {
            fn replacing(&self, _: &Path, _: bool) {}
            fn replaced(&self, file: &Path) {
                let time = std::fs::metadata(file).unwrap().modified().unwrap();
                let mut theirs = std::fs::read(file).unwrap();
                theirs[..6].copy_from_slice(b"theirs");
                std::fs::write(file, theirs).unwrap();
                File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
            }
            fn made(&self, _: &Path) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let file = root.join("a.grid");
        let store = GrantStore::new(Some(root)).with_commits(std::sync::Arc::new(After));
        let request = SessionRequest { kit: "kit.grid", principal: PERSON, document: None, manifest: FilesManifest::default(), read_only: false };
        let session = store.open_session(request).unwrap();
        for size in [6, (1 << 20) + 6] {
            std::fs::write(&file, b"before").unwrap();
            let handle = store.grant_document(&session, PERSON, "a.grid", &[Right::Read, Right::Write], false).unwrap().handle;
            let read = store.read(&session, PERSON, &handle, 0, None).unwrap().version;
            let mine = vec![b'm'; size];
            let save = |expected: &str| {
                store.write(
                    &session,
                    PERSON,
                    &handle,
                    WriteChunk { bytes: &mine, offset: 0, last: true, expected: Some(expected), protects: false },
                    false,
                )
            };
            let saved = save(&read).unwrap().unwrap();
            let (version, content) = store.document_now(&session, PERSON, "a.grid").unwrap();
            assert_ne!(version, saved, "{size}");
            assert_eq!(content, None, "{size}");
            assert!(matches!(save(&saved), Err(FileError::Conflict(_))), "{size}");
            assert!(std::fs::read(&file).unwrap().starts_with(b"theirs"), "{size}");
        }
    }

    /// Permissions, an extended attribute or a link change the file's mark, not its content: no version
    /// changes, and a save goes on.
    #[test]
    fn a_file_whose_content_stayed_keeps_its_version() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let file = root.join("a.grid");
        std::fs::write(&file, b"before").unwrap();
        let store = GrantStore::new(Some(root));
        let request = SessionRequest { kit: "kit.grid", principal: PERSON, document: None, manifest: FilesManifest::default(), read_only: false };
        let session = store.open_session(request).unwrap();
        let handle = store.grant_document(&session, PERSON, "a.grid", &[Right::Read, Right::Write], false).unwrap().handle;
        let version = store.read(&session, PERSON, &handle, 0, None).unwrap().version;
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(store.stat(&session, PERSON, &handle).unwrap().version.as_deref(), Some(version.as_str()));
        let chunk = WriteChunk { bytes: b"mine", offset: 0, last: true, expected: Some(&version), protects: false };
        store.write(&session, PERSON, &handle, chunk, false).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"mine");
    }
}
