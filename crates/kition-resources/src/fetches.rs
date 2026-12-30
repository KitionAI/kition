// Copied from kition-sdk crates/kition-resources/src/fetches.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Getting the files that are not in the folder yet. A package brings a group of files (the faces of
//! a family), so a package is what is downloaded, one at a time each: programs that want the same one
//! wait for each other's (a lock on a file of its own), and requests in one program share a thread.
//!
//! A file that cannot be had is so for now only: asked for again a little later, it is tried again.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{Folder, Lock, LockedFile, Sound, sha256_of};

/// Where the packages come from.
pub trait Source: Send + Sync + 'static {
    /// Writes each of `files`, which the package `from` (`<name>@<version>`) holds at their paths,
    /// into the folder `into`, which this download has to itself and which holds nothing yet but the mark of
    /// such a folder (`.kition-work`), named by its SHA-256 alone. Their bytes are checked afterwards;
    /// a source with several places to ask gives up on one whose bytes are wrong (`checked`).
    fn get(&self, from: &str, files: &[LockedFile], into: &Path, checked: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String>;

    /// The bytes of `file` when the program has them with it, whether or not a folder can be written.
    fn brought(&self, _file: &LockedFile) -> Option<Vec<u8>> {
        None
    }
}

/// The files a program was installed with, before `then`: those `read` answers need no download, and are
/// there also when the machine's own folder was cleaned, or cannot be written.
pub struct Brought<R, S> {
    pub read: R,
    pub then: S,
}

impl<R: Fn(&LockedFile) -> Option<Vec<u8>> + Send + Sync + 'static, S: Source> Source for Brought<R, S> {
    fn get(&self, from: &str, files: &[LockedFile], into: &Path, checked: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String> {
        let mut left = Vec::new();
        for file in files {
            let to = into.join(&file.sha256);
            // One whose bytes are others is as one that is not there.
            if !(self.read)(file).is_some_and(|bytes| std::fs::write(&to, bytes).is_ok() && checked(file, &to)) {
                left.push(file.clone());
            }
        }
        if left.is_empty() { Ok(()) } else { self.then.get(from, &left, into, checked) }
    }

    fn brought(&self, file: &LockedFile) -> Option<Vec<u8>> {
        (self.read)(file).filter(|bytes| sha256_of(bytes) == file.sha256).or_else(|| self.then.brought(file))
    }
}

/// Where a file stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// It is in the folder.
    Here,
    /// It is on its way.
    Coming,
    /// It cannot be had now, and why: without a connection, or with a full disk. Asking again tries
    /// again.
    Unavailable(String),
    /// No kit of this machine lists it: it is never got.
    Unlisted,
}

/// A file as a host gives it out ([`Fetches::give`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Given {
    /// It is in the folder.
    File(PathBuf),
    /// The folder does not take it (a full disk, a home nobody may write); these are its bytes, from
    /// what the program was installed with.
    Bytes(Vec<u8>),
}

/// How long a failed download is not tried again: a page that asks on every draw does not hammer a
/// registry, and a person who reconnects does not notice.
const PAUSE: Duration = Duration::from_secs(2);

/// The file in each folder that a download works in: by it alone, never by the folder's name, is the work of a
/// program that died known from what somebody keeps there. `kition` marks its own work in the same folder with a
/// file of this name, and deletes what is a day old.
const WORK_MARK: &str = ".kition-work";

/// Gets files into a [`Folder`].
#[derive(Clone)]
pub struct Fetches(Arc<Inner>);

struct Inner {
    folder: Folder,
    /// A folder on the same disk for what is not whole yet, and for the locks between programs.
    tmp: PathBuf,
    source: Box<dyn Source>,
    packages: Mutex<HashMap<String, Package>>,
    changed: Condvar,
    /// The files whose bytes this program has seen to be right.
    sound: Sound,
}

enum Package {
    Coming,
    Failed(String, Instant),
}

