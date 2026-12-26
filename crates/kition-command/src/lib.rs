//! The `kition` command line Kition Desktop brings, put where other AI apps start it.
//!
//! ```text
//! <Kition home>/desktop/.lock              one Kition at a time puts, switches and removes
//! <Kition home>/desktop/off                the person turned the command off
//! <Kition home>/desktop/placed.json        the files Kition put there (`ours.rs`)
//! <Kition home>/desktop/bin/kition         the path that stays: what other apps are given
//! <Kition home>/desktop/bin/current        the version it starts, one line
//! <Kition home>/desktop/bin/<version>/     the program of one version
//! <Kition home>/desktop/bin/<version>.use  held by a running command of that version, never deleted
//! <Kition home>/kits/host.json             the kits of the Kition that put the command there
//! ```
//!
//! The path that stays is a symbolic link on macOS and Linux, which alone says what runs, and the
//! small program `kition-entry` on Windows, where a running program cannot be replaced; it reads
//! `current`. The command and `host.json` are one state: both change under the lock, and a Kition that
//! cannot put its own there leaves both as they were. One that is stopped between the two leaves the new
//! command with the kits of the old Kition, never the other way round, and the next start puts it right.
//! A file or folder in the way that Kition did not put there stays, and is named. Kition works without any of it: a system that
//! refuses the copy or the program is reported ([`PlaceError`]) and never waited for without end.

mod ours;

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use semver::Version;

use ours::{Ours, beside, digest, digest_there, itself, plain};

const PROGRAM: &str = if cfg!(windows) {
    "kition.exe"
} else {
    "kition"
};
const CURRENT: &str = "current";
/// The end of the name of the file a running command holds.
const USED: &str = ".use";
/// What Windows has at the path that stays, as an installed Kition has it.
#[cfg(windows)]
const ENTRY: &str = "kition-entry.exe";
/// How long it may take in all: another Kition may be at it, and a virus scanner reads a new program
/// before the program can state its version.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(25);

/// The environment variable that keeps the command away: `KITION_NO_COMMAND=1`.
pub const NO_COMMAND: &str = "KITION_NO_COMMAND";

/// What this Kition ships.
#[derive(Clone, Debug)]
pub struct Brought {
    /// The program, whatever its file is called; on Windows `kition-entry.exe` is beside it.
    pub program: PathBuf,
    /// The version `kition --version` states.
    pub version: String,
    /// What the command is told of this Kition's kits: the text of `kits/host.json`.
    pub kits: String,
}

/// The command is in place: `entry` starts `version`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub entry: PathBuf,
    pub version: String,
}

/// Why the command is not in place. What was there before still is, and still works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceError {
    /// `path` could not be read or written; `why` is the system's reason.
    NotWritten { path: PathBuf, why: String },
    /// `program` is there and does not run, which a system's rules or a virus scanner may forbid.
    /// It stays, so the person can allow it.
    NotRun { program: PathBuf, why: String },
    /// `program` started and had not stated its version in time: a virus scanner may be at it.
    Silent { program: PathBuf },
    /// `program` runs and is not the command this Kition brings; `why` says what it is.
    Wrong { program: PathBuf, why: String },
    /// `path` is in the way and Kition did not put it there: it stays as it is.
    NotOurs { path: PathBuf },
    /// Another Kition was putting its command there all along.
    Busy,
    /// The person turned the command off, perhaps in another Kition a moment ago.
    TurnedOff,
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWritten { path, why } => write!(f, "{}: {why}", path.display()),
            Self::NotRun { program, why } => {
                write!(f, "{} does not run: {why}", program.display())
            }
            Self::Silent { program } => {
                write!(f, "{} did not answer in time", program.display())
            }
            Self::Wrong { program, why } => {
                write!(f, "{} is not the kition command: {why}", program.display())
            }
            Self::NotOurs { path } => {
                write!(
                    f,
                    "{} is in the way, and Kition did not put it there",
                    path.display()
                )
            }
            Self::Busy => f.write_str("another Kition is putting its kition command in place"),
            Self::TurnedOff => f.write_str("the kition command is turned off"),
        }
    }
}

impl std::error::Error for PlaceError {}

/// Why this Kition puts no command there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    /// A build for developing Kition: the command is the installed Kition's.
    Build,
    /// [`NO_COMMAND`] is set.
    Environment,
    /// Turned off in Kition's settings.
    Person,
}

/// The command in one Kition home.
#[derive(Clone, Debug)]
pub struct DesktopCommand {
    home: PathBuf,
    /// How many more changes on the disk there are before a test stops Kition.
    #[cfg(test)]
    stops: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

/// What the path that stays started before a switch.
struct Before {
    marker: Option<Vec<u8>>,
    #[cfg(unix)]
    link: Option<PathBuf>,
}

impl DesktopCommand {
    pub fn in_home(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            #[cfg(test)]
            stops: None,
        }
    }

    /// The path that stays, whether or not something is there.
    pub fn entry(&self) -> PathBuf {
        self.folder().join(PROGRAM)
    }

    /// The program of one version.
    pub fn program(&self, version: &str) -> PathBuf {
        self.folder().join(version).join(PROGRAM)
    }

