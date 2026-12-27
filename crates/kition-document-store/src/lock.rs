// Copied from kition-sdk crates/kition-document-store/src/lock.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The store's locks.
//!
//! **The writer lock, `.kition/data/store.lock`** ([`StoreLock`], the lock Kition Desktop's store
//! keeps). People may keep a workspace in their own file sync (Dropbox, iCloud Drive, OneDrive)
//! and open it on two devices, or open it in a second Kition or in `kition gateway` beside
//! Kition Desktop. The parts a host writes for its open documents (`meta.json`, `state.bin`,
//! `blobs/`, `history.json`, `states/`) have one writer: the process that holds the lock file,
//! which names it (an instance id, its process id, its host, when it started) and which it touches
//! every `HEARTBEAT`. Any other process reads those parts but writes none of them
//! (`STORE_READ_ONLY`), and its host tells the person why.
//!
//! A lock is stale, and the next process takes it over, when its heartbeat is older than
//! `STALE_AFTER` (a crashed process, a device that went to sleep), or at once when it names a
//! process on this host that is no longer running. A writer that finds the lock file naming someone
//! else (it slept past `STALE_AFTER` and was taken over) becomes read-only.
//!
//! **Short locks** ([`FileLock`]): `index.lock` beside the index and `<fileId>.drafts.lock`
//! beside a document's folder. They are not the writer lock: any process may take them, for the few
//! milliseconds a change takes, so that an agent without an editor (`kition mcp --drafts`) gives a
//! file its id and keeps its drafts while Kition Desktop holds the writer lock. One exists only
//! while its change runs. Its holder keeps the file open as the system's own lock (`hold`), so a
//! holder that is suspended keeps it however long that takes, and one that died leaves a file the
//! next taker removes (its process ended, or it is older than `SHORT_STALE_AFTER`: a holder on
//! another device, or a file system without locks).
//!
//! **The commit lock, `commit.lock`** ([`CommitLock`]): the system's own lock on that file, held by
//! a process from the comparison of what is stored to the last write of a commit. The system keeps
//! it while its holder is suspended and frees it when the holder ends, so it needs no age. Under it
//! the committing process reads `store.lock` again: one that was taken over since its last heartbeat
//! writes nothing. It covers the processes of one computer; two devices sharing a folder by file
//! sync have `store.lock` alone. The threads of one process ask for it one at a time, in the order
//! they came ([`Line`]).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::safety::{assert_safe, read_confined, write_atomically};
use crate::{ensure_store, now_ms, store_dir};

/// The error a write of the host's parts fails with in a process that does not hold the lock.
pub const STORE_READ_ONLY: &str = "DOCUMENT_STORE_READ_ONLY";
/// The error a change fails with when a short lock stays taken past `SHORT_WAIT`.
pub const STORE_BUSY: &str = "DOCUMENT_STORE_BUSY";
pub(crate) const LOCK_FILE: &str = "store.lock";
const COMMIT_LOCK: &str = "commit.lock";
/// How often the writer touches the lock file.
pub const HEARTBEAT: Duration = Duration::from_secs(15);
/// How old a heartbeat may be before the lock is taken over. Generous, as file sync delivers the
/// heartbeats of another device late.
pub const STALE_AFTER: Duration = Duration::from_secs(120);
/// How old a short lock whose holder this computer cannot see (another device's, or on a file system
/// without locks) may be before another process takes it over.
pub const SHORT_STALE_AFTER: Duration = Duration::from_secs(30);
/// How long a change waits for a short lock.
pub const SHORT_WAIT: Duration = Duration::from_secs(10);
const LOCK_FORMAT: u64 = 1;

/// What the lock file says about its holder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockRecord {
    pub format: u64,
    pub instance: String,
    pub pid: u32,
    pub host: String,
    /// Milliseconds since the Unix epoch.
    pub started: u64,
    pub heartbeat: u64,
}

/// This machine's name, as the lock files record it.
fn host_name() -> String {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let asked = std::process::Command::new("hostname")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
        asked
            .filter(|name| !name.is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok().filter(|name| !name.is_empty()))
            .or_else(|| std::env::var("COMPUTERNAME").ok().filter(|name| !name.is_empty()))
            .unwrap_or_else(|| "unknown".to_owned())
    })
    .clone()
}

