// Copied from kition-sdk crates/kition-resources/src/fetches.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Getting the files that are not in the folder yet. A package brings a group of files (the faces of
//! a family), so a package is what is downloaded, one at a time each: programs that want the same one
//! wait for each other's (a lock on a file of its own), and requests in one program share a thread.
//!
//! A file that cannot be had is so for now only: asked for again a little later, it is tried again.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{Folder, Lock, LockedFile, Sound, sha256_of};

/// Where the packages come from.
pub trait Source: Send + Sync + 'static {
    /// Writes each of `files`, which the package `from` (`<name>@<version>`) holds at their paths,
    /// into the empty folder `into`, named by its SHA-256 alone. Their bytes are checked afterwards;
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
    pub fn new(folder: Folder, tmp: impl Into<PathBuf>, source: impl Source) -> Self {
        let (tmp, source) = (tmp.into(), Box::new(source));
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

    /// Brings `files` of the package `from` into the folder, unless another program did meanwhile.
    fn get(&self, from: &str, files: &[LockedFile]) -> Result<(), String> {
        std::fs::create_dir_all(&self.tmp).map_err(|error| format!("cannot write {}: {error}", self.tmp.display()))?;
        let key = &sha256_of(from.as_bytes())[..16];
        // Held until the end of the download; the system lets go of it when the program dies.
        let lock_file = self.tmp.join(format!("resource-{key}.lock"));
        let held = File::create(&lock_file).map_err(|error| format!("cannot write {}: {error}", lock_file.display()))?;
        held.lock().map_err(|error| format!("cannot lock {}: {error}", lock_file.display()))?;
        let missing: Vec<LockedFile> = files.iter().filter(|file| !self.here(file)).cloned().collect();
        if missing.is_empty() {
            return Ok(());
        }
        // One name for each package: what a program that died left is taken away by the next.
        let work = self.tmp.join(format!("resource-{key}"));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|error| format!("cannot write {}: {error}", work.display()))?;
        let checked = |file: &LockedFile, at: &Path| std::fs::read(at).is_ok_and(|bytes| sha256_of(&bytes) == file.sha256);
        let got = self.source.get(from, &missing, &work, &checked);
        // Those that came are kept also when another of the package did not.
        let placed = got.and_then(|()| missing.iter().map(|file| self.folder.place(&work.join(&file.sha256), file)).fold(Ok(()), Result::and));
        let _ = std::fs::remove_dir_all(&work);
        placed
    }
}