    /// The version the path that stays starts; `None` when no command is in place.
    #[cfg(unix)]
    pub fn current(&self) -> Option<String> {
        let link = fs::read_link(self.entry()).ok()?;
        let version = link.parent()?.to_str()?;
        (link.file_name()? == PROGRAM && Version::parse(version).is_ok())
            .then(|| version.to_owned())
    }

    /// The version the path that stays starts; `None` when no command is in place.
    #[cfg(windows)]
    pub fn current(&self) -> Option<String> {
        self.marked()
    }

    /// The version in place: the path that stays and the program it starts are both there and the
    /// program may be run. A virus scanner may have taken one away since.
    pub fn in_place(&self) -> Option<String> {
        self.current()
            .filter(|version| may_run(&self.program(version)) && self.entry().exists())
    }

    /// The version in the file `current`: what `kition-entry` starts, and how `kition` knows that
    /// the path that stays is there.
    fn marked(&self) -> Option<String> {
        let line = plain(&self.marker()).ok()??;
        let version = std::str::from_utf8(&line).ok()?.trim();
        Version::parse(version).is_ok().then(|| version.to_owned())
    }

    /// Whether this Kition puts its command there.
    pub fn enabled(&self, env: &dyn Fn(&str) -> Option<String>) -> bool {
        self.off(env).is_none()
    }

    /// Why this Kition puts no command there; `None` when it does.
    pub fn off(&self, env: &dyn Fn(&str) -> Option<String>) -> Option<Off> {
        self.off_in(cfg!(debug_assertions), env)
    }

    /// [`off`](Self::off) for a build that is one for developing Kition when `debug` is true.
    pub fn off_in(&self, debug: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<Off> {
        if debug {
            Some(Off::Build)
        } else if env(NO_COMMAND).is_some_and(|value| value.trim() == "1") {
            Some(Off::Environment)
        } else {
            self.turned_off().exists().then_some(Off::Person)
        }
    }

    /// Puts `brought` in place: the program is copied beside the version in use, compared with the
    /// original and asked for its version, and only then does the path that stays start it and is it
    /// told this Kition's kits. Nothing is written or started when all of it is there already.
    pub fn place(&self, brought: &Brought) -> Result<Placed, PlaceError> {
        self.place_within(PATIENCE, brought)
    }

    /// [`place`](Self::place), waiting for another Kition and for the program no longer than
    /// `patience` in all.
    pub fn place_within(
        &self,
        patience: Duration,
        brought: &Brought,
    ) -> Result<Placed, PlaceError> {
        let deadline = Instant::now() + patience;
        self.with_lock(patience, || {
            if self.turned_off().exists() {
                return Err(PlaceError::TurnedOff);
            }
            self.put(brought, deadline)?;
            // What cannot go now goes the next time.
            let _ = self
                .ours()
                .and_then(|mut ours| self.clean(&mut ours, Some(&brought.version)));
            Ok(Placed {
                entry: self.entry(),
                version: brought.version.clone(),
            })
        })
    }

    /// Whether something [`place`](Self::place) put there still works for the person: what makes the
    /// path that stays start a program, or what any `kition` is told of the kits.
    pub fn is_left(&self) -> bool {
        let ours = self.ours().ok();
        let left = |path: &Path| ours.as_ref().is_none_or(|ours| ours.has(&self.name(path)));
        [self.starter(), self.told()]
            .iter()
            .any(|path| itself(path).is_some() && left(path))
    }

    /// Takes away what [`place`](Self::place) put there, or says why it did not. A version in use stays
    /// until the next time, and on Windows the path that stays with it, which then starts nothing.
    pub fn remove(&self) -> Result<(), PlaceError> {
        self.remove_within(PATIENCE)
    }

    /// [`remove`](Self::remove), waiting for another Kition no longer than `patience`.
    pub fn remove_within(&self, patience: Duration) -> Result<(), PlaceError> {
        self.remove_when(patience, || true).map(drop)
    }

    /// Takes away the rest of a command that the person turned off. `false`, and nothing is changed, when
    /// it is turned on, perhaps in another Kition a moment ago.
    pub fn stay_off(&self, patience: Duration) -> Result<bool, PlaceError> {
        self.remove_when(patience, || self.turned_off().exists())
    }

    /// [`remove_within`](Self::remove_within) when it is `wanted`, which is asked once no other Kition is
    /// at it. `false`, and nothing is changed, when it is not.
    pub fn remove_when(
        &self,
        patience: Duration,
        wanted: impl FnOnce() -> bool,
    ) -> Result<bool, PlaceError> {
        // Whoever puts something there has made the lock first.
        if !self.lock().exists() && !self.folder().exists() && !self.told().exists() {
            return Ok(wanted());
        }
        self.with_lock(patience, || {
            if !wanted() {
                return Ok(false);
            }
            let mut ours = self.ours()?;
            self.put_off(&ours)?;
            self.sweep(&mut ours).map(|()| true)
        })
    }

    /// The person wants no command: it is taken away, and stays away until
    /// [`turn_on`](Self::turn_on). One that cannot be taken away stays turned on, as it was. After any
    /// other error it is off, and what the error names is still on the disk ([`remove`](Self::remove)
    /// tries again).
    pub fn turn_off(&self) -> Result<(), PlaceError> {
        let mark = self.turned_off();
        self.with_lock(PATIENCE, || {
            let mut ours = self.ours()?;
            self.write(
                &mark,
                b"The kition command was turned off in Kition's settings.\n",
            )?;
            self.put_off(&ours).inspect_err(|_| {
                let _ = fs::remove_file(&mark);
            })?;
            self.sweep(&mut ours)
        })
    }

    /// The person wants the command again; [`place`](Self::place) puts it there.
    pub fn turn_on(&self) -> Result<(), PlaceError> {
        self.with_lock(PATIENCE, || self.gone(&self.turned_off()))
    }

    fn folder(&self) -> PathBuf {
        self.home.join("desktop").join("bin")
    }

    fn marker(&self) -> PathBuf {
        self.folder().join(CURRENT)
    }

    fn turned_off(&self) -> PathBuf {
        self.home.join("desktop").join("off")
    }

    fn told(&self) -> PathBuf {
        self.home.join("kits").join("host.json")
    }

    /// The lock is outside `bin`, which [`remove`](Self::remove) deletes: a lock file that is deleted
    /// locks nobody out.
    fn lock(&self) -> PathBuf {
        self.home.join("desktop").join(".lock")
    }

    fn list(&self) -> PathBuf {
        self.home.join("desktop").join("placed.json")
    }

    /// The files Kition put there. A list that is not Kition's, or is damaged, tells nothing.
    fn ours(&self) -> Result<Ours, PlaceError> {
        let list = self.list();
        match plain(&list) {
            Ok(None) => Ok(Ours::default()),
            Ok(Some(text)) => Ours::read(&text).ok_or(PlaceError::NotOurs { path: list }),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                Err(PlaceError::NotOurs { path: list })
            }
            Err(error) => Err(not_written(&list, &error)),
        }
    }

