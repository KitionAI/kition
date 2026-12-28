//! The `kition` command line Kition Desktop brings, put where other AI apps start it.
//!
//! ```text
//! <Kition home>/desktop/.lock              one Kition at a time puts, switches and removes
//! <Kition home>/desktop/off                the person turned the command off
//! <Kition home>/desktop/terminal           whether the person wants it in their terminals (`terminal.rs`)
//! <Kition home>/desktop/placed.json        the files Kition put there, and what it put (`ours.rs`)
//! <Kition home>/desktop/bin/kition         the path that stays: what other apps are given
//! <Kition home>/desktop/bin/current        the version it starts, one line
//! <Kition home>/desktop/bin/<version>/     the program of one version
//! <Kition home>/desktop/bin/<version>.use  held by a running command of that version, never deleted
//! <Kition home>/kits/host.json             the kits of the Kition that put the command there
//! <Kition home>/kept/                      what Kition replaced there that it had not put there
//! ```
//!
//! The path that stays is a symbolic link on macOS and Linux, which alone says what runs, and the
//! small program `kition-entry` on Windows, where a running program cannot be replaced; it reads
//! `current`. The command and `host.json` are one state: both change under the lock, and a Kition that
//! cannot put its own there leaves both as they were. One that is stopped between the two leaves the newer
//! command with the kits of the older Kition, never the other way round, whichever of the two is started
//! later, and the next start puts it right. A file or folder that Kition did not put there, or that a person
//! changed since, stays and is named; only a program with other bytes than Kition's is a damaged one and is
//! put right, and those bytes stay in `kept/`, for they may be a person's own program. Kition works without
//! any of it: a system that refuses the copy or the program is reported ([`PlaceError`]) and never waited
//! for without end.

mod ours;
mod terminal;

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use semver::Version;

pub use terminal::{InTerminal, Shell, Terminal, WINDOWS_KEY};