impl Fetches {
    /// `tmp` is a folder on the same disk as `folder` for what is on its way, the program's own.
    pub fn new(folder: Folder, tmp: impl Into<PathBuf>, source: impl Source) -> Self {
        // Without a `/` or `/.` at its end, by which the system looks behind a link of that name.
        let (tmp, source) = (tmp.into().components().collect(), Box::new(source));
        Self(Arc::new(Inner { folder, tmp, source, packages: Mutex::default(), changed: Condvar::new(), sound: Sound::default() }))
    }

    #[must_use]
    pub fn folder(&self) -> &Folder {
        &self.0.folder
    }

    /// Where `file` of `lock` stands, at once; one that is not here is on its way from now on. The
    /// bytes of one that is here are read the first time this program gives it, and again once it is
    /// another file: one that was damaged or changed on the disk is got again in its place, and so is a
    /// link.
    pub fn ask(&self, lock: &Lock, file: &LockedFile) -> State {
        if self.0.here(file) {
            return State::Here;
        }
        let Some(from) = file.from.clone() else {
            return State::Unavailable(format!("{} comes with the kit, and its package has not brought it: install the kit again", file.path));
        };
        let mut packages = self.0.packages();
        match packages.get(&from) {
            Some(Package::Coming) => return State::Coming,
            Some(Package::Failed(why, at)) if at.elapsed() < PAUSE => return State::Unavailable(why.clone()),
            _ => {}
        }
        packages.insert(from.clone(), Package::Coming);
        drop(packages);
        let files: Vec<LockedFile> = lock.files.iter().filter(|other| other.from.as_deref() == Some(&from)).cloned().collect();
        let inner = Arc::clone(&self.0);
        let work = move || {
            let got = inner.get(&from, &files);
            let mut packages = inner.packages();
            match got {
                Ok(()) => packages.remove(&from),
                Err(why) => packages.insert(from, Package::Failed(why, Instant::now())),
            };
            drop(packages);
            inner.changed.notify_all();
        };
        std::thread::spawn(work);
        State::Coming
    }

    /// Waits until `file` of `lock` is here or cannot be had, `limit` at most ([`State::Coming`] then).
    pub fn wait(&self, lock: &Lock, file: &LockedFile, limit: Duration) -> State {
        let until = Instant::now() + limit;
        let mut state = self.ask(lock, file);
        while state == State::Coming {
            let packages = self.0.packages();
            let from = file.from.as_deref().unwrap_or_default();
            state = match packages.get(from) {
                Some(Package::Coming) => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return State::Coming;
                    }
                    drop(self.0.changed.wait_timeout(packages, left).unwrap_or_else(PoisonError::into_inner));
                    continue;
                }
                Some(Package::Failed(why, _)) => State::Unavailable(why.clone()),
                None if self.0.here(file) => State::Here,
                None => State::Unavailable(format!("{} is not in {from}", file.path)),
            };
        }
        state
    }

    /// The file `lock` lists under the name `name` ([`LockedFile::name`]), got when it is not here:
    /// what a page asks a host for. Waits `limit` at most.
    ///
    /// # Errors
    ///
    /// Where it stands, when it is not here.
    pub fn named(&self, lock: &Lock, name: &str, limit: Duration) -> Result<PathBuf, State> {
        let file = lock.named(name).ok_or(State::Unlisted)?;
        match self.wait(lock, file, limit) {
            State::Here => Ok(self.0.folder.path(file)),
            state => Err(state),
        }
    }

    /// [`Fetches::named`], and when the folder takes nothing the bytes of a file the program was
    /// installed with ([`Brought`]): what a host answers a page with.
    ///
    /// # Errors
    ///
    /// Where it stands, when it can be had neither way.
    pub fn give(&self, lock: &Lock, name: &str, limit: Duration) -> Result<Given, State> {
        match self.named(lock, name, limit) {
            Ok(path) => Ok(Given::File(path)),
            Err(State::Unavailable(why)) => {
                let bytes = lock.named(name).and_then(|file| self.0.source.brought(file));
                bytes.map(Given::Bytes).ok_or(State::Unavailable(why))
            }
            Err(state) => Err(state),
        }
    }

    /// Where the file named `name` ([`LockedFile::name`]) is, when it is in the folder with the bytes
    /// its name says, whichever lock lists it. Any other path is no name, and nothing outside the
    /// folder is read, by a link either.
    #[must_use]
    pub fn here(&self, name: &str) -> Option<PathBuf> {
        self.0.sound(name)
    }
}