    fn keep(&self, ours: &Ours) -> Result<(), PlaceError> {
        let (list, text) = (self.list(), ours.text());
        if ours.is_empty() {
            self.gone(&beside(&list))?;
            self.gone(&list)
        } else if plain(&list).ok().flatten().as_deref() == Some(text.as_bytes()) {
            Ok(())
        } else {
            self.write(&list, text.as_bytes())
        }
    }

    /// `path` as the list has it.
    fn name(&self, path: &Path) -> String {
        let parts = path.strip_prefix(&self.home).unwrap_or(path).components();
        let parts: Vec<_> = parts
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        parts.join("/")
    }

    /// Whether Kition may write `path`: nothing is there, or what Kition put there.
    fn free(&self, ours: &Ours, path: &Path) -> Result<(), PlaceError> {
        if ours.has(&self.name(path)) {
            return Ok(());
        }
        match [path.to_path_buf(), beside(path)]
            .into_iter()
            .find(|path| itself(path).is_some())
        {
            Some(path) => Err(PlaceError::NotOurs { path }),
            None => Ok(()),
        }
    }

    /// Lists `path`, which is [`free`](Self::free) and about to be written, and makes its folder.
    fn claim(&self, ours: &mut Ours, path: &Path) -> Result<(), PlaceError> {
        fs::create_dir_all(path.parent().unwrap_or(&self.home))
            .map_err(|error| not_written(path, &error))?;
        ours.add(self.name(path));
        self.keep(ours)
    }

    /// The disk is about to be changed. A test stops Kition here.
    fn change(&self) {
        #[cfg(test)]
        if let Some(stops) = &self.stops {
            let left = stops.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            assert!(left > 0, "stopped");
        }
    }

    /// Runs `work` while no other Kition is at it.
    fn with_lock<T>(
        &self,
        patience: Duration,
        work: impl FnOnce() -> Result<T, PlaceError>,
    ) -> Result<T, PlaceError> {
        // A link leads to a folder that Kition did not make.
        for folder in [self.home.join("desktop"), self.folder()] {
            no_link(&folder)?;
        }
        let path = self.lock();
        let lock = lock_file(&path).map_err(|error| not_written(&path, &error))?;
        let deadline = Instant::now() + patience;
        loop {
            match lock.try_lock() {
                Ok(()) => return work(),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(PAUSE),
                Err(TryLockError::WouldBlock) => return Err(PlaceError::Busy),
                Err(TryLockError::Error(error)) => return Err(not_written(&path, &error)),
            }
        }
    }

