//! The `kition` command line Kition Desktop brings, put where other AI apps start it.
//!
//! ```text
//! <Kition home>/desktop/.lock              one Kition at a time puts, switches and removes
//! <Kition home>/desktop/off                the person turned the command off
//! <Kition home>/desktop/bin/kition         the path that stays: what other apps are given
//! <Kition home>/desktop/bin/current        the version it starts, one line
//! <Kition home>/desktop/bin/<version>/     the program of one version
//! <Kition home>/desktop/bin/<version>.use  held by a running command of that version
//! <Kition home>/kits/host.json             the kits of the Kition that put the command there
//! ```
//!
//! The path that stays is a symbolic link on macOS and Linux, which alone says what runs, and the
//! small program `kition-entry` on Windows, where a running program cannot be replaced; it reads
//! `current`. The command and `host.json` are one state: both change under the lock, and a Kition that
//! cannot put its own there leaves both as they were. Kition works without any of it: a system that
//! refuses the copy or the program is reported ([`PlaceError`]) and never waited for without end.

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use semver::Version;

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
/// Files being written. One left behind by a Kition that was stopped goes at the next cleaning.
const TEMPORARY: &str = ".kition-";
/// Another build of a version that is there already, asked for its version before it takes the place.
const TRIAL: &str = if cfg!(windows) {
    ".kition-trial.exe"
} else {
    ".kition-trial"
};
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
}

