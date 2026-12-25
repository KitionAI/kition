// Copied from kition-sdk crates/kition-resources/src/folder.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The folder a machine keeps the kits' files in, each once: `<sha256>.<extension>`. Whoever reads
//! one can tell from its name whether the bytes are right, so the folder may be copied, served or
//! shared as it is.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{Lock, LockedFile};

/// A folder of files named by their content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder(PathBuf);

/// The SHA-256 of `bytes`, in lower-case hexadecimal.
#[must_use]
pub fn sha256_of(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

impl Folder {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self(root.into())
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.0
    }

    /// Where `file` is, or would be.
    #[must_use]
    pub fn path(&self, file: &LockedFile) -> PathBuf {
        self.0.join(file.name())
    }

    /// Whether `file` is here, by its name and length: files are placed whole, with one rename.
    #[must_use]
    pub fn has(&self, file: &LockedFile) -> bool {
        std::fs::metadata(self.path(file)).is_ok_and(|found| found.is_file() && found.len() == file.size)
    }

    /// The bytes of `file`, when they are here and are the ones the lock names.
    #[must_use]
    pub fn read(&self, file: &LockedFile) -> Option<Vec<u8>> {
        let bytes = std::fs::read(self.path(file)).ok()?;
        (sha256_of(&bytes) == file.sha256).then_some(bytes)
    }

    /// Copies what `lock` lists and `from` has here, each once its bytes are the lock's: a kit that
    /// was carried to this machine with its files. Answers how many were not here before.
    pub fn take(&self, from: &Self, lock: &Lock) -> Result<usize, String> {
        let mut taken = 0;
        for file in lock.files.iter().filter(|file| !self.has(file) && from.has(file)) {
            let bytes = std::fs::read(from.path(file)).map_err(|error| format!("{}: {error}", file.path))?;
            std::fs::create_dir_all(&self.0).map_err(|error| format!("cannot write {}: {error}", self.0.display()))?;
            // Whole or not there: written under a name that is none of a file's, then renamed.
            let part = self.0.join(format!(".{}-{}", std::process::id(), file.name()));
            let written = std::fs::write(&part, bytes)
                .map_err(|error| format!("cannot write {}: {error}", part.display()))
                .and_then(|()| self.place(&part, file));
            if written.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            written?;
            taken += 1;
        }
        Ok(taken)
    }

    /// Moves the file at `from`, on the same disk, here as `file` once its bytes are the lock's.
    pub(crate) fn place(&self, from: &Path, file: &LockedFile) -> Result<(), String> {
        let bytes = std::fs::read(from).map_err(|error| format!("{}: {error}", file.path))?;
        let found = sha256_of(&bytes);
        if found != file.sha256 {
            return Err(format!("{}: has the SHA-256 {found}, and the kit's lock gives {}: refused", file.path, file.sha256));
        }
        std::fs::create_dir_all(&self.0).map_err(|error| format!("cannot write {}: {error}", self.0.display()))?;
        std::fs::rename(from, self.path(file)).map_err(|error| format!("cannot write {}: {error}", self.path(file).display()))
    }
}