    fn put(&self, brought: &Brought, deadline: Instant) -> Result<(), PlaceError> {
        let version = brought.version.as_str();
        let program = self.program(version);
        // The folder's name: `kition` knows its home by it.
        Version::parse(version).map_err(|error| PlaceError::NotWritten {
            path: program.clone(),
            why: format!("{version} is not a version: {error}"),
        })?;
        let mut ours = self.ours()?;
        no_link(&self.folder().join(version))?;
        let told = self.told();
        for path in [&program, &self.entry(), &self.marker(), &told] {
            self.free(&ours, path)?;
        }
        let shipped = shipped(&brought.program)?;
        let same = there(&program)?.as_ref() == Some(&shipped);
        // Only what Kition ships gets the permission to run.
        if same {
            let_run(&program).map_err(|error| not_written(&program, &error))?;
        }
        let ran = ours.ran(&self.name(&program)) == Some(shipped.as_str());
        let mut before = None;
        if !(same && ran && self.starts(brought, &ours)?) {
            self.prove(&mut ours, brought, &shipped, deadline)?;
            before = Some(self.switch(&mut ours, brought, deadline)?);
        }
        // The command first: stopped in between, the new one is told of the kits of the Kition before,
        // which it knows; the old one is never told of kits it may not know.
        if plain(&told).ok().flatten().as_deref() == Some(brought.kits.as_bytes()) {
            return Ok(());
        }
        self.claim(&mut ours, &told)
            .and_then(|()| self.write(&told, brought.kits.as_bytes()))
            .inspect_err(|_| {
                if let Some(before) = &before {
                    self.switch_back(before);
                }
            })
    }

    /// The program of `brought` is there, the same as the one Kition ships (`shipped`), and has stated its
    /// version. Bytes that are neither what Kition ships nor what ran here before are not started.
    fn prove(
        &self,
        ours: &mut Ours,
        brought: &Brought,
        shipped: &str,
        deadline: Instant,
    ) -> Result<(), PlaceError> {
        let (source, version) = (&brought.program, brought.version.as_str());
        let program = self.program(version);
        let name = self.name(&program);
        let there = there(&program)?;
        if let Some(there) = there.as_deref().filter(|there| *there != shipped) {
            // Another build of a version that is there, or a damaged one. An app may be running it: one
            // that worked stays until nothing does. Any other gives its place to one that ran beside it.
            if self.in_use(version) && ours.ran(&name) == Some(there) {
                return Ok(());
            }
            self.copy(source, shipped, &program)?;
            ask(&beside(&program), version, deadline)?;
            self.exchange(&program)?;
        } else {
            if there.is_none() {
                self.claim(ours, &program)?;
                self.copy(source, shipped, &program)?;
                self.exchange(&program)?;
            }
            ask(&program, version, deadline)?;
        }
        ours.has_run(name, shipped);
        self.keep(ours)
    }

    /// Whether everything that starts `brought` is there, the program aside.
    #[cfg(unix)]
    fn starts(&self, brought: &Brought, _ours: &Ours) -> Result<bool, PlaceError> {
        let version = Some(brought.version.as_str());
        Ok(self.current().as_deref() == version && self.marked().as_deref() == version)
    }

    /// Whether everything that starts `brought` is there, the program aside.
    #[cfg(windows)]
    fn starts(&self, brought: &Brought, ours: &Ours) -> Result<bool, PlaceError> {
        let entry = self.entry();
        let shipped = shipped(&brought.program.with_file_name(ENTRY))?;
        Ok(self.marked().as_deref() == Some(brought.version.as_str())
            && there(&entry)?.as_ref() == Some(&shipped)
            && ours.ran(&self.name(&entry)) == Some(shipped.as_str()))
    }

    /// Makes the path that stays start `brought`, in one step: the link. `current` is written before it,
    /// for `kition` knows by it that the path is there.
    #[cfg(unix)]
    fn switch(
        &self,
        ours: &mut Ours,
        brought: &Brought,
        _deadline: Instant,
    ) -> Result<Before, PlaceError> {
        let (entry, marker) = (self.entry(), self.marker());
        self.claim(ours, &marker)?;
        self.claim(ours, &entry)?;
        let before = Before {
            marker: plain(&marker).ok().flatten(),
            link: fs::read_link(&entry).ok(),
        };
        self.write_current(&brought.version)?;
        self.link(&Path::new(&brought.version).join(PROGRAM))
            .inspect_err(|_| self.put_back(&marker, before.marker.as_deref()))?;
        Ok(before)
    }

    /// The path that stays is a link to `program`.
    #[cfg(unix)]
    fn link(&self, program: &Path) -> Result<(), PlaceError> {
        let entry = self.entry();
        let new = beside(&entry);
        self.gone(&new)?;
        self.change();
        std::os::unix::fs::symlink(program, &new).map_err(|error| not_written(&entry, &error))?;
        self.exchange(&entry)
    }

    #[cfg(unix)]
    fn switch_back(&self, before: &Before) {
        let _ = match &before.link {
            Some(program) => self.link(program),
            None => self.gone(&self.entry()),
        };
        self.put_back(&self.marker(), before.marker.as_deref());
    }