/// Whether the process `pid` of this host still runs. Unsure is running: the lock then goes
/// stale by its age. Asks the system for its error number, never for a program's words.
fn process_running(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(unix)]
    {
        // A number that is no process's id (0, or past the system's type) names none.
        let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else { return false };
        // Another person's process answers "not permitted": it runs.
        rustix::process::test_kill_process(pid) != Err(rustix::io::Errno::SRCH)
    }
    #[cfg(not(unix))]
    true
}

/// Whether a lock that is not ours may be taken over now.
fn is_stale(record: &LockRecord, me: &LockRecord, now: u64) -> bool {
    if record.host == me.host && !process_running(record.pid) {
        return true;
    }
    now.saturating_sub(record.heartbeat) > STALE_AFTER.as_millis() as u64
}

/// The writer lock of one workspace's store, as this process sees it.
pub struct StoreLock {
    root: PathBuf,
    me: Mutex<LockRecord>,
    state: Mutex<State>,
    /// Why an older Kition's store could not be moved into place ([`crate::migrate`]; `None`: it was,
    /// or there was none); the store stays read-only meanwhile.
    move_failed: Mutex<Option<String>>,
    /// The move is done (or there was nothing to move) for this opening.
    moved: AtomicBool,
}

#[derive(Clone, Debug, PartialEq)]
struct State {
    writer: bool,
    /// The holder when this process is not the writer (`None`: unknown, the lock could not be
    /// read or written).
    holder: Option<LockRecord>,
}

impl StoreLock {
    /// This process's view of `root`'s store lock; takes the lock when it is free or stale.
    pub fn open(root: &Path) -> Self {
        let now = now_ms();
        let lock = Self {
            root: root.to_path_buf(),
            me: Mutex::new(LockRecord {
                format: LOCK_FORMAT,
                instance: uuid::Uuid::new_v4().to_string(),
                pid: std::process::id(),
                host: host_name(),
                started: now,
                heartbeat: now,
            }),
            state: Mutex::new(State { writer: false, holder: None }),
            move_failed: Mutex::new(None),
            moved: AtomicBool::new(false),
        };
        lock.refresh();
        lock
    }

    /// Moves an older Kition's store into place; answers whether the store may be opened (the move
    /// is done, or there was nothing to move).
    fn migrate(&self) -> bool {
        if self.moved.load(Ordering::Acquire) {
            return true;
        }
        let me = self.me.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let result = crate::migrate::run(&self.root, &me);
        let mut failed = self.move_failed.lock().unwrap_or_else(PoisonError::into_inner);
        match result {
            Ok(()) => {
                *failed = None;
                self.moved.store(true, Ordering::Release);
                true
            }
            Err(error) => {
                let reason = error.to_string();
                if failed.as_deref() != Some(reason.as_str()) {
                    eprintln!("document data: the older store stays where it is: {reason}");
                }
                *failed = Some(reason);
                false
            }
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self) -> PathBuf {
        store_dir(&self.root).join(LOCK_FILE)
    }

    fn read_record(&self) -> io::Result<Option<LockRecord>> {
        Ok(read_confined(&self.root, &self.path())?.and_then(|bytes| serde_json::from_slice::<LockRecord>(&bytes).ok()))
    }

    fn write_record(&self, record: &LockRecord) -> io::Result<()> {
        let path = self.path();
        assert_safe(&self.root, &path, true)?;
        let mut bytes = serde_json::to_vec_pretty(record).map_err(io::Error::other)?;
        bytes.push(b'\n');
        write_atomically(&path, &bytes)
    }

    /// Creates the lock file only when there is none, answering whether it is this process's: a hard
    /// link fails when another process made one first.
    fn create_record(&self, record: &LockRecord) -> io::Result<bool> {
        self.create_record_linking(record, |from, to| fs::hard_link(from, to))
    }

    /// [`StoreLock::create_record`], given how the file system links a file.
    fn create_record_linking(&self, record: &LockRecord, link: impl FnOnce(&Path, &Path) -> io::Result<()>) -> io::Result<bool> {
        let path = self.path();
        assert_safe(&self.root, &path, true)?;
        let temporary = store_dir(&self.root).join(format!(".{LOCK_FILE}.{}.tmp", record.instance));
        let mut bytes = serde_json::to_vec_pretty(record).map_err(io::Error::other)?;
        bytes.push(b'\n');
        write_atomically(&temporary, &bytes)?;
        let linked = link(&temporary, &path);
        let _ = fs::remove_file(&temporary);
        match linked {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            // A file system without hard links: exFAT and FAT, the usual ones of a memory card, and
            // some network shares.
            Err(_) => {
                use std::io::Write as _;
                let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(file) => file,
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                    Err(error) => return Err(error),
                };
                if let Err(error) = file.write_all(&bytes).and_then(|()| crate::safety::sync_file(&file)) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                self.settled(record)
            }
        }
    }