#[cfg(unix)]
use ours::link_to;
use ours::{Ours, beside, digest, digest_of, itself, open, plain, version_in, what};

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
/// What the file `off` says. It is known by this for Kition's.
const OFF: &[u8] = b"The kition command was turned off in Kition's settings.\n";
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
    /// `path` is in the way and Kition did not put it there, or a person changed it: it stays as it is.
    NotOurs { path: PathBuf },
    /// A person changed the lines that Kition added to their settings file `path`: they stay.
    Edited { path: PathBuf },
    /// The list of what Kition put there is none, so nothing is known to be Kition's. It is in `folder`; when
    /// that and the file `told` are gone, Kition begins again.
    Damaged { folder: PathBuf, told: PathBuf },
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
                    "{} is in the way, and is not what Kition put there",
                    path.display()
                )
            }
            Self::Edited { path } => {
                write!(
                    f,
                    "the lines Kition added to {} were changed since",
                    path.display()
                )
            }
            Self::Damaged { folder, told } => {
                write!(
                    f,
                    "the list of what Kition put there is damaged: delete {} and {}",
                    folder.display(),
                    told.display()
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
    /// This Kition runs from a place it does not stay in ([`is_passing`]): the command would tell of a
    /// Kition that is gone.
    Passing,
}

/// The command in one Kition home.
#[derive(Clone, Debug)]
pub struct DesktopCommand {
    home: PathBuf,
    /// How many more changes on the disk there are before a test stops Kition.
    #[cfg(test)]
    stops: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    /// What somebody writes there right before a file is moved away, in a test.
    #[cfg(test)]
    comes: Option<(PathBuf, &'static str)>,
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
            #[cfg(test)]
            comes: None,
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

    /// The version [`in_place`](Self::in_place) when all that starts it is what ran for Kition. One that the
    /// system has refused since, or that is somebody's own, is not to be given to an app.
    pub fn works(&self) -> Option<String> {
        self.in_place().filter(|_| self.changed().is_none())
    }

    /// What starts the version [`in_place`](Self::in_place) and is not what ran for Kition: the path that
    /// stays, or the program.
    pub fn changed(&self) -> Option<PathBuf> {
        let (entry, program) = (self.entry(), self.program(&self.in_place()?));
        let Ok(ours) = self.listed() else {
            return Some(program);
        };
        let ran = |path: &Path| {
            let there = there(path).ok().flatten();
            there.is_some() && ours.ran(&self.name(path)) == there.as_deref()
        };
        let starts = if cfg!(windows) {
            ran(&entry)
        } else {
            matches!(self.found(&ours, &entry), Ok(Found::Ours))
        };
        if starts {
            (!ran(&program)).then_some(program)
        } else {
            Some(entry)
        }
    }

    /// Why a new try would not put Kition's own back at `path`; `None` when it would, and what is there now and
    /// is not Kition's goes to [`kept`](Self::kept).
    pub fn refuses(&self, path: &Path) -> Option<PlaceError> {
        match self.listed() {
            Ok(ours) => self.free(&ours, path).err(),
            Err(error) => Some(error),
        }
    }

    /// The folder that has what Kition replaced and had not put there.
    pub fn kept(&self) -> PathBuf {
        self.home.join("kept")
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
            self.is_off().then_some(Off::Person)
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
            if self.is_off() {
                return Err(PlaceError::TurnedOff);
            }
            let mut ours = self.put(brought, deadline)?;
            // What cannot go now goes the next time.
            let _ = self.clean(&mut ours, Some(&brought.version));
            let _ = self.end(&mut ours);
            Ok(Placed {
                entry: self.entry(),
                version: brought.version.clone(),
            })
        })
    }

    /// Whether something [`place`](Self::place) put there still works for the person: what makes the
    /// path that stays start a program, or what any `kition` is told of the kits.
    pub fn is_left(&self) -> bool {
        let ours = self.listed().ok();
        let left = |path: &Path| match &ours {
            // Nobody can tell.
            None => itself(path).is_some(),
            Some(ours) => {
                ours.has(&self.name(path))
                    && !matches!(self.found(ours, path), Ok(Found::Nothing | Found::Others))
            }
        };
        left(&self.starter()) || left(&self.told())
    }

    /// The files of the command that Kition put there and that are still there.
    pub fn stays(&self) -> Vec<PathBuf> {
        let ours = self.listed().unwrap_or_default();
        let files = ours.files().into_iter().map(|name| self.home.join(name));
        files.filter(|path| itself(path).is_some()).collect()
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
        self.remove_when(patience, || self.is_off())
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
            let off = self.put_off(&mut ours);
            let gone = off.and_then(|()| self.sweep(&mut ours));
            let listed = self.end(&mut ours);
            gone.and(listed).map(|()| true)
        })
    }

    /// The person wants no command: it is taken away, and stays away until
    /// [`turn_on`](Self::turn_on). One that cannot be taken away stays turned on, as it was. After any
    /// other error it is off, and what the error names is still on the disk ([`remove`](Self::remove)
    /// tries again).
    pub fn turn_off(&self) -> Result<(), PlaceError> {
        self.with_lock(PATIENCE, || {
            let mut ours = self.ours()?;
            let marked = self.mark_off()?;
            let off = self.put_off(&mut ours);
            if marked && off.is_err() {
                let _ = fs::remove_file(self.turned_off());
            }
            let gone = off.and_then(|()| self.sweep(&mut ours));
            let listed = self.end(&mut ours);
            gone.and(listed)
        })
    }

    /// The person wants the command again; [`place`](Self::place) puts it there.
    pub fn turn_on(&self) -> Result<(), PlaceError> {
        let mark = self.turned_off();
        self.with_lock(PATIENCE, || match plain(&mark) {
            Ok(None) => Ok(()),
            // Also one that Kition had only begun to write.
            Ok(Some(text)) if OFF.starts_with(&text) => self.gone(&mark),
            Err(error) if error.kind() != io::ErrorKind::InvalidData => {
                Err(not_written(&mark, &error))
            }
            _ => Err(PlaceError::NotOurs { path: mark }),
        })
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

    fn is_off(&self) -> bool {
        itself(&self.turned_off()).is_some()
    }

    /// Makes the file `off`: `true`, or `false` when something is there already.
    fn mark_off(&self) -> Result<bool, PlaceError> {
        let mark = self.turned_off();
        if self.is_off() {
            return Ok(false);
        }
        self.change();
        let made = OpenOptions::new().write(true).create_new(true).open(&mark);
        let mut file = made.map_err(|error| not_written(&mark, &error))?;
        let written = file.write_all(OFF).and_then(|()| file.sync_all());
        written.map_err(|error| {
            let _ = fs::remove_file(&mark);
            not_written(&mark, &error)
        })?;
        Ok(true)
    }

    fn told(&self) -> PathBuf {
        self.home.join("kits").join("host.json")
    }

    /// The lock is never deleted: a lock file that is deleted locks nobody out.
    fn lock(&self) -> PathBuf {
        self.home.join("desktop").join(".lock")
    }

    fn list(&self) -> PathBuf {
        self.home.join("desktop").join("placed.json")
    }

    /// The files Kition put there, as the list has them.
    fn listed(&self) -> Result<Ours, PlaceError> {
        let list = self.list();
        let damaged = || PlaceError::Damaged {
            folder: self.home.join("desktop"),
            told: self.told(),
        };
        match plain(&list) {
            Ok(None) => Ok(Ours::default()),
            Ok(Some(text)) => Ours::read(&text).ok_or_else(damaged),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(damaged()),
            Err(error) => Err(not_written(&list, &error)),
        }
    }

    /// The files Kition put there, once what a stopped Kition had begun is ended. Under the lock.
    fn ours(&self) -> Result<Ours, PlaceError> {
        let mut ours = self.listed()?;
        self.end(&mut ours)?;
        Ok(ours)
    }

    fn keep(&self, ours: &Ours) -> Result<(), PlaceError> {
        let (list, text) = (self.list(), ours.text());
        // One that a stopped Kition was writing. Anything else there stays.
        let new = beside(&list);
        if let Ok(Some(begun)) = plain(&new)
            && Ours::is_begun(&begun)
        {
            // So little of a list may be a person's as well.
            if !Ours::is_surely_begun(&begun) {
                self.set_aside(&new)?;
            }
            self.gone(&new)?;
        }
        if ours.is_empty() {
            self.gone(&list)
        } else if plain(&list).ok().flatten().as_deref() == Some(text.as_bytes()) {
            Ok(())
        } else {
            self.fill(&list, |file| file.write_all(text.as_bytes()))?;
            self.exchange(&list)
        }
    }

    /// The list has what Kition is about to put at each of `files` before the disk does, and the folder is
    /// made.
    fn begin(&self, ours: &mut Ours, files: &[(&Path, &str)]) -> Result<(), PlaceError> {
        for (path, next) in files {
            let new = beside(path);
            if itself(&new).is_some() {
                return Err(PlaceError::NotOurs { path: new });
            }
            // A file has the folder's place, or a link leads to a disk that is away.
            if path.parent().and_then(itself).is_some() {
                make_folder(path)?;
            }
            let name = self.name(path);
            // Something else was put there a moment ago.
            if ours.next(&name).is_some_and(|before| before != *next) {
                ours.end(&name, there(path)?.as_deref());
            }
            ours.begin(name, next, self.elsewhere(path));
        }
        self.keep(ours)?;
        files.iter().try_for_each(|(path, _)| make_folder(path))
    }

    /// The list has what is there of all that was begun, and nothing half-written stays beside it. A file
    /// whose folder is another one than when Kition put it there is not the one Kition put there.
    fn end(&self, ours: &mut Ours) -> Result<(), PlaceError> {
        for name in ours.files() {
            let path = self.home.join(&name);
            let folder = path.parent().unwrap_or(&self.home);
            // The disk that a link leads to is away, with what Kition put there.
            if itself(folder).is_some() && !folder.exists() {
                continue;
            }
            if self.elsewhere(&path).as_deref() != ours.folder(&name) {
                ours.forget(&name);
            } else if ours.next(&name).is_some() {
                let new = beside(&path);
                // What was moved there to be deleted, when it is not what Kition had looked at.
                if ours.is_deleting(&name) && there(&new)?.as_deref() != ours.next(&name) {
                    self.set_aside(&new)?;
                }
                self.gone(&new)?;
                ours.end(&name, there(&path)?.as_deref());
                // Nothing came of a new version but its folder.
                if !ours.has(&name) && version_in(&name).is_some() {
                    let _ = fs::remove_dir(folder);
                }
            }
        }
        self.keep(ours)
    }

    /// The folder `path` is in, when a link leads to another than that of the Kition home: the kits may be
    /// on another disk.
    fn elsewhere(&self, path: &Path) -> Option<String> {
        let folder = path.parent()?;
        let real = fs::canonicalize(folder).ok()?;
        let home = fs::canonicalize(&self.home).ok()?;
        let own = home.join(folder.strip_prefix(&self.home).ok()?);
        (real != own).then(|| real.to_string_lossy().into_owned())
    }

    /// `path` as the list has it.
    fn name(&self, path: &Path) -> String {
        let parts = path.strip_prefix(&self.home).unwrap_or(path).components();
        let parts: Vec<_> = parts
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        parts.join("/")
    }

    /// What is at `path`, by the list. A file with other contents than Kition put there is somebody's.
    fn found(&self, ours: &Ours, path: &Path) -> Result<Found, PlaceError> {
        let name = self.name(path);
        Ok(match itself(path) {
            None => Found::Nothing,
            Some(there) if there.is_dir() => Found::Folder,
            Some(_) if !ours.has(&name) => Found::Others,
            // One line, which says nothing but a version, whoever set it.
            Some(_) if path == self.marker() && self.marked().is_some() => Found::Ours,
            Some(_) => match there(path)? {
                Some(there) if ours.wrote(&name, &there) => Found::Ours,
                _ => Found::Others,
            },
        })
    }

    /// Whether the file at `path`, which is not what the list says, is a program: a damaged one, or a person's
    /// own, which stays in `kept`. On Windows there is one at the path that stays, too.
    fn is_damaged(&self, path: &Path) -> bool {
        let program = path.ends_with(PROGRAM) && (cfg!(windows) || path != self.entry());
        program && itself(path).is_some_and(|there| there.is_file())
    }

    /// Whether Kition may write `path`: nothing is there, or what Kition put there, and nothing where the
    /// next content is written first. A folder in the place of a listed file is the system's to refuse.
    fn free(&self, ours: &Ours, path: &Path) -> Result<(), PlaceError> {
        let listed = ours.has(&self.name(path));
        let damaged = listed && self.is_damaged(path);
        let taken = !damaged
            && match self.found(ours, path)? {
                Found::Nothing | Found::Ours => false,
                Found::Folder => !listed,
                Found::Others => true,
            };
        let new = beside(path);
        if taken {
            Err(PlaceError::NotOurs {
                path: path.to_path_buf(),
            })
        } else if itself(&new).is_some() {
            Err(PlaceError::NotOurs { path: new })
        } else {
            Ok(())
        }
    }

    /// Copies the file at `path` into `kept`, under its own name and what it has: the same file is there once.
    /// The folder is not in `desktop`, which a person may be told to delete. One without a byte is nobody's
    /// loss.
    fn set_aside(&self, path: &Path) -> Result<(), PlaceError> {
        if itself(path).is_none_or(|there| there.is_file() && there.len() == 0) {
            return Ok(());
        }
        let has = there(path)?.unwrap_or_default();
        // A folder, a link, or a file that is too large to be a damaged program.
        let Some(short) = has.strip_prefix("sha256-").and_then(|has| has.get(..16)) else {
            return Err(PlaceError::NotOurs {
                path: path.to_path_buf(),
            });
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.trim_start_matches(".kition-");
        let folder = self.kept();
        no_link(&folder)?;
        let mut kept = folder.join(format!("{short}-{name}"));
        let mut others = 1;
        loop {
            match there(&kept)? {
                Some(there) if there == has => return Ok(()),
                // A copy that was begun beside it is one that a stopped Kition left.
                None if itself(&beside(&kept)).is_none() => break,
                _ => {
                    others += 1;
                    kept = folder.join(format!("{short}-{others}-{name}"));
                }
            }
        }
        make_folder(&kept)?;
        let mut original = open(path, false).map_err(|error| not_written(path, &error))?;
        self.fill(&kept, |file| {
            io::copy(&mut original, file)?;
            file.seek(SeekFrom::Start(0))?;
            if digest(&mut *file)? != has {
                return Err(io::Error::other("it is being written to"));
            }
            file.set_permissions(original.metadata()?.permissions())
        })?;
        self.arrive(&kept)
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

    /// Puts `brought` there. After an error nothing is begun any more: what a person puts beside a file from then
    /// on is not Kition's.
    fn put(&self, brought: &Brought, deadline: Instant) -> Result<Ours, PlaceError> {
        let version = brought.version.as_str();
        let program = self.program(version);
        // The folder's name: `kition` knows its home by it.
        Version::parse(version).map_err(|error| PlaceError::NotWritten {
            path: program.clone(),
            why: format!("{version} is not a version: {error}"),
        })?;
        let mut ours = self.ours()?;
        match self.put_all(&mut ours, brought, deadline) {
            Ok(()) => Ok(ours),
            Err(error) => {
                let _ = self.end(&mut ours);
                Err(error)
            }
        }
    }

    fn put_all(
        &self,
        ours: &mut Ours,
        brought: &Brought,
        deadline: Instant,
    ) -> Result<(), PlaceError> {
        let version = brought.version.as_str();
        let program = self.program(version);
        no_link(&self.folder().join(version))?;
        let told = self.told();
        for path in [&program, &self.entry(), &self.marker(), &told] {
            self.free(ours, path)?;
        }
        let shipped = shipped(&brought.program)?;
        let same = there(&program)?.as_ref() == Some(&shipped);
        // Only what Kition ships gets the permission to run.
        if same {
            let_run(&program).map_err(|error| not_written(&program, &error))?;
        }
        let ran = ours.ran(&self.name(&program)) == Some(shipped.as_str());
        let mut before = None;
        let kits = plain(&told).ok().flatten();
        let mut is_told = kits.as_deref() == Some(brought.kits.as_bytes());
        if !(same && ran && self.starts(brought, ours)?) {
            self.prove(ours, brought, &shipped, deadline)?;
            // The newer command first when it comes, and last when it goes: stopped in between, it is told
            // of the older Kition's kits, which it knows, and the older one is never told of kits it may not
            // know.
            let goes_back = !is_told && self.is_older(version);
            if goes_back {
                self.write(ours, &told, brought.kits.as_bytes())?;
                is_told = true;
            }
            let switched = self.switch(ours, brought, deadline);
            if switched.is_err() && goes_back {
                self.put_back(ours, &told, kits.as_deref());
            }
            before = Some(switched?);
        }
        if !is_told {
            let written = self.write(ours, &told, brought.kits.as_bytes());
            if let (Err(_), Some(before)) = (&written, &before) {
                self.switch_back(ours, before);
            }
            written?;
        }
        Ok(())
    }

    /// Whether `version` is an older one than the path that stays starts.
    fn is_older(&self, version: &str) -> bool {
        let now = self.current().and_then(|now| Version::parse(&now).ok());
        let next = Version::parse(version).ok();
        matches!((now, next), (Some(now), Some(next)) if next < now)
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
            // Another build of a version that is there, or a damaged one. It gives its place to one that ran
            // beside it, and not while an app runs it: one that worked stays until nothing does.
            let worked = ours.ran(&name) == Some(there);
            let in_use = |error| if worked { Ok(()) } else { Err(error) };
            if let Err(error) = self.alone(version) {
                return in_use(error);
            }
            self.begin(ours, &[(program.as_path(), shipped)])?;
            self.copy(source, shipped, &program)?;
            // The copy holds its version, as every command does: this Kition has let go of it meanwhile.
            ask(&beside(&program), version, deadline)?;
            match self.alone(version) {
                Ok(_alone) => self.take_place(ours, &program)?,
                Err(error) => return in_use(error),
            }
        } else {
            if there.is_none() {
                // What ran is gone.
                ours.forget(&name);
                self.begin(ours, &[(program.as_path(), shipped)])?;
                self.copy(source, shipped, &program)?;
                self.take_place(ours, &program)?;
            }
            if let Err(error) = ask(&program, version, deadline) {
                // It may have run before: from now on no app is given it.
                if !matches!(error, PlaceError::Silent { .. }) && ours.ran(&name).is_some() {
                    ours.has_not_run(&name);
                    self.keep(ours)?;
                }
                return Err(error);
            }
        }
        ours.has_run(&name, shipped);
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
        let marker = self.marker();
        let before = Before {
            marker: plain(&marker).ok().flatten(),
            link: fs::read_link(self.entry()).ok(),
        };
        self.write_current(ours, &brought.version)?;
        self.link(ours, &Path::new(&brought.version).join(PROGRAM))
            .inspect_err(|_| self.put_back(ours, &marker, before.marker.as_deref()))?;
        Ok(before)
    }

    /// The path that stays is a link to `program`.
    #[cfg(unix)]
    fn link(&self, ours: &mut Ours, program: &Path) -> Result<(), PlaceError> {
        let entry = self.entry();
        self.begin(ours, &[(entry.as_path(), link_to(program).as_str())])?;
        let new = beside(&entry);
        self.change();
        std::os::unix::fs::symlink(program, &new)
            .map_err(|error| not_made(&new, &entry, &error))?;
        self.take_place(ours, &entry)
    }

    #[cfg(unix)]
    fn switch_back(&self, ours: &mut Ours, before: &Before) {
        let _ = match &before.link {
            Some(program) => self.link(ours, program),
            None => self.undo(ours, &self.entry()),
        };
        self.put_back(ours, &self.marker(), before.marker.as_deref());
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
        if there.is_none() {
            // What ran is gone.
            ours.forget(&name);
            self.begin(ours, &[(entry.as_path(), shipped.as_str())])?;
            self.copy(&source, &shipped, &entry)?;
            self.take_place(ours, &entry)?;
        }
        let before = Before {
            marker: plain(&marker).ok().flatten(),
        };
        self.write_current(ours, &brought.version)?;
        let version = brought.version.as_str();
        let started = if there.as_deref().is_some_and(|there| there != shipped) {
            let new = beside(&entry);
            let renewed = self
                .begin(ours, &[(entry.as_path(), shipped.as_str())])
                .and_then(|()| self.copy(&source, &shipped, &entry))
                .and_then(|()| {
                    ask(&new, version, deadline).inspect_err(|_| {
                        let _ = fs::remove_file(&new);
                    })
                })
                .and_then(|()| self.take_place(ours, &entry));
            match renewed {
                // The one that ran is still there, and starts the new version as well.
                Err(_) if ran && what(&entry).ok().flatten() == there => Ok(false),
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
                    ours.has_run(&name, &shipped);
                }
                self.keep(ours)
            })
            .inspect_err(|_| self.switch_back(ours, &before))?;
        Ok(before)
    }

    #[cfg(windows)]
    fn switch_back(&self, ours: &mut Ours, before: &Before) {
        self.put_back(ours, &self.marker(), before.marker.as_deref());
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
    fn put_off(&self, ours: &mut Ours) -> Result<(), PlaceError> {
        let told = self.told();
        let before = ours.has(&self.name(&told)).then(|| plain(&told));
        self.take(ours, &told)?;
        let taken = self.take(ours, &self.starter());
        if let (Err(_), Some(Ok(Some(text)))) = (&taken, &before) {
            let _ = self.write(ours, &told, text);
        }
        taken
    }

    /// Deletes `path` when Kition put it there. One that a person changed since stays, and is named.
    fn take(&self, ours: &mut Ours, path: &Path) -> Result<(), PlaceError> {
        let name = self.name(path);
        if !ours.has(&name) {
            return Ok(());
        }
        if self.found(ours, path)? == Found::Others {
            return Err(PlaceError::NotOurs {
                path: path.to_path_buf(),
            });
        }
        self.discard(ours, path)?;
        ours.forget(&name);
        Ok(())
    }

    /// Deletes what Kition put at `path`. It is moved beside its place in one step and looked at once more
    /// there: a file that came since it was looked at last goes back, and is an error.
    fn discard(&self, ours: &mut Ours, path: &Path) -> Result<(), PlaceError> {
        // A folder is not deleted: it is an error.
        if itself(path).is_some_and(|there| there.is_dir()) {
            return self.gone(path);
        }
        let Some(has) = there(path)? else {
            return Ok(());
        };
        let (name, aside) = (self.name(path), beside(path));
        // It may have come after the caller looked. A line in `current` is nobody's own.
        let is_line = path == self.marker() && self.marked().is_some();
        if !ours.wrote(&name, &has) && !is_line {
            return Err(PlaceError::NotOurs {
                path: path.to_path_buf(),
            });
        }
        // The next start deletes what a Kition that is stopped leaves there, when it is what the list has.
        ours.end(&name, Some(&has));
        self.begin(ours, &[(path, has.as_str())])?;
        self.change();
        #[cfg(test)]
        if let Some((path, text)) = &self.comes {
            let _ = fs::write(path, text);
        }
        let gone = match fs::rename(path, &aside) {
            Err(_) if itself(path).is_none() => return Ok(()),
            Err(error) => Err(not_written(path, &error)),
            Ok(()) => match there(&aside) {
                Ok(Some(moved)) if moved == has => self.gone(&aside).map_err(|error| match error {
                    PlaceError::NotWritten { why, .. } => PlaceError::NotWritten {
                        path: path.to_path_buf(),
                        why,
                    },
                    other => other,
                }),
                other => Err(other.err().unwrap_or(PlaceError::NotOurs {
                    path: path.to_path_buf(),
                })),
            },
        };
        if gone.is_err() {
            if itself(&aside).is_some() {
                let _ = move_new(&aside, path);
            }
            // Not where something is by now, and not while Windows holds it: the list still says that it is
            // there, and the next start deletes it, or keeps it when it is not Kition's.
            if itself(&aside).is_none() {
                ours.end(&name, Some(&has));
                let _ = self.keep(ours);
            }
        }
        gone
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
            Ok(Left::InUse) if cfg!(windows) && matches!(error, PlaceError::NotWritten { .. }) => {
                Ok(())
            }
            _ => Err(error),
        });
        versions.and(other)
    }

    /// The file that a running command of `version` holds, held by this Kition alone until it is dropped;
    /// `None` while a command has it. A file that cannot be opened or locked tells nobody that it is free:
    /// that is an error.
    fn hold(&self, version: &str) -> Result<Option<File>, PlaceError> {
        let used = self.used(version);
        if itself(&used).is_some_and(|there| !there.is_file()) {
            return Err(PlaceError::NotOurs { path: used });
        }
        // One that may only be read can be locked as well.
        let file = lock_file(&used)
            .or_else(|error| open(&used, false).map_err(|_| error))
            .map_err(|error| not_written(&used, &error))?;
        let mut attempt = 1;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(file)),
                // A program that Kition is starting at this moment has what Kition itself held a moment ago.
                Err(TryLockError::WouldBlock) if attempt < 5 => {
                    attempt += 1;
                    thread::sleep(PAUSE);
                }
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(error)) => return Err(not_written(&used, &error)),
            }
        }
    }

    /// [`hold`](Self::hold), and an error while a command has it.
    fn alone(&self, version: &str) -> Result<File, PlaceError> {
        self.hold(version)?.ok_or_else(|| PlaceError::NotWritten {
            path: self.program(version),
            why: "an app is using it".into(),
        })
    }

    /// The file a running command of `version` holds.
    fn used(&self, version: &str) -> PathBuf {
        self.folder().join(format!("{version}{USED}"))
    }

    /// `path`, where Kition put something, as it was before: these bytes, or nothing.
    fn put_back(&self, ours: &mut Ours, path: &Path, before: Option<&[u8]>) {
        let _ = match before {
            Some(bytes) => self.write(ours, path, bytes),
            None => self.undo(ours, path),
        };
    }

    /// Deletes what Kition has just put at `path`, where nothing was. What somebody put there since stays, a
    /// version in `current` too.
    fn undo(&self, ours: &mut Ours, path: &Path) -> Result<(), PlaceError> {
        match there(path)? {
            Some(there) if ours.wrote(&self.name(path), &there) => self.discard(ours, path),
            _ => Ok(()),
        }
    }

    fn write_current(&self, ours: &mut Ours, version: &str) -> Result<(), PlaceError> {
        self.write(ours, &self.marker(), format!("{version}\n").as_bytes())
    }

    /// Writes a file of the list whole or not at all.
    fn write(&self, ours: &mut Ours, path: &Path, bytes: &[u8]) -> Result<(), PlaceError> {
        self.begin(ours, &[(path, digest_of(bytes).as_str())])?;
        self.fill(path, |file| file.write_all(bytes))?;
        self.take_place(ours, path)
    }

    /// Copies the program `source` beside `target`, whole or not at all, and only when the copy has the
    /// digest `shipped`. Its bytes only: what a browser noted on the installer (macOS's quarantine) is
    /// not the copy's.
    fn copy(&self, source: &Path, shipped: &str, target: &Path) -> Result<(), PlaceError> {
        let mut original = open(source, true).map_err(|error| not_written(source, &error))?;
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

    /// Makes the next content of `path` beside it, on the same disk: the kits may be on another one. What
    /// is there already is somebody's and stays.
    fn fill(
        &self,
        path: &Path,
        fill: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<(), PlaceError> {
        let new = beside(path);
        self.change();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&new)
            .map_err(|error| not_made(&new, path, &error))?;
        let filled = fill(&mut file).and_then(|()| file.sync_all());
        drop(file);
        filled.map_err(|error| {
            let _ = fs::remove_file(&new);
            not_written(path, &error)
        })
    }

    /// What was made beside `path`, which the list has, takes its place. What is there is looked at once more
    /// right before: since [`free`](Self::free) a program was copied and tried, which takes seconds, and
    /// somebody may have put a file there. It stays, or a copy of it does when it is in a program's place.
    fn take_place(&self, ours: &Ours, path: &Path) -> Result<(), PlaceError> {
        let found = self.found(ours, path).and_then(|found| match found {
            Found::Others if self.is_damaged(path) => self.set_aside(path).map(|()| found),
            Found::Others => Err(PlaceError::NotOurs {
                path: path.to_path_buf(),
            }),
            _ => Ok(found),
        });
        match found {
            Ok(Found::Nothing) => self.arrive(path),
            Ok(_) => self.exchange(path),
            Err(error) => {
                let _ = fs::remove_file(beside(path));
                Err(error)
            }
        }
    }

    /// What was made beside `path` moves there, where nothing was. Whatever is there by now stays, and is an
    /// error.
    fn arrive(&self, path: &Path) -> Result<(), PlaceError> {
        let new = beside(path);
        self.change();
        move_new(&new, path).map_err(|error| {
            let _ = fs::remove_file(&new);
            if error.kind() == io::ErrorKind::AlreadyExists {
                return PlaceError::NotOurs {
                    path: path.to_path_buf(),
                };
            }
            not_written(path, &error)
        })
    }

    /// What was made beside `path` takes the place of what is there, in one step.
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

    /// Deletes every version but `keep` that no command runs. The first that could not be deleted is the
    /// error; the others are.
    fn clean(&self, ours: &mut Ours, keep: Option<&str>) -> Result<Left, PlaceError> {
        let mut versions = ours.versions();
        for entry in fs::read_dir(self.folder()).into_iter().flatten().flatten() {
            // A link to a folder is not one Kition made.
            if let Ok(version) = entry.file_name().into_string()
                && Version::parse(&version).is_ok()
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                versions.insert(version);
            }
        }
        let (mut in_use, mut failed) = (false, None);
        for version in versions {
            if Some(version.as_str()) == keep {
                continue;
            }
            match self.remove_version(ours, &version) {
                Ok(Left::Nothing) => {}
                Ok(Left::InUse) => in_use = true,
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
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
    fn remove_version(&self, ours: &mut Ours, version: &str) -> Result<Left, PlaceError> {
        let program = self.program(version);
        let name = self.name(&program);
        match itself(&program) {
            None => {}
            Some(there) if !there.is_dir() && !ours.has(&name) => {
                return Err(PlaceError::NotOurs { path: program });
            }
            Some(_) => {
                let Some(_alone) = self.hold(version)? else {
                    return Ok(Left::InUse);
                };
                if self.found(ours, &program)? == Found::Others {
                    return Err(PlaceError::NotOurs { path: program });
                }
                // A folder in the program's place is not deleted: it is an error.
                self.discard(ours, &program)?;
            }
        }
        // An empty folder that no kition was in is not Kition's.
        let folder = self.folder().join(version);
        let own = ours.has(&name) || itself(&self.used(version)).is_some();
        if own && itself(&folder).is_some_and(|there| there.is_dir()) {
            let _ = fs::remove_dir(folder);
        }
        ours.forget(&name);
        Ok(Left::Nothing)
    }
}

/// What is at a path where Kition puts a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    /// A folder, whoever made it: no file of Kition's, and nothing that Kition deletes.
    Folder,
    /// What Kition put there.
    Ours,
    Others,
}

/// What a cleaning left of the versions it was to delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Nothing,
    /// At least one that a command runs.
    InUse,
}

