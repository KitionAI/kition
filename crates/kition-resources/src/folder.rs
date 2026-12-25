// Copied from kition-sdk crates/kition-resources/src/folder.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The folder a machine keeps the kits' files in, each once: `<kind>/<sha256>.<extension>`. Whoever
//! reads one can tell from its name whether the bytes are right, so the folder may be copied, served,
//! put in a store of objects or shared as it is.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{Lock, LockedFile};

/// A folder of files named by their content, in a folder for each kind.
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
            let part = self.0.join(format!(".{}-{}", std::process::id(), file.sha256));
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

    /// Every file here, sorted: its name ([`LockedFile::name`] for one of a lock), where it is and its
    /// length. What is still being written is none of them.
    #[must_use]
    pub fn files(&self) -> Vec<(String, PathBuf, u64)> {
        let mut files = Vec::new();
        let mut folders = vec![(String::new(), self.0.clone())];
        while let Some((below, folder)) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(kind) = entry.file_type().ok().filter(|_| !name.starts_with('.')) else { continue };
                if kind.is_dir() {
                    folders.push((format!("{below}{name}/"), entry.path()));
                } else if let Some(size) = entry.metadata().ok().filter(|_| kind.is_file()).map(|found| found.len()) {
                    files.push((format!("{below}{name}"), entry.path(), size));
                }
            }
        }
        files.sort();
        files
    }

    /// Moves the file at `from`, on the same disk, here as `file` once its bytes are the lock's.
    pub(crate) fn place(&self, from: &Path, file: &LockedFile) -> Result<(), String> {
        let bytes = std::fs::read(from).map_err(|error| format!("{}: {error}", file.path))?;
        let found = sha256_of(&bytes);
        if found != file.sha256 {
            return Err(format!("{}: has the SHA-256 {found}, and the kit's lock gives {}: refused", file.path, file.sha256));
        }
        let to = self.path(file);
        std::fs::create_dir_all(self.0.join(file.kind()))
            .and_then(|()| std::fs::rename(from, &to))
            .map_err(|error| format!("cannot write {}: {error}", to.display()))
    }
}