    /// Makes the path that stays start `brought`, in one step: `kition-entry` reads `current`. The
    /// program itself is put there once, for apps keep it running. Another one that is there, of
    /// another Kition or a damaged one, is replaced by one that ran beside it; one an app runs cannot
    /// be, and need not be when it ran here before.
    #[cfg(windows)]
    fn switch(
        &self,
        ours: &mut Ours,
        brought: &Brought,
        deadline: Instant,
    ) -> Result<Before, PlaceError> {
        let (entry, marker) = (self.entry(), self.marker());
        let name = self.name(&entry);
        let source = brought.program.with_file_name(ENTRY);
        let shipped = shipped(&source)?;
        let there = there(&entry)?;
        let ran = there.is_some() && ours.ran(&name) == there.as_deref();
        self.claim(ours, &marker)?;
        if there.is_none() {
            self.claim(ours, &entry)?;
            self.copy(&source, &shipped, &entry)?;
            self.exchange(&entry)?;
        }
        let before = Before {
            marker: plain(&marker).ok().flatten(),
        };
        self.write_current(&brought.version)?;
        let version = brought.version.as_str();
        let started = if there.as_deref().is_some_and(|there| there != shipped) {
            let new = beside(&entry);
            let renewed = self
                .copy(&source, &shipped, &entry)
                .and_then(|()| ask(&new, version, deadline))
                .and_then(|()| self.exchange(&entry));
            let _ = fs::remove_file(&new);
            match renewed {
                Err(_) if ran => Ok(false),
                renewed => renewed.map(|()| true),
            }
        } else if ran {
            Ok(false)
        } else {
            ask(&entry, version, deadline).map(|()| true)
        };
        started
            .and_then(|new| {
                if new {
                    ours.has_run(name, &shipped);
                }
                self.keep(ours)
            })
            .inspect_err(|_| self.switch_back(&before))?;
        Ok(before)
    }

    #[cfg(windows)]
    fn switch_back(&self, before: &Before) {
        self.put_back(&self.marker(), before.marker.as_deref());
    }

    /// What makes the path that stays start a program.
    fn starter(&self) -> PathBuf {
        if cfg!(windows) {
            self.marker()
        } else {
            self.entry()
        }
    }

    /// Takes away what the command is told and what makes the path that stays start it: both, or
    /// neither.
    fn put_off(&self, ours: &Ours) -> Result<(), PlaceError> {
        let told = self.told();
        let before = plain(&told).ok().flatten();
        self.take(ours, &told)?;
        self.take(ours, &self.starter())
            .inspect_err(|_| self.put_back(&told, before.as_deref()))
    }

    /// Deletes `path` when Kition put it there.
    fn take(&self, ours: &Ours, path: &Path) -> Result<(), PlaceError> {
        if ours.has(&self.name(path)) {
            self.gone(path)
        } else {
            Ok(())
        }
    }

    /// Deletes the rest of a command that is off, but for what is in use.
    fn sweep(&self, ours: &mut Ours) -> Result<(), PlaceError> {
        let versions = self.clean(ours, None);
        // On macOS and Linux the link went before; on Windows `current` did.
        let other = if cfg!(windows) {
            self.entry()
        } else {
            self.marker()
        };
        // Windows keeps the file of a program that runs, as apps keep the path that stays.
        let other = self.take(ours, &other).or_else(|error| match versions {
            Ok(Left::InUse) if cfg!(windows) => Ok(()),
            _ => Err(error),
        });
        let _ = fs::remove_dir(self.folder());
        versions.and(other).and(self.keep_there(ours))
    }

    /// Keeps the list of what is still there.
    fn keep_there(&self, ours: &mut Ours) -> Result<(), PlaceError> {
        ours.retain(|file| itself(&self.home.join(file)).is_some());
        self.keep(ours)
    }