impl Inner {
    fn packages(&self) -> MutexGuard<'_, HashMap<String, Package>> {
        self.packages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `file` is in the folder with the bytes the lock names.
    fn here(&self, file: &LockedFile) -> bool {
        self.folder.has(file) && self.sound(&file.name()).is_some()
    }

    /// Where the file named `name` is, when it is itself in the folder and has the bytes its name says:
    /// read once as it is ([`Sound`]). A name with its length says that it was placed whole, not that the
    /// disk kept it.
    fn sound(&self, name: &str) -> Option<PathBuf> {
        let path = self.folder.itself(name)?;
        let hash = name.rsplit('/').next().and_then(|file| file.split('.').next()).unwrap_or_default();
        self.sound.open(&path, hash).map(|_| path)
    }

    /// Brings `files` of the package `from` into the folder, unless another program did meanwhile. Not by way
    /// of a link in the place of `tmp`: the folder it leads to is not the host's to write in.
    fn get(&self, from: &str, files: &[LockedFile]) -> Result<(), String> {
        if std::fs::symlink_metadata(&self.tmp).is_ok_and(|there| there.file_type().is_symlink()) {
            return Err(format!(
                "{} is a link, and files are made whole in a folder of the program's own there: remove the link",
                self.tmp.display()
            ));
        }
        std::fs::create_dir_all(&self.tmp).map_err(|error| format!("cannot write {}: {error}", self.tmp.display()))?;
        let key = &sha256_of(from.as_bytes())[..16];
        // Held until the end of the download; the system lets go of it when the program dies.
        let lock_file = self.tmp.join(format!("resource-{key}.lock"));
        // As it is: a file of that name may be somebody's.
        let held = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock_file);
        let held = held.map_err(|error| format!("cannot write {}: {error}", lock_file.display()))?;
        held.lock().map_err(|error| format!("cannot lock {}: {error}", lock_file.display()))?;
        let missing: Vec<LockedFile> = files.iter().filter(|file| !self.here(file)).cloned().collect();
        if missing.is_empty() {
            return Ok(());
        }
        let work = self.work(key)?;
        let checked = |file: &LockedFile, at: &Path| std::fs::read(at).is_ok_and(|bytes| sha256_of(&bytes) == file.sha256);
        let got = self.source.get(from, &missing, &work, &checked);
        // Those that came are kept also when another of the package did not.
        let placed = got.and_then(|()| missing.iter().map(|file| self.folder.place(&work.join(&file.sha256), file)).fold(Ok(()), Result::and));
        let _ = std::fs::remove_dir_all(&work);
        placed
    }

    /// A new folder in `tmp` for the download of the package `key`, whose lock this program holds. One name for
    /// each package, so what a program that died left is taken away by the next; what is there without the mark
    /// of such work ([`WORK_MARK`]) is somebody's and stays, and the work is in a folder beside it.
    fn work(&self, key: &str) -> Result<PathBuf, String> {
        let mut work = self.tmp.join(format!("resource-{key}"));
        let mut beside = 1;
        loop {
            // Neither a link to a folder nor a link in the place of the mark.
            let itself = |path: &Path| std::fs::symlink_metadata(path).ok();
            if itself(&work).is_some_and(|there| there.is_dir()) && itself(&work.join(WORK_MARK)).is_some_and(|mark| mark.is_file()) {
                let _ = std::fs::remove_dir_all(&work);
            }
            match std::fs::create_dir(&work) {
                Ok(()) => break,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    beside += 1;
                    work = self.tmp.join(format!("resource-{key}-{beside}"));
                }
                Err(error) => return Err(format!("cannot write {}: {error}", work.display())),
            }
        }
        std::fs::write(work.join(WORK_MARK), "kition works in this folder, and deletes it.\n").map_err(|error| {
            let _ = std::fs::remove_dir_all(&work);
            format!("cannot write {}: {error}", work.display())
        })?;
        Ok(work)
    }
}