    /// Whether the lock file is still `record`'s once a process that took it at the same time has
    /// written its own: the last one written wins, and the other sees it here (or at its next heartbeat).
    fn settled(&self, record: &LockRecord) -> io::Result<bool> {
        std::thread::sleep(Duration::from_millis(50));
        Ok(self.read_record()?.is_some_and(|after| after.instance == record.instance))
    }

    fn set_state(&self, next: State) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *state != next;
        *state = next;
        changed
    }

    fn try_refresh(&self) -> io::Result<State> {
        ensure_store(&self.root)?;
        let now = now_ms();
        let mut me = self.me.lock().unwrap_or_else(PoisonError::into_inner).clone();
        me.heartbeat = now;
        let Some(raw) = read_confined(&self.root, &self.path())? else {
            if self.create_record(&me)? {
                *self.me.lock().unwrap_or_else(PoisonError::into_inner) = me;
                return Ok(State { writer: true, holder: None });
            }
            // Another process made it first.
            return Ok(State { writer: false, holder: self.read_record()? });
        };
        // A lock file that does not parse (a torn write) is stale.
        let current = serde_json::from_slice::<LockRecord>(&raw).ok();
        let take = match &current {
            Some(record) if record.instance == me.instance => true,
            Some(record) => is_stale(record, &me, now),
            None => true,
        };
        if !take {
            return Ok(State { writer: false, holder: current });
        }
        let taking_over = current.as_ref().is_none_or(|record| record.instance != me.instance);
        self.write_record(&me)?;
        *self.me.lock().unwrap_or_else(PoisonError::into_inner) = me.clone();
        if taking_over && !self.settled(&me)? {
            return Ok(State { writer: false, holder: self.read_record()? });
        }
        Ok(State { writer: true, holder: None })
    }

    /// Touches the lock when this process holds it, takes it over when it is stale, and answers
    /// whether the access changed.
    pub fn refresh(&self) -> bool {
        if !self.migrate() {
            return self.set_state(State { writer: false, holder: None });
        }
        let next = self.try_refresh().unwrap_or(State { writer: false, holder: None });
        self.set_state(next)
    }

    pub fn is_writer(&self) -> bool {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).writer
    }

    /// `{ writable, holder: { host, pid, started, heartbeat, sameHost } | null, moveFailed: string |
    /// null }`; `moveFailed` says why an older Kition's store could not be moved into place.
    pub fn status(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let host = self.me.lock().unwrap_or_else(PoisonError::into_inner).host.clone();
        json!({
            "writable": state.writer,
            "holder": state.holder.map(|holder| json!({
                "host": holder.host,
                "pid": holder.pid,
                "started": holder.started,
                "heartbeat": holder.heartbeat,
                "sameHost": holder.host == host,
            })),
            "moveFailed": self.move_failed.lock().unwrap_or_else(PoisonError::into_inner).clone(),
        })
    }

    /// Removes the lock file when this process holds it.
    pub fn release(&self) {
        let instance = self.me.lock().unwrap_or_else(PoisonError::into_inner).instance.clone();
        if self.is_writer() && self.read_record().ok().flatten().is_some_and(|record| record.instance == instance) {
            let _ = fs::remove_file(self.path());
        }
        self.set_state(State { writer: false, holder: None });
    }

    /// Touches the lock every `HEARTBEAT` from a thread of its own (taking it over when it goes
    /// stale), for as long as `lock` is alive; calls `on_change` with the new status when this
    /// process's access changes.
    pub fn keep_alive(lock: &Arc<Self>, on_change: impl Fn(Value) + Send + 'static) -> io::Result<()> {
        let weak: Weak<Self> = Arc::downgrade(lock);
        std::thread::Builder::new()
            .name("kition-store-lock".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(HEARTBEAT);
                    let Some(lock) = weak.upgrade() else {
                        return;
                    };
                    if lock.refresh() {
                        on_change(lock.status());
                    }
                }
            })
            .map(|_| ())
    }
}