    /// Whether a running command holds `version`.
    fn in_use(&self, version: &str) -> bool {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.used(version))
            .is_ok_and(|used| matches!(used.try_lock(), Err(TryLockError::WouldBlock)))
    }

    /// The file a running command of `version` holds.
    fn used(&self, version: &str) -> PathBuf {
        self.folder().join(format!("{version}{USED}"))
    }

    /// `path` as it was before: these bytes, or nothing.
    fn put_back(&self, path: &Path, before: Option<&[u8]>) {
        let _ = match before {
            Some(bytes) => self.write(path, bytes),
            None => self.gone(path),
        };
    }

    fn write_current(&self, version: &str) -> Result<(), PlaceError> {
        self.write(&self.marker(), format!("{version}\n").as_bytes())
    }

    /// Writes a file whole or not at all.
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), PlaceError> {
        self.fill(path, |file| file.write_all(bytes))?;
        self.exchange(path)
    }

    /// Copies the program `source` beside `target`, whole or not at all, and only when the copy has the
    /// digest `shipped`. Its bytes only: what a browser noted on the installer (macOS's quarantine) is
    /// not the copy's.
    fn copy(&self, source: &Path, shipped: &str, target: &Path) -> Result<(), PlaceError> {
        let mut original = File::open(source).map_err(|error| not_written(source, &error))?;
        self.fill(target, |file| {
            io::copy(&mut original, file)?;
            file.sync_all()?;
            file.seek(SeekFrom::Start(0))?;
            if digest(&mut *file)? != shipped {
                return Err(io::Error::other("the copy is not the same as the original"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o755))?;
            }
            Ok(())
        })
    }

    /// Makes the next content of `path` beside it, on the same disk: the kits may be on another one.
    fn fill(
        &self,
        path: &Path,
        fill: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<(), PlaceError> {
        let new = beside(path);
        // One that a stopped Kition left.
        self.gone(&new)?;
        self.change();
        let made = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                let mut file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&new)?;
                fill(&mut file)?;
                file.sync_all()
            });
        made.map_err(|error| {
            let _ = fs::remove_file(&new);
            not_written(path, &error)
        })
    }

    /// What was made beside `path` takes its place, in one step.
    fn exchange(&self, path: &Path) -> Result<(), PlaceError> {
        let new = beside(path);
        self.change();
        let mut attempt = 1;
        loop {
            match fs::rename(&new, path) {
                // Windows: a command is reading the file it replaces, or a virus scanner the new one.
                Err(_) if cfg!(windows) && attempt < 10 => {
                    attempt += 1;
                    thread::sleep(PAUSE);
                }
                Err(error) => {
                    let _ = fs::remove_file(&new);
                    return Err(not_written(path, &error));
                }
                Ok(()) => return Ok(()),
            }
        }
    }

    /// Deletes a file, which may not be there.
    fn gone(&self, path: &Path) -> Result<(), PlaceError> {
        self.change();
        match fs::remove_file(path) {
            Err(error) if itself(path).is_some() => Err(not_written(path, &error)),
            _ => Ok(()),
        }
    }

    /// Deletes every version but `keep` that no command runs, and files a stopped Kition left. The
    /// first that could not be deleted is the error; the others are.
    fn clean(&self, ours: &mut Ours, keep: Option<&str>) -> Result<Left, PlaceError> {
        let (mut in_use, mut failed) = (false, None);
        let mut note = |result: Result<Left, PlaceError>| match result {
            Ok(Left::Nothing) => {}
            Ok(Left::InUse) => in_use = true,
            Err(error) => {
                failed.get_or_insert(error);
            }
        };
        for file in ours.files() {
            let new = beside(&self.home.join(file));
            if itself(&new).is_some() {
                note(self.gone(&new).map(|()| Left::Nothing));
            }
        }
        for entry in fs::read_dir(self.folder()).into_iter().flatten().flatten() {
            let name = entry.file_name();
            // A link to a folder is not one Kition made.
            if let Some(version) = name.to_str()
                && Some(version) != keep
                && Version::parse(version).is_ok()
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                note(self.remove_version(ours, version));
            }
        }
        if let Err(error) = self.keep_there(ours) {
            note(Err(error));
        }
        match failed {
            Some(error) => Err(error),
            None if in_use => Ok(Left::InUse),
            None => Ok(Left::Nothing),
        }
    }

    /// Deletes the program of one version, and its folder when a person put nothing else there. A
    /// command that runs holds the version: it stays. The file it is held by stays always: a program that
    /// is about to start has it open, and would hold one that nobody looks at.
    fn remove_version(&self, ours: &Ours, version: &str) -> Result<Left, PlaceError> {
        let (used, program) = (self.used(version), self.program(version));
        let hold = lock_file(&used).map_err(|error| not_written(&used, &error))?;
        match hold.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Left::InUse),
            Err(TryLockError::Error(error)) => return Err(not_written(&used, &error)),
        }
        match itself(&program) {
            None => {}
            Some(file) if file.is_file() && !ours.has(&self.name(&program)) => {
                return Err(PlaceError::NotOurs { path: program });
            }
            // A folder in the program's place is not deleted: it is an error.
            Some(_) => self.gone(&program)?,
        }
        let _ = fs::remove_dir(self.folder().join(version));
        Ok(Left::Nothing)
    }
}

/// What a cleaning left of the versions it was to delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Nothing,
    /// At least one that a command runs.
    InUse,
}

/// Refuses a link in the place of a folder Kition makes: what is done in it would be done elsewhere.
fn no_link(folder: &Path) -> Result<(), PlaceError> {
    if itself(folder).is_some_and(|there| there.file_type().is_symlink()) {
        return Err(PlaceError::NotOurs {
            path: folder.to_path_buf(),
        });
    }
    Ok(())
}

/// Whether the system lets the file `program` be run.
fn may_run(program: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(program)
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o500 == 0o500)
    }
    #[cfg(not(unix))]
    {
        program.is_file()
    }
}

/// Gives `program` back the permission to run, when something took it away.
fn let_run(program: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if !may_run(program) {
        use std::os::unix::fs::PermissionsExt;
        return fs::set_permissions(program, fs::Permissions::from_mode(0o755));
    }
    let _ = program;
    Ok(())
}