impl DesktopCommand {
    pub fn in_home(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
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
        let line = fs::read_to_string(self.folder().join(CURRENT)).ok()?;
        let version = line.trim();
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
    /// original and asked for its version, and only then is the command told this Kition's kits and
    /// does the path that stays start it. Nothing is written or started when all of it is there
    /// already.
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
            let _ = self.clean(Some(&brought.version));
            Ok(Placed {
                entry: self.entry(),
                version: brought.version.clone(),
            })
        })
    }

    /// Whether something [`place`](Self::place) put there still works for the person: what makes the
    /// path that stays start a program, or what any `kition` is told of the kits.
    pub fn is_left(&self) -> bool {
        [self.starter(), self.told()]
            .iter()
            .any(|path| fs::symlink_metadata(path).is_ok())
    }

    /// Takes away what [`place`](Self::place) put there, or says why it did not. A version in use stays
    /// until the next time, and on Windows the path that stays with it, which then starts nothing.
    pub fn remove(&self) -> Result<(), PlaceError> {
        // Whoever puts something there has made the lock first.
        if !self.lock().exists() && !self.folder().exists() && !self.told().exists() {
            return Ok(());
        }
        self.with_lock(PATIENCE, || self.put_off().and_then(|()| self.sweep()))
    }

    /// The person wants no command: it is taken away, and stays away until
    /// [`turn_on`](Self::turn_on). One that cannot be taken away stays turned on, as it was. After any
    /// other error it is off, and what the error names is still on the disk ([`remove`](Self::remove)
    /// tries again).
    pub fn turn_off(&self) -> Result<(), PlaceError> {
        let mark = self.turned_off();
        self.with_lock(PATIENCE, || {
            self.write(
                &mark,
                b"The kition command was turned off in Kition's settings.\n",
            )?;
            self.put_off().inspect_err(|_| {
                let _ = fs::remove_file(&mark);
            })?;
            self.sweep()
        })
    }

    /// The person wants the command again; [`place`](Self::place) puts it there.
    pub fn turn_on(&self) -> Result<(), PlaceError> {
        self.with_lock(PATIENCE, || gone(&self.turned_off()))
    }

    fn folder(&self) -> PathBuf {
        self.home.join("desktop").join("bin")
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

    /// Runs `work` while no other Kition is at it.
    fn with_lock<T>(
        &self,
        patience: Duration,
        work: impl FnOnce() -> Result<T, PlaceError>,
    ) -> Result<T, PlaceError> {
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
        let source = &brought.program;
        if program.is_file() {
            let_run(&program).map_err(|error| not_written(&program, &error))?;
        }
        let same = same_bytes(source, &program)?;
        let there = same && self.starts(brought)?;
        if !there {
            self.prove(source, version, same, deadline)?;
        }
        let told = self.told();
        let before = fs::read(&told).ok();
        if before.as_deref() != Some(brought.kits.as_bytes()) {
            self.write(&told, brought.kits.as_bytes())?;
        }
        if there {
            return Ok(());
        }
        // The command that stays keeps the kits it was told.
        self.switch(brought, deadline)
            .inspect_err(|_| self.put_back(&told, before.as_deref()))
    }

    /// The program of `version` is there and has stated its version. `same`: the bytes of `source`
    /// are there already.
    fn prove(
        &self,
        source: &Path,
        version: &str,
        same: bool,
        deadline: Instant,
    ) -> Result<(), PlaceError> {
        let program = self.program(version);
        if same || !program.is_file() {
            if !same {
                self.copy(source, &program)?;
            }
            return ask(&program, version, deadline);
        }
        // Another build of a version that is there, or a damaged one. An app may be running it: one
        // that works stays until nothing does. Any other is replaced by bytes that ran beside it.
        if self.in_use(version) && ask(&program, version, deadline).is_ok() {
            return Ok(());
        }
        let trial = program.with_file_name(TRIAL);
        self.copy(source, &trial)?;
        ask(&trial, version, deadline)?;
        self.copy(source, &program)
    }

    /// Whether everything that starts `brought` is there, the program aside.
    #[cfg(unix)]
    fn starts(&self, brought: &Brought) -> Result<bool, PlaceError> {
        let version = Some(brought.version.as_str());
        Ok(self.current().as_deref() == version && self.marked().as_deref() == version)
    }

    /// Whether everything that starts `brought` is there, the program aside.
    #[cfg(windows)]
    fn starts(&self, brought: &Brought) -> Result<bool, PlaceError> {
        Ok(self.marked().as_deref() == Some(brought.version.as_str())
            && same_bytes(&brought.program.with_file_name(ENTRY), &self.entry())?)
    }

    /// Makes the path that stays start `brought`, in one step: the link. `current` is written before it,
    /// for `kition` knows by it that the path is there.
    #[cfg(unix)]
    fn switch(&self, brought: &Brought, _deadline: Instant) -> Result<(), PlaceError> {
        let (entry, version) = (self.entry(), brought.version.as_str());
        let marker = self.folder().join(CURRENT);
        let before = fs::read(&marker).ok();
        self.write_current(version)?;
        let link = self.folder().join(format!("{TEMPORARY}entry"));
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(Path::new(version).join(PROGRAM), &link)
            .and_then(|()| fs::rename(&link, &entry))
            .map_err(|error| {
                self.put_back(&marker, before.as_deref());
                not_written(&entry, &error)
            })
    }

    /// Makes the path that stays start `brought`, in one step: `kition-entry` reads `current`. The
    /// program itself is put there once, for apps keep it running. Another one that is there, of
    /// another Kition or a damaged one, is replaced by one that ran beside it; one an app runs cannot
    /// be, and need not be while it works.
    #[cfg(windows)]
    fn switch(&self, brought: &Brought, deadline: Instant) -> Result<(), PlaceError> {
        let (entry, version) = (self.entry(), brought.version.as_str());
        let shipped = brought.program.with_file_name(ENTRY);
        let there = entry.is_file();
        let same = same_bytes(&shipped, &entry)?;
        let proven = same && self.marked().is_some();
        if !there {
            self.copy(&shipped, &entry)?;
        }
        let marker = self.folder().join(CURRENT);
        let before = fs::read(&marker).ok();
        self.write_current(version)?;
        if proven {
            return Ok(());
        }
        let started = if there && !same {
            let trial = self.folder().join(TRIAL);
            let renewed = self
                .copy(&shipped, &trial)
                .and_then(|()| ask(&trial, version, deadline))
                .and_then(|()| self.copy(&shipped, &entry));
            let _ = fs::remove_file(&trial);
            renewed.or_else(|refused| ask(&entry, version, deadline).map_err(|_| refused))
        } else {
            ask(&entry, version, deadline)
        };
        started.inspect_err(|_| self.put_back(&marker, before.as_deref()))
    }

    /// What makes the path that stays start a program.
    fn starter(&self) -> PathBuf {
        if cfg!(windows) {
            self.folder().join(CURRENT)
        } else {
            self.entry()
        }
    }

    /// Takes away what the command is told and what makes the path that stays start it: both, or
    /// neither.
    fn put_off(&self) -> Result<(), PlaceError> {
        let told = self.told();
        let before = fs::read(&told).ok();
        gone(&told)?;
        gone(&self.starter()).inspect_err(|_| self.put_back(&told, before.as_deref()))
    }

    /// Deletes the rest of a command that is off, but for what is in use.
    fn sweep(&self) -> Result<(), PlaceError> {
        let versions = self.clean(None);
        // On macOS and Linux the link went before; on Windows `current` did.
        let other = if cfg!(windows) {
            self.entry()
        } else {
            self.folder().join(CURRENT)
        };
        // Windows keeps the file of a program that runs, as apps keep the path that stays.
        let other = gone(&other).or_else(|error| match versions {
            Ok(Left::InUse) if cfg!(windows) => Ok(()),
            _ => Err(error),
        });
        let _ = fs::remove_dir(self.folder());
        versions.and(other)
    }

    /// Whether a running command holds `version`.
    fn in_use(&self, version: &str) -> bool {
        File::open(self.used(version))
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
            None => gone(path),
        };
    }

    fn write_current(&self, version: &str) -> Result<(), PlaceError> {
        self.write(
            &self.folder().join(CURRENT),
            format!("{version}\n").as_bytes(),
        )
    }

    /// Writes a file whole or not at all.
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), PlaceError> {
        self.whole(path, |file| file.write_all(bytes))
            .map_err(|error| not_written(path, &error))
    }

    /// Copies a program whole or not at all, and only when the copy is the same. Its bytes only: what
    /// a browser noted on the installer (macOS's quarantine) is not the copy's.
    fn copy(&self, source: &Path, target: &Path) -> Result<(), PlaceError> {
        let open = || File::open(source).map_err(|error| not_written(source, &error));
        let (mut original, again) = (open()?, open()?);
        self.whole(target, |file| {
            io::copy(&mut original, file)?;
            file.sync_all()?;
            file.seek(SeekFrom::Start(0))?;
            if !equal(again, file.try_clone()?)? {
                return Err(io::Error::other("the copy is not the same as the original"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o755))?;
            }
            Ok(())
        })
        .map_err(|error| not_written(target, &error))
    }

    fn whole(&self, path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        let parent = path.parent().unwrap_or(&self.home);
        fs::create_dir_all(parent)?;
        // The new file is made where it can be renamed from: the kits may be on another disk.
        let beside = if path == self.told() {
            parent.to_path_buf()
        } else {
            self.folder()
        };
        fs::create_dir_all(&beside)?;
        let mut file = tempfile::Builder::new()
            .prefix(TEMPORARY)
            .tempfile_in(&beside)?;
        fill(file.as_file_mut())?;
        file.as_file().sync_all()?;
        let mut attempt = 1;
        loop {
            match file.persist(path) {
                // Windows: a command is reading the file it replaces, or a virus scanner the new one.
                Err(refused) if cfg!(windows) && attempt < 10 => {
                    attempt += 1;
                    file = refused.file;
                    thread::sleep(PAUSE);
                }
                result => return result.map(drop).map_err(|refused| refused.error),
            }
        }
    }

    /// Deletes every version but `keep` that no command runs, and files a stopped Kition left. The
    /// first that could not be deleted is the error; the others are.
    fn clean(&self, keep: Option<&str>) -> Result<Left, PlaceError> {
        let (mut in_use, mut failed) = (false, None);
        let mut note = |result: Result<Left, PlaceError>| match result {
            Ok(Left::Nothing) => {}
            Ok(Left::InUse) => in_use = true,
            Err(error) => {
                failed.get_or_insert(error);
            }
        };
        for path in half_written(&self.home.join("kits")) {
            note(gone(&path).map(|()| Left::Nothing));
        }
        for path in half_written(&self.folder()) {
            note(gone(&path).map(|()| Left::Nothing));
        }
        for entry in fs::read_dir(self.folder()).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let is_version = |name: &str| Version::parse(name).is_ok();
            // A link to a folder is not one Kition made.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && is_version(name) {
                if Some(name) == keep {
                    for path in half_written(&entry.path()) {
                        note(gone(&path).map(|()| Left::Nothing));
                    }
                } else {
                    note(self.remove_version(name));
                }
            } else if let Some(version) = name.strip_suffix(USED)
                && is_version(version)
                && !self.folder().join(version).exists()
            {
                // Its version went, and Kition was stopped before this file did.
                note(self.remove_version(version));
            }
        }
        match failed {
            Some(error) => Err(error),
            None if in_use => Ok(Left::InUse),
            None => Ok(Left::Nothing),
        }
    }

    /// Deletes the program of one version, and its folder when a person put nothing else there. A
    /// command that runs holds the version: it stays.
    fn remove_version(&self, version: &str) -> Result<Left, PlaceError> {
        let used = self.used(version);
        let hold = lock_file(&used).map_err(|error| not_written(&used, &error))?;
        match hold.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Left::InUse),
            Err(TryLockError::Error(error)) => return Err(not_written(&used, &error)),
        }
        let folder = self.folder().join(version);
        for path in half_written(&folder) {
            gone(&path)?;
        }
        gone(&self.program(version))?;
        let _ = fs::remove_dir(&folder);
        gone(&used)?;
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