/// Writes `me` into the lock file at `path` (such as an older Kition's store's) unless a live process
/// holds it; answers whether `me` holds it now.
pub(crate) fn claim(root: &Path, path: &Path, me: &LockRecord) -> io::Result<bool> {
    assert_safe(root, path, true)?;
    let now = now_ms();
    let current = read_confined(root, path)?.and_then(|bytes| serde_json::from_slice::<LockRecord>(&bytes).ok());
    if current.as_ref().is_some_and(|record| record.instance != me.instance && !is_stale(record, me, now)) {
        return Ok(false);
    }
    let mut record = me.clone();
    record.heartbeat = now;
    let mut bytes = serde_json::to_vec_pretty(&record).map_err(io::Error::other)?;
    bytes.push(b'\n');
    write_atomically(path, &bytes)?;
    Ok(true)
}

/// Removes the lock file at `path` when it names `me`.
pub(crate) fn unclaim(root: &Path, path: &Path, me: &LockRecord) {
    let ours = assert_safe(root, path, true).is_ok()
        && read_confined(root, path)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<LockRecord>(&bytes).ok())
            .is_some_and(|record| record.instance == me.instance);
    if ours {
        let _ = fs::remove_file(path);
    }
}

/// The threads of this process that want one store's commit lock. The system gives it to whoever asks
/// first after it is free: one that asked every now and then met the others' commits each time, and
/// gave up although none of them took long.
pub(crate) struct Line {
    waiting: Mutex<Waiting>,
    moved: Condvar,
    /// How long nobody may get on before a thread gives up.
    patience: Duration,
}

#[derive(Default)]
struct Waiting {
    /// The number of the thread that came last.
    last: u64,
    /// Whose turn it is, then who comes after.
    turns: VecDeque<u64>,
    /// When a thread that got the commit lock was done with it.
    got_on: Option<Instant>,
}

impl Default for Line {
    fn default() -> Self {
        Self { waiting: Mutex::default(), moved: Condvar::new(), patience: SHORT_WAIT }
    }
}

impl Line {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the threads that came before this one, as long as they get on: `STORE_BUSY` when
    /// none has for `SHORT_WAIT`.
    pub(crate) fn turn(&self) -> io::Result<Turn<'_>> {
        let came = Instant::now();
        let mut waiting = self.waiting();
        waiting.last += 1;
        let number = waiting.last;
        waiting.turns.push_back(number);
        loop {
            let still = waiting.got_on.map_or(came, |got_on| got_on.max(came)).elapsed();
            let Some(left) = self.patience.checked_sub(still).filter(|left| !left.is_zero()) else {
                waiting.turns.retain(|turn| *turn != number);
                self.moved.notify_all();
                return Err(io::Error::other(format!("{STORE_BUSY}: this process is writing to the store for {} s", still.as_secs())));
            };
            if waiting.turns.front() == Some(&number) {
                return Ok(Turn { line: self, number, got_on: false });
            }
            waiting = self.moved.wait_timeout(waiting, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// A thread's turn to ask for the commit lock, until dropped.
pub(crate) struct Turn<'a> {
    line: &'a Line,
    number: u64,
    got_on: bool,
}

impl Turn<'_> {
    /// The thread has the commit lock: those after it wait on.
    pub(crate) fn got_on(&mut self) {
        self.got_on = true;
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut waiting = self.line.waiting();
        waiting.turns.retain(|turn| *turn != self.number);
        if self.got_on {
            waiting.got_on = Some(Instant::now());
        }
        self.line.moved.notify_all();
    }
}

/// The right to commit to `root`'s store, held until dropped (see the module documentation).
pub(crate) struct CommitLock {
    /// Closing the file frees the system's lock on it. `None`: this file system has no locks.
    _file: Option<fs::File>,
}

impl CommitLock {
    /// Waits up to `SHORT_WAIT` for another process's commit (`STORE_BUSY` after it), then refuses
    /// (`STORE_READ_ONLY`) when `store.lock` names another process. No lock file is no other writer.
    pub(crate) fn take(root: &Path) -> io::Result<Self> {
        let held = Self::hold(root)?;
        let named = read_confined(root, &store_dir(root).join(LOCK_FILE))?.and_then(|bytes| serde_json::from_slice::<LockRecord>(&bytes).ok());
        if named.is_some_and(|record| record.pid != std::process::id() || record.host != host_name()) {
            return Err(io::Error::other(STORE_READ_ONLY));
        }
        Ok(held)
    }