fn lock_file(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

fn not_written(path: &Path, error: &io::Error) -> PlaceError {
    PlaceError::NotWritten {
        path: path.to_path_buf(),
        why: error.to_string(),
    }
}

/// The digest of a program this Kition ships.
fn shipped(program: &Path) -> Result<String, PlaceError> {
    File::open(program)
        .and_then(digest)
        .map_err(|error| not_written(program, &error))
}

/// The digest of what is at `path`.
fn there(path: &Path) -> Result<Option<String>, PlaceError> {
    digest_there(path).map_err(|error| not_written(path, &error))
}

/// Starts `program`, which is to state by `deadline` that it is `kition` `version`
/// (`kition --version`: `kition 1.2.3 ...`).
fn ask(program: &Path, version: &str, deadline: Instant) -> Result<(), PlaceError> {
    let refused = |why: String| PlaceError::NotRun {
        program: program.to_path_buf(),
        why,
    };
    let mut command = Command::new(program);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = loop {
        match command.spawn() {
            // Linux: Kition is starting another program at this very moment, and that one still has
            // the copy open.
            Err(error)
                if error.kind() == io::ErrorKind::ExecutableFileBusy
                    && Instant::now() < deadline =>
            {
                thread::sleep(PAUSE);
            }
            started => break started.map_err(|error| refused(error.to_string()))?,
        }
    };
    let said = first_line(child.stdout.take());
    let complaint = first_line(child.stderr.take());
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(PAUSE),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(PlaceError::Silent {
                    program: program.to_path_buf(),
                });
            }
            Err(error) => return Err(refused(error.to_string())),
        }
    };
    // What the program started may still have its output open and say nothing.
    let line = |output: &Receiver<String>| {
        let left = deadline.saturating_duration_since(Instant::now());
        output.recv_timeout(left.max(PAUSE)).unwrap_or_default()
    };
    if !status.success() {
        let complaint = line(&complaint);
        return Err(refused(if complaint.is_empty() {
            status.to_string()
        } else {
            format!("{status}: {complaint}")
        }));
    }
    let said = line(&said);
    let stated = said
        .strip_prefix("kition ")
        .and_then(|rest| rest.split_whitespace().next());
    if stated == Some(version) {
        return Ok(());
    }
    Err(PlaceError::Wrong {
        program: program.to_path_buf(),
        why: format!("it says \"{said}\" and not that it is version {version}"),
    })
}

/// The first line of `output` with something on it, or nothing; the rest is read and dropped, so that a
/// program that says much is not kept waiting.
fn first_line(output: Option<impl Read + Send + 'static>) -> Receiver<String> {
    const LONGEST: u64 = 4096;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let Some(output) = output else { return };
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        while line.trim_ascii().is_empty() {
            line.clear();
            match output.by_ref().take(LONGEST).read_until(b'\n', &mut line) {
                Ok(1..) => {}
                _ => break,
            }
        }
        let _ = send.send(String::from_utf8_lossy(&line).trim().to_owned());
        let _ = io::copy(&mut output, &mut io::sink());
    });
    receive
}