/// The files in `folder` that a stopped Kition was writing.
fn half_written(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(TEMPORARY))
        .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Deletes a file, which may not be there.
fn gone(path: &Path) -> Result<(), PlaceError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(not_written(path, &error)),
        _ => Ok(()),
    }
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

/// Whether `copy` is there and holds the same bytes as `source`.
fn same_bytes(source: &Path, copy: &Path) -> Result<bool, PlaceError> {
    let original = File::open(source).map_err(|error| not_written(source, &error))?;
    let copied = match File::open(copy) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        opened => opened.map_err(|error| not_written(copy, &error))?,
    };
    equal(original, copied).map_err(|error| not_written(copy, &error))
}

fn equal(left: File, right: File) -> io::Result<bool> {
    if left.metadata()?.len() != right.metadata()?.len() {
        return Ok(false);
    }
    let mut left = BufReader::with_capacity(1 << 16, left);
    let mut right = BufReader::with_capacity(1 << 16, right);
    loop {
        let (one, other) = (left.fill_buf()?, right.fill_buf()?);
        let length = one.len().min(other.len());
        if length == 0 {
            return Ok(one.len() == other.len());
        }
        if one[..length] != other[..length] {
            return Ok(false);
        }
        left.consume(length);
        right.consume(length);
    }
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
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(command.with_lock(PATIENCE, || Ok(())), Ok(()));
    }
}