    /// Keeps every process from committing until dropped, for a reader too: it waits as `take` does
    /// and asks for no right to write.
    pub(crate) fn hold(root: &Path) -> io::Result<Self> {
        let path = ensure_store(root)?.join(COMMIT_LOCK);
        assert_safe(root, &path, true)?;
        let file = fs::OpenOptions::new().write(true).create(true).truncate(false).open(&path)?;
        let deadline = Instant::now() + SHORT_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: Some(file) }),
                Err(fs::TryLockError::WouldBlock) if Instant::now() >= deadline => {
                    return Err(io::Error::other(format!("{STORE_BUSY}: {} stays taken", path.display())));
                }
                Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
                Err(fs::TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => return Ok(Self { _file: None }),
                Err(fs::TryLockError::Error(error)) => return Err(error),
            }
        }
    }
}

/// What a short lock file says about its holder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ShortRecord {
    pid: u32,
    host: String,
    /// Milliseconds since the Unix epoch.
    taken: u64,
    token: String,
}

/// A short lock, held until dropped (see the module documentation).
#[derive(Debug)]
pub struct FileLock {
    path: PathBuf,
    token: String,
    /// Open for as long as the lock is held: the system then answers that its holder lives (`hold`).
    file: Option<fs::File>,
}

/// Creates the lock file `path`, which must not exist, open so that the system knows its holder: on
/// Unix by the system's lock on it, on Windows by an open file that others read and write but cannot
/// delete. `None`: another taker removed it before it was locked (this process was suspended between
/// the two past `SHORT_STALE_AFTER`), so nothing is held.
fn hold(path: &Path) -> io::Result<Option<fs::File>> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE.
        options.share_mode(0x1 | 0x2);
    }
    let file = options.open(path)?;
    Ok(lock_made(file, path))
}

/// Locks the file `hold` made at `path`; `None` when it is not there any more.
fn lock_made(file: fs::File, path: &Path) -> Option<fs::File> {
    // Another taker looks at the file for a moment only. A file system without locks: the record's
    // process and age decide, as before.
    #[cfg(unix)]
    let _ = file.lock();
    Some(file).filter(|file| is_at(file, path))
}

/// Whether the open `file` is still the one at `path`, not one removed and perhaps made again since.
#[cfg(unix)]
fn is_at(file: &fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let id = |metadata: fs::Metadata| (metadata.dev(), metadata.ino());
    matches!((file.metadata().map(id), fs::symlink_metadata(path).map(id)), (Ok(open), Ok(there)) if open == there)
}

/// Windows deletes no file that is open as `hold` opens it.
#[cfg(not(unix))]
fn is_at(_file: &fs::File, _path: &Path) -> bool {
    true
}

