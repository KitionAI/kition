// Copied from kition-sdk crates/kition-resources/src/folder.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The folder a machine keeps the kits' files in, each once: `<kind>/<sha256>.<extension>`. Whoever
//! reads one can tell from its name whether the bytes are right, so the folder may be copied, served,
//! put in a store of objects or shared as it is.
//!
//! What is read and what is written is in this folder: a file and the folder of its kind are themselves
//! here, not links to others.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::lock::is_name;
use crate::{Lock, LockedFile, sound};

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

    /// Where the file named `name` ([`LockedFile::name`]) is or would be, when the folder of its kind is
    /// itself here. Any other path is no name.
    pub(crate) fn itself(&self, name: &str) -> Option<PathBuf> {
        let path = is_name(name).then(|| self.0.join(name))?;
        std::fs::symlink_metadata(path.parent()?).is_ok_and(|kind| kind.is_dir()).then_some(path)
    }

    /// Whether `file` is here, by its name and length: files are placed whole, with one rename. What a
    /// host gives out it reads once besides ([`crate::Fetches`]).
    #[must_use]
    pub fn has(&self, file: &LockedFile) -> bool {
        let found = self.itself(&file.name()).and_then(|path| std::fs::symlink_metadata(path).ok());
        found.is_some_and(|found| found.is_file() && found.len() == file.size)
    }

    /// The bytes of `file`, when they are here and are the ones the lock names.
    #[must_use]
    pub fn read(&self, file: &LockedFile) -> Option<Vec<u8>> {
        self.bytes(file).filter(|bytes| sha256_of(bytes) == file.sha256)
    }

    /// The bytes under the name of `file`, when they are as many as the lock says: no more are read.
    fn bytes(&self, file: &LockedFile) -> Option<Vec<u8>> {
        let (opened, _) = sound::open(&self.itself(&file.name())?).filter(|(_, metadata)| metadata.len() == file.size)?;
        let mut bytes = Vec::with_capacity(usize::try_from(file.size).ok()?);
        opened.take(file.size).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    /// Copies what `lock` lists and `from` has here, each once its bytes are the lock's: a kit that
    /// was carried to this machine with its files. Answers how many were not here before.
    pub fn take(&self, from: &Self, lock: &Lock) -> Result<usize, String> {
        let mut taken = 0;
        for file in lock.files.iter().filter(|file| !self.has(file) && from.has(file)) {
            let bytes = from.bytes(file).ok_or_else(|| format!("{}: it cannot be read", file.path))?;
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
        let failed = |error: std::io::Error| format!("cannot write {}: {error}", to.display());
        std::fs::create_dir_all(self.0.join(file.kind())).map_err(failed)?;
        if self.itself(&file.name()).is_none() {
            return Err(format!("cannot write {}: `{}` there is a link to another folder", to.display(), file.kind()));
        }
        std::fs::rename(from, &to).map_err(failed)
    }
}