/// Moves `from` to `to` in one step, and only when nothing is there: else [`io::ErrorKind::AlreadyExists`]. A
/// disk that can neither do that nor give a file a second name takes no command.
#[cfg(unix)]
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        let moved = renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE);
        // NFS on Linux, for one, does not know it.
        let unknown = [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP];
        if !moved.is_err_and(|error| unknown.contains(&error)) {
            return Ok(moved?);
        }
    }
    link_new(from, to)
}

/// [`move_new`] by a second name, which the system gives only where nothing is. The file is there from then
/// on: a first name that cannot be taken away now goes the next time ([`DesktopCommand::end`]).
#[cfg(unix)]
fn link_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    let _ = fs::remove_file(from);
    Ok(())
}

/// The same on Windows, where a virus scanner may be reading the new file.
#[cfg(windows)]
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    use windows::core::HSTRING;
    let (old, new) = (
        HSTRING::from(from.as_os_str()),
        HSTRING::from(to.as_os_str()),
    );
    let mut attempt = 1;
    loop {
        // SAFETY: both are strings that end with a zero and live until the call is done.
        match unsafe { MoveFileExW(&old, &new, MOVEFILE_WRITE_THROUGH) } {
            Ok(()) => return Ok(()),
            Err(_) if itself(to).is_some() => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(_) if attempt < 10 => {
                attempt += 1;
                thread::sleep(PAUSE);
            }
            Err(error) => return Err(io::Error::other(error.message())),
        }
    }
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