impl FileLock {
    /// Takes the lock file `path` (its folder must exist), waiting up to `SHORT_WAIT` for its
    /// holder; `STORE_BUSY` when it stays taken.
    pub(crate) fn acquire(path: &Path) -> io::Result<Self> {
        let record = ShortRecord { pid: std::process::id(), host: host_name(), taken: now_ms(), token: uuid::Uuid::new_v4().to_string() };
        let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        let deadline = std::time::Instant::now() + SHORT_WAIT;
        loop {
            match hold(path) {
                Ok(None) => continue,
                Ok(Some(mut file)) => {
                    use std::io::Write as _;
                    let written = file.write_all(&bytes).and_then(|()| crate::safety::sync_file(&file));
                    if let Err(error) = written {
                        drop(file);
                        let _ = fs::remove_file(path);
                        return Err(error);
                    }
                    return Ok(Self { path: path.to_path_buf(), token: record.token, file: Some(file) });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            Self::remove_if_stale(path);
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::other(format!("{STORE_BUSY}: {} stays taken", path.display())));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Removes the lock file `path` when its holder is gone: its process ended, or it is older than
    /// `SHORT_STALE_AFTER` (also a file that does not read, by its modification time). Never while
    /// its holder has it open on this computer, however old it is: a suspended process goes on with
    /// its change when it wakes.
    fn remove_if_stale(path: &Path) {
        // Held until this returns, so no other taker judges the same file meanwhile. On Windows the
        // holder's open file refuses the removal below.
        #[cfg(unix)]
        let _judged = {
            let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(path) else {
                return;
            };
            if matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)) {
                return;
            }
            // Locked too late: the file at the path is another taker's by now.
            if !is_at(&file, path) {
                return;
            }
            file
        };
        let Ok(bytes) = fs::read(path) else {
            return;
        };
        let stale = match serde_json::from_slice::<ShortRecord>(&bytes) {
            Ok(record) => {
                (record.host == host_name() && !process_running(record.pid))
                    || now_ms().saturating_sub(record.taken) > SHORT_STALE_AFTER.as_millis() as u64
            }
            // Being written by its taker, or torn: stale only when old.
            Err(_) => fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > SHORT_STALE_AFTER),
        };
        // Removed only when it still holds what was judged, so a lock taken meanwhile stays.
        if stale && fs::read(path).is_ok_and(|now| now == bytes) {
            let _ = fs::remove_file(path);
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let ours = fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ShortRecord>(&bytes).ok())
            .is_some_and(|record| record.token == self.token);
        // On Windows an open file is not deleted; on Unix it is deleted before its lock goes.
        #[cfg(windows)]
        drop(self.file.take());
        if ours {
            let _ = fs::remove_file(&self.path);
        }
        drop(self.file.take());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("workspace");
        fs::create_dir_all(&root).unwrap_or_else(|err| panic!("{err}"));
        (temp, root)
    }

    fn lock_file(root: &Path) -> PathBuf {
        root.join(".kition/data").join(LOCK_FILE)
    }

    fn rewrite(root: &Path, edit: impl FnOnce(&mut LockRecord)) {
        let bytes = fs::read(lock_file(root)).unwrap_or_default();
        let mut record: LockRecord = serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{err}"));
        edit(&mut record);
        let bytes = serde_json::to_vec(&record).unwrap_or_default();
        fs::write(lock_file(root), bytes).unwrap_or_else(|err| panic!("{err}"));
    }

    #[test]
    fn has_one_writer_and_takes_over_a_stale_lock() {
        let (_temp, root) = workspace();
        let first = StoreLock::open(&root);
        assert!(first.is_writer());
        assert!(lock_file(&root).is_file());

        // Another process (here: another device, by file sync) opens it read-only.
        rewrite(&root, |record| {
            record.host = "other-device".into();
            record.instance = "other".into();
        });
        let second = StoreLock::open(&root);
        assert!(!second.is_writer());
        let status = second.status();
        assert_eq!(status["writable"], json!(false));
        assert_eq!(status["holder"]["host"], json!("other-device"));
        assert_eq!(status["holder"]["sameHost"], json!(false));
        // The first one sees that the lock is no longer its own.
        assert!(first.refresh());
        assert!(!first.is_writer());

        // A heartbeat stops: the lock goes stale and is taken over.
        rewrite(&root, |record| record.heartbeat = now_ms() - STALE_AFTER.as_millis() as u64 - 1_000);
        assert!(second.refresh());
        assert!(second.is_writer());
        assert!(!second.refresh(), "the writer's heartbeat changes nothing");
        first.refresh();
        assert!(!first.is_writer());
        assert_eq!(first.status()["holder"]["sameHost"], json!(true));

        second.release();
        assert!(!lock_file(&root).exists());
        assert!(first.refresh());
        assert!(first.is_writer());
    }

