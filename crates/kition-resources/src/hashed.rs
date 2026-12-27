// Copied from kition-sdk crates/kition-resources/src/hashed.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The hash of a file's content, read once for as long as the file stays as it is.
//!
//! One save asks several times what a file holds: the version its kit is given, the originals, the
//! document's entry, its comments, the check of a failed save. A file of some hundred megabytes was read
//! whole for each. Its hash is kept here for the state of the file it was read in ([`FileState`]): its
//! inode, its size, its time and the time of its last change, which no program sets.
//!
//! The state is taken before the first byte is read and again after the last, from the open file itself,
//! and only once no later change can carry the same time. So a hash that is kept is of bytes the file had
//! in that state, whoever wrote them. What a host wrote itself is read once too: another program may write
//! the file again the moment it is in its place, at the size and with the time it has.
//!
//! A system without such a time (std has none for Windows) and a disk that counts it too coarsely (FAT)
//! have no state to keep a hash for: the file is read whenever it is asked about.

use std::collections::VecDeque;
use std::fs::{File, Metadata};
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use sha2::{Digest as _, Sha256};

const READ_CHUNK: usize = 64 * 1024;
/// The states whose hash is kept, the newest ones.
const KEPT: usize = 256;
/// Longer than the tick of the clock a system marks a change with, 10 milliseconds at most: two changes
/// within one tick have the same time.
const TICK: Duration = Duration::from_millis(20);
/// A file from this size on is worth waiting a tick for, rather than reading it once more.
const LARGE: u64 = 1 << 20;

static KNOWN: Mutex<Known> = Mutex::new(Known(VecDeque::new()));
static READ: AtomicU64 = AtomicU64::new(0);

/// What the system says of a file, which is another once the file was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileState {
    /// The device and the file on it.
    file: (u64, u64),
    /// Seconds and nanoseconds since 1970.
    changed: (i64, i64),
    modified: (i64, i64),
    size: u64,
}

impl FileState {
    /// `None` where no state tells every change: the system says no time of a file's last change, or
    /// counts it in steps of 10 milliseconds or more, as FAT and exFAT do.
    #[cfg(unix)]
    pub fn of(metadata: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt as _;
        (metadata.ctime_nsec() % 10_000_000 != 0).then(|| Self {
            file: (metadata.dev(), metadata.ino()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            size: metadata.len(),
        })
    }

    #[cfg(not(unix))]
    pub fn of(_: &Metadata) -> Option<Self> {
        None
    }

    /// The state of a file about to be read from its start, for [`FileState::was_read`]; `None` when a
    /// change now could have the time of the last one.
    pub fn before_read(metadata: &Metadata) -> Option<Self> {
        Self::of(metadata).filter(Self::is_old)
    }

    /// The file was read whole since this state was taken, and its bytes have the hash `sha256`; `after` is
    /// its metadata now. The hash is kept when the file is still in this state.
    pub fn was_read(self, after: &Metadata, sha256: &str) {
        if Self::of(after).is_some_and(|after| after == self) {
            KNOWN.lock().unwrap_or_else(PoisonError::into_inner).keep(self, sha256.to_owned());
        }
    }

    fn is_old(&self) -> bool {
        let (Ok(seconds), Ok(nanoseconds)) = (u64::try_from(self.changed.0), u32::try_from(self.changed.1)) else { return false };
        let changed = SystemTime::UNIX_EPOCH + Duration::new(seconds, nanoseconds);
        changed.elapsed().is_ok_and(|since| since > TICK)
    }

    /// [`FileState::before_read`] of an open file, which waits for a tick when the file is large.
    fn settled(file: &File) -> io::Result<Option<Self>> {
        let now = file.metadata()?;
        let Some(state) = Self::of(&now) else { return Ok(None) };
        if state.is_old() {
            return Ok(Some(state));
        }
        if state.size < LARGE {
            return Ok(None);
        }
        std::thread::sleep(TICK);
        Ok(Self::of(&file.metadata()?).filter(|later| *later == state))
    }
}

/// The hashes kept, the newest last.
struct Known(VecDeque<(FileState, String)>);

impl Known {
    fn of(&self, state: &FileState) -> Option<String> {
        self.0.iter().rev().find(|(of, _)| of == state).map(|(_, sha256)| sha256.clone())
    }

    fn keep(&mut self, state: FileState, sha256: String) {
        self.0.push_back((state, sha256));
        if self.0.len() > KEPT {
            self.0.pop_front();
        }
    }
}

fn known(state: &FileState) -> Option<String> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner).of(state)
}