/// Makes the folder that `path` is in.
fn make_folder(path: &Path) -> Result<(), PlaceError> {
    path.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .map_err(|error| not_written(path, &error))
}

/// Whether the app `app` runs from a place it does not stay in. macOS starts an app that was opened from a
/// disk image or among the downloads from there, or from a folder it makes for that one start; an installed
/// app is on a disk that can be written.
pub fn is_passing(app: &Path) -> bool {
    #[cfg(unix)]
    let read_only = |path: &Path| {
        use rustix::fs::StatVfsMountFlags;
        rustix::fs::statvfs(path).is_ok_and(|disk| disk.f_flag.contains(StatVfsMountFlags::RDONLY))
    };
    #[cfg(not(unix))]
    let read_only = |_: &Path| false;
    cfg!(target_os = "macos") && is_passing_on(app, read_only)
}

fn is_passing_on(app: &Path, read_only: impl Fn(&Path) -> bool) -> bool {
    app.iter().any(|part| part == "AppTranslocation")
        || (app.starts_with("/Volumes") && read_only(app))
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

/// `new`, the next content of `path`, could not be made. One that is there is not this Kition's.
fn not_made(new: &Path, path: &Path, error: &io::Error) -> PlaceError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        return PlaceError::NotOurs {
            path: new.to_path_buf(),
        };
    }
    not_written(path, error)
}