    /// regressions/issue-store-without-hard-links: exFAT, FAT and some network shares have none.
    #[test]
    fn a_folder_without_hard_links_has_one_writer() {
        let (_temp, root) = workspace();
        let lock = StoreLock::open(&root);
        let me = lock.me.lock().unwrap_or_else(PoisonError::into_inner).clone();
        lock.release();
        assert!(!lock_file(&root).exists());
        let none = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
        assert_eq!(lock.create_record_linking(&me, none).ok(), Some(true), "the lock is made without a link");
        let holder = |lock: &StoreLock| lock.read_record().ok().flatten().map(|record| record.instance);
        assert_eq!(holder(&lock), Some(me.instance.clone()));
        let other = LockRecord { instance: "other".into(), ..me.clone() };
        assert_eq!(lock.create_record_linking(&other, none).ok(), Some(false), "one is there");
        assert_eq!(holder(&lock), Some(me.instance));
        let left = fs::read_dir(root.join(".kition/data"))
            .map(|entries| entries.flatten().filter(|entry| entry.path().extension().is_some_and(|end| end == "tmp")).count());
        assert_eq!(left.ok(), Some(0), "no temporary file stays");
        // The process that made it so holds the lock.
        lock.refresh();
        assert!(lock.is_writer());
    }

    #[test]
    fn takes_over_the_lock_of_a_process_that_ended() {
        let (_temp, root) = workspace();
        let first = StoreLock::open(&root);
        assert!(first.is_writer());
        // A process of this host that is no longer running (a pid that cannot exist).
        rewrite(&root, |record| {
            record.instance = "ended".into();
            record.pid = u32::MAX - 1;
        });
        let second = StoreLock::open(&root);
        if cfg!(unix) {
            assert!(second.is_writer());
        }
        assert!(first.refresh());
        assert!(!first.is_writer());
        // A damaged lock file is taken over too.
        fs::write(lock_file(&root), b"garbage").unwrap_or_else(|err| panic!("{err}"));
        assert!(first.refresh());
        assert!(first.is_writer());
    }

    #[test]
    fn a_short_lock_has_one_holder_and_outlives_no_dead_one() {
        let (_temp, root) = workspace();
        let path = root.join("x.lock");
        let held = FileLock::acquire(&path).unwrap_or_else(|err| panic!("{err}"));
        // Another thread waits until it is dropped.
        let waiter = {
            let path = path.clone();
            std::thread::spawn(move || FileLock::acquire(&path).map(|_| ()))
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiter.is_finished(), "the second taker waits");
        drop(held);
        assert!(waiter.join().is_ok_and(|taken| taken.is_ok()));
        assert!(!path.exists(), "the lock goes with its holder");

        // A holder that died (a pid that cannot exist on this host) leaves a lock the next taker removes.
        let dead = ShortRecord { pid: u32::MAX - 1, host: host_name(), taken: now_ms(), token: "dead".into() };
        fs::write(&path, serde_json::to_vec(&dead).unwrap_or_default()).unwrap_or_else(|err| panic!("{err}"));
        if cfg!(unix) {
            assert!(FileLock::acquire(&path).is_ok());
        }
        // So does one older than SHORT_STALE_AFTER, of another device.
        let old =
            ShortRecord { pid: 1, host: "other-device".into(), taken: now_ms() - SHORT_STALE_AFTER.as_millis() as u64 - 1, token: "old".into() };
        fs::write(&path, serde_json::to_vec(&old).unwrap_or_default()).unwrap_or_else(|err| panic!("{err}"));
        let taken = FileLock::acquire(&path).unwrap_or_else(|err| panic!("{err}"));
        // A lock that is not ours any more is left when ours is dropped.
        let other = ShortRecord { pid: 1, host: "other-device".into(), taken: now_ms(), token: "theirs".into() };
        fs::write(&path, serde_json::to_vec(&other).unwrap_or_default()).unwrap_or_else(|err| panic!("{err}"));
        drop(taken);
        assert!(path.exists());
    }