/// The line that connects the app `id`, as a person pastes it into a terminal: a path with only
/// plain characters as it is, any other quoted. On Windows that is cmd or PowerShell. A quoted
/// program starts in the first and is mere text in the second, so PowerShell is asked to start it;
/// what either would replace inside the quotes is named by its number.
pub fn line(entry: &Path, id: &str, windows: bool) -> String {
    let words = format!("agent add {id} --scope user --app {id}");
    let path = entry.to_string_lossy();
    let separators = if windows { ":\\" } else { "/" };
    let plain =
        |one: char| one.is_alphanumeric() || "._-".contains(one) || separators.contains(one);
    if path.chars().all(plain) {
        return format!("{path} {words}");
    }
    if !windows {
        let path = path.replace('\'', r"'\''");
        return format!("'{path}' {words}");
    }
    let mut quoted = String::from("'");
    let mut named = false;
    for one in path.chars() {
        match one {
            // Each ends a text in single quotes, and stands for itself when it is there twice.
            '\'' | '\u{2018}'..='\u{201b}' => quoted.extend([one, one]),
            '$' | '`' | '%' | '\u{201c}'..='\u{201e}' => {
                named = true;
                quoted.push_str(&format!("'+[char]{}+'", u32::from(one)));
            }
            _ => quoted.push(one),
        }
    }
    quoted.push('\'');
    if named {
        quoted = format!("({quoted})");
    }
    format!("powershell -NoProfile -Command \"& {quoted} {words}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_kept_away_by_a_debug_build_the_environment_and_the_person() {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let command = DesktopCommand::in_home(home.path());
        let unset = |_: &str| None;
        let set = |name: &str| (name == NO_COMMAND).then(|| "1".to_owned());
        assert_eq!(command.off_in(true, &unset), Some(Off::Build));
        assert_eq!(command.off_in(false, &unset), None);
        assert_eq!(command.off_in(false, &set), Some(Off::Environment));
        command.turn_off().unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(command.off_in(false, &unset), Some(Off::Person));
        command.turn_on().unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(command.off_in(false, &unset), None);
        #[cfg(debug_assertions)]
        assert!(!command.enabled(&unset));
    }

    #[test]
    fn a_kition_that_never_lets_go_is_not_waited_for_without_end() {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let command = DesktopCommand::in_home(home.path());
        let busy = command.with_lock(PATIENCE, || {
            Ok(command.with_lock(Duration::from_millis(80), || Ok(())))
        });
        assert_eq!(busy, Ok(Err(PlaceError::Busy)));
        let brought = Brought {
            program: home.path().join("nothing"),
            version: "1.0.0".into(),
            kits: String::new(),
        };
        let start = Instant::now();
        let busy = command.with_lock(PATIENCE, || {
            Ok(command.place_within(Duration::from_millis(80), &brought))
        });
        assert_eq!(busy, Ok(Err(PlaceError::Busy)));
        let busy = command.with_lock(PATIENCE, || {
            Ok(command.remove_within(Duration::from_millis(80)))
        });
        assert_eq!(busy, Ok(Err(PlaceError::Busy)));
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(command.with_lock(PATIENCE, || Ok(())), Ok(()));
    }

    fn good<T, E: fmt::Display>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    /// An installed Kition's program, and on Windows its entry: what `cargo test` builds beside this test.
    fn installed(folder: &Path, version: &str) -> Brought {
        let own = good(std::env::current_exe());
        let stand_in = format!("stand_in_kition{}", std::env::consts::EXE_SUFFIX);
        let mut above = own.ancestors();
        let built = above
            .find(|folder| folder.join("examples").join(&stand_in).is_file())
            .unwrap_or_else(|| panic!("{stand_in} is not built"));
        let program = folder.join(version).join(PROGRAM);
        good(fs::create_dir_all(folder.join(version)));
        good(fs::copy(built.join("examples").join(stand_in), &program));
        #[cfg(windows)]
        good(fs::copy(built.join(ENTRY), program.with_file_name(ENTRY)));
        Brought {
            program,
            version: version.into(),
            kits: format!("the kits of {version}"),
        }
    }

    /// The version that the path that stays starts.
    fn starts(command: &DesktopCommand) -> Option<String> {
        let output = loop {
            match Command::new(command.entry()).arg("--version").output() {
                // Linux: another test is starting a program, which still has the copy open.
                Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy => {
                    thread::sleep(PAUSE);
                }
                output => break output.ok()?,
            }
        };
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        said.split_whitespace().nth(1).map(str::to_owned)
    }

    /// Whether Kition was stopped before its change number `changes` in `work`: its process ended there.
    fn stopped(
        command: &DesktopCommand,
        changes: usize,
        work: impl FnOnce(&DesktopCommand),
    ) -> bool {
        let mut command = command.clone();
        command.stops = Some(std::sync::Arc::new(changes.into()));
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&command))).is_err()
    }

    /// The names in `folder`, sorted.
    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Whatever was done when Kition was stopped, the path that stays starts the version before or the new
    /// one, the one before is not told of the kits of the new one, and the next start ends the work.
    #[test]
    fn a_kition_that_is_stopped_anywhere_leaves_a_command_that_works() {
        let folder = good(tempfile::tempdir());
        let (first, second) = (
            installed(folder.path(), "1.0.0"),
            installed(folder.path(), "2.0.0"),
        );
        let mut changes = 0;
        loop {
            let command = DesktopCommand::in_home(folder.path().join(format!("home {changes}")));
            good(command.place(&first));
            let was_stopped = stopped(&command, changes, |command| {
                good(command.place(&second));
            });
            let (runs, told) = (starts(&command), good(fs::read_to_string(command.told())));
            match runs.as_deref() {
                Some("1.0.0") => assert_eq!(told, first.kits, "{changes}"),
                Some("2.0.0") => assert!(told == first.kits || told == second.kits, "{told}"),
                other => panic!("{changes}: {other:?}"),
            }
            good(command.place(&second));
            assert_eq!(starts(&command).as_deref(), Some("2.0.0"), "{changes}");
            assert_eq!(good(fs::read_to_string(command.told())), second.kits);
            assert_eq!(
                names(&command.folder()),
                ["1.0.0.use", "2.0.0", CURRENT, PROGRAM],
                "{changes}"
            );
            assert_eq!(names(&command.folder().join("2.0.0")), [PROGRAM]);
            assert_eq!(names(&command.home.join("kits")), ["host.json"]);
            if !was_stopped {
                break;
            }
            changes += 1;
        }
        assert!(changes > 10, "{changes} changes");
    }

    /// The same while it takes the command away: once it is off, the next start ends the work.
    #[test]
    fn a_kition_that_is_stopped_while_it_takes_the_command_away_ends_it_later() {
        let folder = good(tempfile::tempdir());
        let brought = installed(folder.path(), "1.0.0");
        let mut changes = 0;
        loop {
            let command = DesktopCommand::in_home(folder.path().join(format!("home {changes}")));
            good(command.place(&brought));
            let was_stopped = stopped(&command, changes, |command| good(command.turn_off()));
            if command.turned_off().exists() {
                assert_eq!(command.stay_off(PATIENCE), Ok(true), "{changes}");
            } else {
                assert_eq!(starts(&command).as_deref(), Some("1.0.0"), "{changes}");
                assert_eq!(good(fs::read_to_string(command.told())), brought.kits);
                good(command.turn_off());
            }
            assert!(!command.is_left(), "{changes}");
            assert_eq!(names(&command.folder()), ["1.0.0.use"], "{changes}");
            assert_eq!(
                names(&command.home.join("desktop")),
                [".lock", "bin", "off"]
            );
            assert!(names(&command.home.join("kits")).is_empty(), "{changes}");
            if !was_stopped {
                break;
            }
            changes += 1;
        }
        assert!(changes > 5, "{changes} changes");
    }

    /// Another window turned the command on when this Kition was about to take it away.
    #[test]
    fn a_command_that_is_turned_on_meanwhile_is_not_taken_away() {
        let folder = good(tempfile::tempdir());
        let command = DesktopCommand::in_home(folder.path().join("home"));
        good(command.place(&installed(folder.path(), "1.0.0")));
        assert_eq!(command.stay_off(PATIENCE), Ok(false));
        assert_eq!(starts(&command).as_deref(), Some("1.0.0"));
    }
}