fn not_written(path: &Path, error: &io::Error) -> PlaceError {
    PlaceError::NotWritten {
        path: path.to_path_buf(),
        why: error.to_string(),
    }
}

/// The digest of a program this Kition ships.
fn shipped(program: &Path) -> Result<String, PlaceError> {
    open(program, true)
        .and_then(digest)
        .map_err(|error| not_written(program, &error))
}

/// What is at `path`, as the list names it.
fn there(path: &Path) -> Result<Option<String>, PlaceError> {
    what(path).map_err(|error| not_written(path, &error))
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

    /// A command that tells of a Kition on a disk image would lead to nothing once the image is ejected.
    #[test]
    fn an_app_that_runs_where_it_does_not_stay_is_told_from_an_installed_one() {
        let passing = |app: &str, read_only: bool| is_passing_on(Path::new(app), |_| read_only);
        let app = "Kition.app/Contents/MacOS/Kition";
        assert!(passing(&format!("/Volumes/Kition 1/{app}"), true));
        assert!(passing(
            &format!("/private/var/folders/x/T/AppTranslocation/1-2/d/{app}"),
            true
        ));
        assert!(!passing(&format!("/Volumes/An external disk/{app}"), false));
        assert!(!passing(&format!("/Applications/{app}"), true));
        let own = good(std::env::current_exe());
        assert!(!is_passing(&own), "{}", own.display());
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
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&command)));
        let Err(why) = done else { return false };
        // Any other panic is a mistake.
        if why.downcast_ref::<&str>() != Some(&"stopped") {
            std::panic::resume_unwind(why);
        }
        true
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

    /// The same when an older Kition is started after a newer one: the older command is told of its own kits
    /// alone.
    #[test]
    fn a_kition_that_is_stopped_while_it_goes_back_tells_the_older_command_nothing_new() {
        let folder = good(tempfile::tempdir());
        let (first, second) = (
            installed(folder.path(), "1.0.0"),
            installed(folder.path(), "2.0.0"),
        );
        let mut changes = 0;
        loop {
            let command = DesktopCommand::in_home(folder.path().join(format!("home {changes}")));
            good(command.place(&second));
            let was_stopped = stopped(&command, changes, |command| {
                good(command.place(&first));
            });
            let (runs, told) = (starts(&command), good(fs::read_to_string(command.told())));
            match runs.as_deref() {
                Some("1.0.0") => assert_eq!(told, first.kits, "{changes}"),
                Some("2.0.0") => assert!(told == first.kits || told == second.kits, "{told}"),
                other => panic!("{changes}: {other:?}"),
            }
            good(command.place(&first));
            assert_eq!(starts(&command).as_deref(), Some("1.0.0"), "{changes}");
            assert_eq!(good(fs::read_to_string(command.told())), first.kits);
            if !was_stopped {
                break;
            }
            changes += 1;
        }
        assert!(changes > 10, "{changes} changes");
    }

    /// The same when the program there is a person's own: it is in its place or in `kept` whenever Kition is
    /// stopped, and in `kept` once in the end.
    #[test]
    fn a_kition_that_is_stopped_while_it_keeps_a_program_loses_nothing() {
        let folder = good(tempfile::tempdir());
        let brought = installed(folder.path(), "1.0.0");
        let mine = b"a person's own program".as_slice();
        let mut changes = 0;
        loop {
            let command = DesktopCommand::in_home(folder.path().join(format!("home {changes}")));
            good(command.place(&brought));
            let program = command.program("1.0.0");
            good(fs::write(&program, mine));
            let was_stopped = stopped(&command, changes, |command| {
                good(command.place(&brought));
            });
            let kept = command.home.join("kept");
            let is_kept = || {
                let copies = names(&kept)
                    .into_iter()
                    .filter(|name| !name.starts_with('.'));
                copies
                    .filter(|name| good(fs::read(kept.join(name))) == mine)
                    .count()
            };
            assert!(
                good(fs::read(&program)) == mine || is_kept() == 1,
                "{changes}"
            );
            good(command.place(&brought));
            assert_eq!(starts(&command).as_deref(), Some("1.0.0"), "{changes}");
            assert_eq!(is_kept(), 1, "{changes}");
            if !was_stopped {
                break;
            }
            changes += 1;
        }
        assert!(changes > 4, "{changes} changes");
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

    /// What came to a place while Kition was making the file for it stays, and nothing is left beside it.
    #[test]
    fn a_file_that_came_meanwhile_is_not_replaced() {
        let folder = good(tempfile::tempdir());
        let command = DesktopCommand::in_home(folder.path());
        let place = folder.path().join("file");
        good(command.fill(&place, |file| file.write_all(b"Kition's")));
        good(fs::write(&place, "a person's"));
        let refused = command.arrive(&place);
        assert!(
            matches!(&refused, Err(PlaceError::NotOurs { path }) if *path == place),
            "{refused:?}"
        );
        assert_eq!(good(fs::read_to_string(&place)), "a person's");
        assert_eq!(names(folder.path()), ["file"]);

        good(fs::remove_file(&place));
        good(command.fill(&place, |file| file.write_all(b"Kition's")));
        good(command.arrive(&place));
        assert_eq!(good(fs::read_to_string(&place)), "Kition's");
        assert_eq!(names(folder.path()), ["file"]);
    }

    /// The same on a disk that does not know how to move a file only to where nothing is.
    #[cfg(unix)]
    #[test]
    fn a_second_name_is_given_only_where_nothing_is() {
        let folder = good(tempfile::tempdir());
        let (new, place) = (folder.path().join("new"), folder.path().join("place"));
        good(fs::write(&new, "Kition's"));
        good(link_new(&new, &place));
        assert_eq!(names(folder.path()), ["place"]);
        good(fs::write(&new, "Kition's next"));
        let refused = link_new(&new, &place).map_err(|error| error.kind());
        assert_eq!(refused, Err(io::ErrorKind::AlreadyExists));
        assert_eq!(good(fs::read_to_string(&place)), "Kition's");
    }

    /// Going back to where nothing was takes away what Kition put there, and nothing that a person did since.
    #[test]
    fn what_a_person_puts_there_before_it_is_undone_stays() {
        let folder = good(tempfile::tempdir());
        let command = DesktopCommand::in_home(folder.path());
        for (path, persons) in [
            (command.told(), "a person's"),
            (command.marker(), "9.9.9\n"),
        ] {
            for persons in [None, Some(persons)] {
                good(command.with_lock(PATIENCE, || {
                    let mut ours = command.ours()?;
                    command.write(&mut ours, &path, b"1.0.0\n")?;
                    if let Some(persons) = persons {
                        good(fs::write(&path, persons));
                    }
                    command.put_back(&mut ours, &path, None);
                    Ok(())
                }));
                assert_eq!(fs::read_to_string(&path).ok().as_deref(), persons);
            }
        }
    }

    /// What came after Kition had looked for the last time is not deleted.
    #[test]
    fn a_file_that_came_before_it_is_deleted_goes_back() {
        let folder = good(tempfile::tempdir());
        let command = DesktopCommand::in_home(folder.path());
        let path = command.told();
        good(command.with_lock(PATIENCE, || {
            let mut ours = command.ours()?;
            command.write(&mut ours, &path, b"Kition's")?;
            command.end(&mut ours)?;
            let mut racing = command.clone();
            racing.comes = Some((path.clone(), "a person's"));
            for _ in 0..2 {
                // Right before it is moved away, and then before it is looked at.
                let refused = racing.discard(&mut ours, &path);
                assert_eq!(refused, Err(PlaceError::NotOurs { path: path.clone() }));
            }
            command.end(&mut ours)
        }));
        assert_eq!(good(fs::read_to_string(&path)), "a person's");
        assert_eq!(names(&command.home.join("kits")), ["host.json"]);
        assert!(command.stays().contains(&path));
    }

    /// The same when Kition was stopped right after it had moved that file: it is in `kept`.
    #[test]
    fn a_file_that_a_stopped_kition_had_moved_away_is_kept() {
        let folder = good(tempfile::tempdir());
        let command = DesktopCommand::in_home(folder.path());
        let path = command.told();
        good(command.with_lock(PATIENCE, || {
            let mut ours = command.ours()?;
            command.write(&mut ours, &path, b"Kition's")?;
            command.end(&mut ours)?;
            let has = there(&path)?.unwrap_or_default();
            command.begin(&mut ours, &[(path.as_path(), has.as_str())])
        }));
        good(fs::write(&path, "a person's"));
        good(fs::rename(&path, beside(&path)));
        good(command.with_lock(PATIENCE, || command.ours().map(drop)));
        assert!(!beside(&path).exists());
        let kept = names(&command.kept());
        assert_eq!(kept.len(), 1, "{kept:?}");
        let kept = command.kept().join(&kept[0]);
        assert_eq!(good(fs::read_to_string(kept)), "a person's");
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