    /// A holder that was suspended past `SHORT_STALE_AFTER` goes on with its change when it wakes, so
    /// nobody takes its lock meanwhile, whatever its age.
    #[test]
    fn a_short_lock_is_not_taken_from_a_holder_that_lives() {
        let (_temp, root) = workspace();
        let path = root.join("x.lock");
        let held = FileLock::acquire(&path).unwrap_or_else(|err| panic!("{err}"));
        // As it reads once its holder slept past `SHORT_STALE_AFTER`.
        let long = ShortRecord {
            pid: std::process::id(),
            host: host_name(),
            taken: now_ms() - SHORT_STALE_AFTER.as_millis() as u64 - 1_000,
            token: held.token.clone(),
        };
        fs::write(&path, serde_json::to_vec(&long).unwrap_or_default()).unwrap_or_else(|err| panic!("{err}"));
        let waiter = {
            let path = path.clone();
            std::thread::spawn(move || FileLock::acquire(&path).map(|_| ()))
        };
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waiter.is_finished(), "the second taker waits for the holder, not for its age");
        assert!(path.exists());
        drop(held);
        assert!(waiter.join().is_ok_and(|taken| taken.is_ok()));
        assert!(!path.exists());
    }

    /// The process id of a process that ran and has ended.
    #[cfg(unix)]
    fn ended_process() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap_or_else(|err| panic!("{err}"));
        let pid = child.id();
        child.wait().unwrap_or_else(|err| panic!("{err}"));
        pid
    }

    #[cfg(unix)]
    #[test]
    fn knows_whether_a_process_runs_by_the_systems_answer() {
        assert!(process_running(std::process::id()));
        assert!(process_running(1), "a process of another person runs, though this one may not signal it");
        assert!(!process_running(ended_process()));
        for never in [0, u32::MAX - 1, u32::MAX] {
            assert!(!process_running(never), "{never} is no process's id");
        }
    }

    /// A taker suspended between making its lock file and locking it, whose file another one removed
    /// meanwhile, holds nothing.
    #[cfg(unix)]
    #[test]
    fn a_lock_file_removed_before_it_was_locked_is_not_held() {
        let (_temp, root) = workspace();
        let path = root.join("x.lock");
        let late = || fs::File::create_new(&path).unwrap_or_else(|err| panic!("{err}"));
        let removed = || fs::remove_file(&path).unwrap_or_else(|err| panic!("{err}"));
        assert!(lock_made(late(), &path).is_some());
        removed();
        let file = late();
        removed();
        assert!(lock_made(file, &path).is_none(), "removed");
        let file = late();
        removed();
        let held = FileLock::acquire(&path).unwrap_or_else(|err| panic!("{err}"));
        assert!(lock_made(file, &path).is_none(), "another taker's file");
        assert!(path.exists());
        drop(held);
    }

    fn line(patience: Duration) -> Arc<Line> {
        Arc::new(Line { patience, ..Line::default() })
    }

    /// Waits until `count` threads are in the line, the one whose turn it is among them.
    fn in_line(line: &Line, count: usize) {
        while line.waiting().turns.len() < count {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn threads_take_turns_in_the_order_they_came() {
        let line = line(SHORT_WAIT);
        let (done, order) = mpsc::channel();
        let first = line.turn().unwrap_or_else(|error| panic!("{error}"));
        let threads: Vec<_> = (1..=4)
            .map(|name| {
                let (own, done) = (Arc::clone(&line), done.clone());
                let thread = std::thread::spawn(move || {
                    let mut turn = own.turn().unwrap_or_else(|error| panic!("{error}"));
                    turn.got_on();
                    let _ = done.send(name);
                });
                in_line(&line, name + 1);
                thread
            })
            .collect();
        assert!(order.try_recv().is_err(), "nobody goes before the first is done");
        drop(first);
        for thread in threads {
            assert!(thread.join().is_ok());
        }
        assert_eq!(order.try_iter().collect::<Vec<_>>(), [1, 2, 3, 4]);
    }

    #[test]
    fn a_thread_waits_as_long_as_the_line_gets_on() {
        let line = line(Duration::from_millis(50));
        let held = line.turn().unwrap_or_else(|error| panic!("{error}"));
        let refused = line.turn().err().map(|error| error.to_string()).unwrap_or_default();
        assert!(refused.starts_with(STORE_BUSY), "{refused}");
        assert_eq!(line.waiting().turns.len(), 1, "who gave up is not in the line any more");

        // The threads before this one get on, for longer than it would wait for one of them.
        line.waiting().got_on = Some(Instant::now() + Duration::from_secs(3600));
        let next = {
            let line = Arc::clone(&line);
            std::thread::spawn(move || line.turn().map(drop).is_ok())
        };
        in_line(&line, 2);
        std::thread::sleep(Duration::from_millis(150));
        assert!(!next.is_finished());
        drop(held);
        assert!(next.join().is_ok_and(|got| got));
    }
}
