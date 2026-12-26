//! Which version of a file each session last read. A tool that replaces a whole file does it only
//! over that version, so what the person or another chat saved meanwhile is not lost.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use sha2::{Digest, Sha256};

/// The content of a file, by its SHA-256.
pub type Version = [u8; 32];

pub fn version(bytes: &[u8]) -> Version {
    Sha256::digest(bytes).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Whole(Version),
    /// Only the first part, so the session cannot know what a rewrite would drop.
    Start,
}

#[derive(Debug, Default)]
pub struct Reads {
    files: Mutex<HashMap<i64, HashMap<PathBuf, Read>>>,
}

/// One file for every way to write its path.
fn key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Reads {
    /// The reads of `session`. Held while a file is checked and replaced, so two chats do not
    /// both replace the version they read.
    pub fn of(&self, session: i64) -> SessionReads<'_> {
        SessionReads {
            files: self.files.lock().unwrap_or_else(PoisonError::into_inner),
            session,
        }
    }

    pub fn forget(&self, session: i64) {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session);
    }
}

pub struct SessionReads<'a> {
    files: MutexGuard<'a, HashMap<i64, HashMap<PathBuf, Read>>>,
    session: i64,
}

impl SessionReads<'_> {
    /// The session has read or written `path` whole.
    pub fn whole(&mut self, path: &Path, version: Version) {
        self.files
            .entry(self.session)
            .or_default()
            .insert(key(path), Read::Whole(version));
    }

    /// The session has read the first part of `path`; an earlier whole read still counts.
    pub fn start(&mut self, path: &Path) {
        self.files
            .entry(self.session)
            .or_default()
            .entry(key(path))
            .or_insert(Read::Start);
    }

    /// Whether the session's last whole read of `path` was `version`.
    pub fn is(&self, path: &Path, version: Version) -> bool {
        self.last(path) == Some(Read::Whole(version))
    }

    fn last(&self, path: &Path) -> Option<Read> {
        self.files.get(&self.session)?.get(&key(path)).copied()
    }

    /// Refuses to replace `path`, whose content is `current`, by text the session did not make
    /// from it. A file never read is refused in a session with earlier turns: its text may come
    /// from a read this process does not know, before Kition was restarted.
    pub fn check(
        &self,
        relative: &str,
        path: &Path,
        current: Version,
        earlier_turns: bool,
    ) -> Result<(), String> {
        match self.last(path) {
            Some(Read::Whole(version)) if version == current => Ok(()),
            Some(Read::Whole(_)) => Err(format!(
                "`{relative}` has changed since you read it: the person or another chat saved it. Nothing was written. Read it again with document_read and make your change in its new text."
            )),
            Some(Read::Start) => Err(format!(
                "you have read only the first part of `{relative}`, so writing it would drop the rest. Nothing was written. Change it with apply_patch, or read it whole with fs_read (`max_bytes` up to 1048576) first."
            )),
            None if earlier_turns => Err(format!(
                "read `{relative}` with document_read before you write over it: it may have changed since an earlier turn. Nothing was written."
            )),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_only_over_the_version_the_session_read() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "one").unwrap_or_else(|error| panic!("{error}"));
        let reads = Reads::default();
        let check = |session: i64, text: &str, earlier: bool| {
            reads
                .of(session)
                .check("a.txt", &file, version(text.as_bytes()), earlier)
        };
        assert!(check(1, "one", false).is_ok(), "not read, first turn");
        assert!(check(1, "one", true).is_err(), "not read, later turn");
        reads.of(1).start(&file);
        assert!(check(1, "one", false).is_err(), "read in part");
        reads.of(1).whole(&file, version(b"one"));
        assert!(check(1, "one", true).is_ok());
        assert!(check(1, "two", true).is_err(), "changed since");
        reads.of(1).start(&file);
        assert!(check(1, "one", true).is_ok(), "the whole read still counts");
        assert!(check(2, "one", true).is_err(), "another session's read");
        reads.forget(1);
        assert!(check(1, "one", true).is_err());
    }
}
