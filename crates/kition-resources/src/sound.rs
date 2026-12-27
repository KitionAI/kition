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
/// read, and a pipe holds up nobody, also one that took the file's place after it was looked at.
pub(crate) fn open(path: &Path) -> Option<(File, Metadata)> {
    let named = std::fs::symlink_metadata(path).ok().filter(Metadata::is_file)?;
    let file = open_at_once(path).ok()?;
    let opened = file.metadata().ok()?;
    (Identity::of(&named) == Identity::of(&opened)).then_some((file, opened))
}

/// The bytes of the regular file `path` names itself. A link there, a folder or a pipe is an error, and a
/// pipe holds up nobody: a plain read of one waits until something writes to it.
pub fn read_regular(path: &Path) -> std::io::Result<Vec<u8>> {
    let refused = || std::io::Error::new(std::io::ErrorKind::InvalidInput, "it is no regular file");
    if cfg!(not(unix)) && std::fs::symlink_metadata(path)?.is_symlink() {
        return Err(refused());
    }
    let mut file = open_at_once(path)?;
    if !file.metadata()?.is_file() {
        return Err(refused());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The plain file at `path`, open for reading; a link to one too, for a person may keep a settings file
/// elsewhere. A folder or a pipe is an error, and a pipe holds up nobody, also one that takes the file's
/// place as it is opened.
pub fn open_plain(path: &Path) -> std::io::Result<File> {
    let file = open_without_waiting(path, true)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "it is not a plain file"));
    }
    Ok(file)
}

/// The text of the small file [`open_plain`] opens at `path`; one over `limit` bytes is an error.
pub fn read_plain(path: &Path, limit: u64) -> std::io::Result<String> {
    let mut text = String::new();
    if open_plain(path)?.take(limit + 1).read_to_string(&mut text)? as u64 > limit {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "it is too large"));
    }
    Ok(text)
}

/// Opens what `path` names now for reading, but no link: a pipe without waiting for its writer.
fn open_at_once(path: &Path) -> std::io::Result<File> {
    open_without_waiting(path, false)
}

#[cfg(unix)]
fn open_without_waiting(path: &Path, links: bool) -> std::io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let follow = if links { OFlags::empty() } else { OFlags::NOFOLLOW };
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | follow;
    Ok(File::from(rustix::fs::open(path, flags, Mode::empty())?))
}
#[cfg(not(unix))]
fn open_without_waiting(path: &Path, _links: bool) -> std::io::Result<File> {
    // A folder does not open here. It is said as what it is, as on the other systems.
    if std::fs::metadata(path)?.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "it is not a plain file"));
    }
    File::open(path)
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

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// A program that may write to the folder can put a pipe or a link in a file's place between the two
    /// looks [`open`] takes: opening it then neither waits for the pipe's writer, on a thread of a gateway
    /// that has few, nor follows the link.
    #[test]
    fn what_took_a_files_place_is_opened_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let (file, pipe, link) = (dir.path().join("file"), dir.path().join("pipe"), dir.path().join("link"));
        std::fs::write(&file, b"whole").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());

        assert_eq!(std::io::read_to_string(open_at_once(&file).unwrap()).unwrap(), "whole");
        assert!(open_at_once(&link).is_err(), "a link");

        let (opened, wait) = mpsc::channel();
        let at = pipe.clone();
        std::thread::spawn(move || opened.send(open_at_once(&at).map(|pipe| pipe.metadata().is_ok_and(|pipe| pipe.is_file()))));
        let regular = wait.recv_timeout(Duration::from_secs(20)).expect("it waits for a writer");
        assert!(regular.is_err() || regular.is_ok_and(|regular| !regular), "a pipe is no file to read");
        assert!(open(&pipe).is_none() && open(&link).is_none() && open(&file).is_some());

        assert_eq!(read_regular(&file).unwrap(), b"whole");
        assert!(read_regular(&pipe).is_err() && read_regular(&link).is_err() && read_regular(dir.path()).is_err());
        assert_eq!(read_regular(&dir.path().join("none")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    /// A small file that a program or a person keeps may be a link, and a pipe there is not waited for.
    #[test]
    fn a_plain_file_is_read_through_a_link_and_a_pipe_never() {
        let dir = tempfile::tempdir().unwrap();
        let [file, link, pipe] = ["file", "link", "pipe"].map(|name| dir.path().join(name));
        std::fs::write(&file, "whole").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let folder = dir.path().to_path_buf();
        let (read, wait) = mpsc::channel();
        std::thread::spawn(move || {
            for path in [file, link, pipe, folder.clone(), folder.join("none")] {
                let _ = read.send(read_plain(&path, 5).map_err(|error| error.kind()));
            }
            let _ = read.send(read_plain(&folder.join("file"), 4).map_err(|error| error.kind()));
        });
        let next = || wait.recv_timeout(Duration::from_secs(20)).expect("it waits for a writer");
        let refused = Err(std::io::ErrorKind::InvalidData);
        assert_eq!([next(), next()], [Ok("whole".to_owned()), Ok("whole".to_owned())]);
        assert_eq!([next(), next(), next()], [refused.clone(), refused.clone(), Err(std::io::ErrorKind::NotFound)]);
        assert_eq!(next(), refused, "too large");
    }
}
