// Copied from kition-sdk crates/kition-resources/src/sound.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Opening a file so that what was looked through is what is read: by a path's name alone another file
//! may be there a moment later.

use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};

/// A file as it is: another in its place has another one, and so has the same file once it was written.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    size: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    /// The device, the file on it, and when anything of it changed last.
    #[cfg(unix)]
    file: (u64, u64, i64, i64),
}

impl Identity {
    fn of(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        Self {
            size: metadata.len(),
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
            #[cfg(unix)]
            file: (metadata.dev(), metadata.ino(), metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

/// The file at `path`, open, when it is itself there: a regular file and no link to one. Nothing else is
/// opened, so that a pipe holds up nobody.
pub(crate) fn open(path: &Path) -> Option<(File, Metadata)> {
    let named = std::fs::symlink_metadata(path).ok().filter(Metadata::is_file)?;
    let file = File::open(path).ok()?;
    let opened = file.metadata().ok()?;
    (Identity::of(&named) == Identity::of(&opened)).then_some((file, opened))
}

/// The files whose bytes are the ones they should be, each looked through once as it is.
#[derive(Debug, Default)]
pub struct Sound(Mutex<HashMap<PathBuf, Identity>>);

impl Sound {
    /// The file at `path`, open at its start, when it is a regular file, no link to one, and its bytes
    /// have the SHA-256 `sha256`. One written since, or another in its place, is looked through again.
    pub fn open(&self, path: &Path, sha256: &str) -> Option<File> {
        let (mut file, metadata) = open(path)?;
        let now = Identity::of(&metadata);
        let known = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known().get(path) == Some(&now) {
            return Some(file);
        }
        let mut hash = Sha256::new();
        std::io::copy(&mut file.by_ref().take(metadata.len()), &mut hash).ok()?;
        let as_it_was = file.metadata().is_ok_and(|after| Identity::of(&after) == now);
        if !as_it_was || hex::encode(hash.finalize()) != sha256 {
            known().remove(path);
            return None;
        }
        file.rewind().ok()?;
        known().insert(path.to_path_buf(), now);
        Some(file)
    }
}