/// The SHA-256 (lower-case hex) and the size of the file at `path`, read in chunks unless it is known for
/// the file as it is now.
pub fn file_hash(path: &Path) -> io::Result<(String, u64)> {
    let now = std::fs::metadata(path)?;
    if let Some(sha256) = FileState::of(&now).as_ref().and_then(known) {
        return Ok((sha256, now.len()));
    }
    let mut file = File::open(path)?;
    let before = FileState::settled(&file)?;
    READ.fetch_add(1, Ordering::Relaxed);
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
    let sha256 = hex::encode(hasher.finalize());
    if let Some(before) = before.filter(|before| before.size == size) {
        before.was_read(&file.metadata()?, &sha256);
    }
    Ok((sha256, size))
}

/// How many times this process read a file whole for its hash, for tests: a run on a large file is to read
/// it as seldom as it can.
#[doc(hidden)]
pub fn files_hashed() -> u64 {
    READ.load(Ordering::Relaxed)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use super::*;

    fn sha256(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    /// Other bytes, as many of them, with the time the file had: only the system's own time moves.
    fn change_unseen(path: &Path, bytes: &[u8]) {
        let before = fs::metadata(path).unwrap();
        assert_eq!(before.len(), bytes.len() as u64);
        fs::write(path, bytes).unwrap();
        File::options().write(true).open(path).unwrap().set_modified(before.modified().unwrap()).unwrap();
    }

    /// What `path` hashes to, and whether the file is read for it.
    fn hashed(path: &Path) -> (String, bool) {
        let kept = FileState::of(&fs::metadata(path).unwrap()).as_ref().and_then(known).is_some();
        (file_hash(path).unwrap().0, !kept)
    }

    #[test]
    fn a_file_is_read_once_and_again_after_any_change() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.memo");
        fs::write(&file, b"first").unwrap();
        std::thread::sleep(TICK * 2);
        assert_eq!(hashed(&file), (sha256(b"first"), true));
        assert_eq!(hashed(&file), (sha256(b"first"), false));
        change_unseen(&file, b"other");
        assert_eq!(hashed(&file), (sha256(b"other"), true));
        fs::write(&file, b"longer than that").unwrap();
        assert_eq!(hashed(&file), (sha256(b"longer than that"), true));
        assert!(file_hash(&dir.path().join("none")).is_err());
    }

    /// A program writes the file again, at its size and with its time, right after it was moved to its
    /// place: also within one tick, the hash is the one of what the file holds.
    #[test]
    fn what_is_written_right_after_a_save_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let (staged, file) = (dir.path().join(".staged"), dir.path().join("a.memo"));
        for size in [16, LARGE as usize + 1] {
            for round in 0..20_u8 {
                fs::write(&staged, vec![round; size]).unwrap();
                fs::rename(&staged, &file).unwrap();
                assert_eq!(file_hash(&file).unwrap().0, sha256(&vec![round; size]), "what was saved");
                change_unseen(&file, &vec![round + 100; size]);
                assert_eq!(file_hash(&file).unwrap().0, sha256(&vec![round + 100; size]), "{size} bytes, round {round}");
            }
        }
    }

    #[test]
    fn what_passed_a_reader_is_kept_only_for_a_file_that_stayed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.memo");
        fs::write(&file, b"first").unwrap();
        std::thread::sleep(TICK * 2);
        // A hash no reading would give shows where the answer is from.
        let state = FileState::before_read(&fs::metadata(&file).unwrap()).unwrap();
        change_unseen(&file, b"other");
        state.was_read(&fs::metadata(&file).unwrap(), "told");
        assert_eq!(file_hash(&file).unwrap().0, sha256(b"other"));
        std::thread::sleep(TICK * 2);
        let state = FileState::before_read(&fs::metadata(&file).unwrap()).unwrap();
        state.was_read(&fs::metadata(&file).unwrap(), "told");
        assert_eq!(file_hash(&file).unwrap(), ("told".to_owned(), 5));
    }

    #[test]
    fn a_change_is_old_when_no_other_can_have_its_time() {
        let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs().cast_signed();
        let changed = |seconds: i64| FileState { file: (1, 1), changed: (seconds, 1), modified: (1, 1), size: 1 };
        assert!(changed(since - 1).is_old());
        assert!(!changed(since + 3600).is_old(), "a time ahead of this machine's clock says nothing");
    }

    #[test]
    fn the_newest_hashes_are_kept() {
        let state = |file: u64| FileState { file: (1, file), changed: (1, 1), modified: (1, 1), size: 1 };
        let mut known = Known(VecDeque::new());
        for file in 0..=KEPT as u64 {
            known.keep(state(file), file.to_string());
        }
        assert_eq!((known.0.len(), known.of(&state(0)), known.of(&state(1))), (KEPT, None, Some("1".to_owned())));
        known.keep(state(1), "again".to_owned());
        assert_eq!(known.of(&state(1)), Some("again".to_owned()));
    }
}
