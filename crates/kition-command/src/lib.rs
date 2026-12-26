//! The `kition` command line Kition Desktop brings, put where other AI apps start it.
//!
//! ```text
//! <Kition home>/desktop/.lock              one Kition at a time puts, switches and removes
//! <Kition home>/desktop/off                the person turned the command off
//! <Kition home>/desktop/bin/kition         the path that stays: what other apps are given
//! <Kition home>/desktop/bin/current        the version it starts, one line
//! <Kition home>/desktop/bin/<version>/     the program of one version
//! <Kition home>/desktop/bin/<version>.use  held by a running command of that version
//! ```
//!
//! The path that stays is a symbolic link on macOS and Linux and the small program `kition-entry` on
//! Windows, where a running program cannot be replaced. Kition works without any of it: a system
//! that refuses the copy or the program is reported ([`PlaceError`]) and never waited for.

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use semver::Version;

const PROGRAM: &str = if cfg!(windows) {
    "kition.exe"
} else {
    "kition"
};
const CURRENT: &str = "current";
/// Files being written. One left behind by a Kition that was stopped goes at the next cleaning.
const TEMPORARY: &str = ".kition-";
/// How long another Kition may be at it, and how long the program may take to state its version: a
/// virus scanner reads a new program first.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(25);

/// The environment variable that keeps the command away: `KITION_NO_COMMAND=1`.
pub const NO_COMMAND: &str = "KITION_NO_COMMAND";

/// What this Kition ships: a folder with `kition` and, on Windows, `kition-entry.exe`.
#[derive(Clone, Debug)]
pub struct Brought {
    pub folder: PathBuf,
    /// The version `kition --version` states.
    pub version: String,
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
    /// Another Kition was putting its command there all along.
    Busy,
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWritten { path, why } => write!(f, "{}: {why}", path.display()),
            Self::NotRun { program, why } => {
                write!(f, "{} does not run: {why}", program.display())
            }
            Self::Busy => f.write_str("another Kition is putting its kition command in place"),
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
    pub fn current(&self) -> Option<String> {
        let line = fs::read_to_string(self.folder().join(CURRENT)).ok()?;
        let version = line.trim();
        Version::parse(version).is_ok().then(|| version.to_owned())
    }

    /// The version in place: the path that stays and the program it starts are both there. A virus
    /// scanner may have taken one away since.
    pub fn in_place(&self) -> Option<String> {
        self.current()
            .filter(|version| self.program(version).is_file() && self.entry().exists())
    }

    /// Whether this Kition puts its command there.
    pub fn enabled(&self, env: &dyn Fn(&str) -> Option<String>) -> bool {
        self.off(env).is_none()
    }

    /// Why this Kition puts no command there; `None` when it does.
    pub fn off(&self, env: &dyn Fn(&str) -> Option<String>) -> Option<Off> {
        self.off_in(cfg!(debug_assertions), env)
    }

    fn off_in(&self, debug: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<Off> {
        if debug {
            Some(Off::Build)
        } else if env(NO_COMMAND).is_some_and(|value| value.trim() == "1") {
            Some(Off::Environment)
        } else {
            self.turned_off().exists().then_some(Off::Person)
        }
    }

    /// Puts `brought` in place: the program is copied beside the version in use, compared with the
    /// original and asked for its version, and only then does the path that stays start it. Nothing
    /// is written or started when all of it is there already.
    pub fn place(&self, brought: &Brought) -> Result<Placed, PlaceError> {
        self.with_lock(PATIENCE, || {
            self.put(brought)?;
            self.clean(Some(&brought.version));
            Ok(Placed {
                entry: self.entry(),
                version: brought.version.clone(),
            })
        })
    }

    /// Takes away what [`place`](Self::place) put there, and the versions of the kits it was to
    /// install (`kits/host.json`). A version in use stays until the next time.
    pub fn remove(&self) -> Result<(), PlaceError> {
        let (folder, pins) = (self.folder(), self.home.join("kits").join("host.json"));
        if !folder.exists() && !pins.exists() {
            return Ok(());
        }
        self.with_lock(PATIENCE, || {
            for path in [pins, folder.join(CURRENT)] {
                match fs::remove_file(&path) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        return Err(not_written(&path, &error));
                    }
                    _ => {}
                }
            }
            // On Windows it cannot go while an app runs the command.
            let _ = fs::remove_file(self.entry());
            self.clean(None);
            let _ = fs::remove_dir(&folder);
            Ok(())
        })
    }

    /// The person wants no command: it is taken away, and stays away until
    /// [`turn_on`](Self::turn_on).
    pub fn turn_off(&self) -> Result<(), PlaceError> {
        let mark = self.turned_off();
        self.write(
            &mark,
            b"The kition command was turned off in Kition's settings.\n",
        )?;
        self.remove()
    }

    /// The person wants the command again; [`place`](Self::place) puts it there.
    pub fn turn_on(&self) -> Result<(), PlaceError> {
        let mark = self.turned_off();
        match fs::remove_file(&mark) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(not_written(&mark, &error))
            }
            _ => Ok(()),
        }
    }

    fn folder(&self) -> PathBuf {
        self.home.join("desktop").join("bin")
    }

    fn turned_off(&self) -> PathBuf {
        self.home.join("desktop").join("off")
    }

    /// Runs `work` while no other Kition is at it. The lock is outside `bin`, which
    /// [`remove`](Self::remove) deletes: a lock file that is deleted locks nobody out.
    fn with_lock<T>(
        &self,
        patience: Duration,
        work: impl FnOnce() -> Result<T, PlaceError>,
    ) -> Result<T, PlaceError> {
        let path = self.home.join("desktop").join(".lock");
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

    fn put(&self, brought: &Brought) -> Result<(), PlaceError> {
        let version = brought.version.as_str();
        let program = self.program(version);
        // The folder's name: `kition` knows its home by it.
        Version::parse(version).map_err(|error| PlaceError::NotWritten {
            path: program.clone(),
            why: format!("{version} is not a version: {error}"),
        })?;
        let source = brought.folder.join(PROGRAM);
        if !same_bytes(&source, &program)? {
            self.copy(&source, &program)?;
            if !same_bytes(&source, &program)? {
                return Err(PlaceError::NotWritten {
                    path: program,
                    why: "the copy is not the same as the original".to_owned(),
                });
            }
        } else if self.current().as_deref() == Some(version) && self.starts(version) {
            return Ok(());
        }
        answers(&program, version).map_err(|why| PlaceError::NotRun { program, why })?;
        self.switch(brought)
    }

    /// Whether the path that stays is there and starts the version in `current`.
    #[cfg(unix)]
    fn starts(&self, version: &str) -> bool {
        fs::read_link(self.entry()).is_ok_and(|link| link == Path::new(version).join(PROGRAM))
    }

    #[cfg(windows)]
    fn starts(&self, _version: &str) -> bool {
        self.entry().is_file()
    }

    /// Makes the path that stays start `brought`, in one step.
    #[cfg(unix)]
    fn switch(&self, brought: &Brought) -> Result<(), PlaceError> {
        let (entry, version) = (self.entry(), brought.version.as_str());
        let link = self.folder().join(format!("{TEMPORARY}entry"));
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(Path::new(version).join(PROGRAM), &link)
            .and_then(|()| fs::rename(&link, &entry))
            .map_err(|error| not_written(&entry, &error))?;
        self.write_current(version)
    }

    /// Makes the path that stays start `brought`, in one step: `kition-entry` reads `current`. The
    /// program itself is put there once and never replaced, for apps keep it running.
    #[cfg(windows)]
    fn switch(&self, brought: &Brought) -> Result<(), PlaceError> {
        let (entry, version) = (self.entry(), brought.version.as_str());
        let proven = entry.is_file() && self.current().is_some();
        if !entry.is_file() {
            self.copy(&brought.folder.join("kition-entry.exe"), &entry)?;
        }
        self.write_current(version)?;
        if !proven && let Err(why) = answers(&entry, version) {
            let _ = fs::remove_file(self.folder().join(CURRENT));
            return Err(PlaceError::NotRun {
                program: entry,
                why,
            });
        }
        Ok(())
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

    /// Copies a program whole or not at all. Its bytes only: what a browser noted on the installer
    /// (macOS's quarantine) is not the copy's.
    fn copy(&self, source: &Path, target: &Path) -> Result<(), PlaceError> {
        let mut original = File::open(source).map_err(|error| not_written(source, &error))?;
        self.whole(target, |file| {
            io::copy(&mut original, file)?;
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
        let folder = self.folder();
        fs::create_dir_all(&folder)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = tempfile::Builder::new()
            .prefix(TEMPORARY)
            .tempfile_in(&folder)?;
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

    /// Deletes every version but `keep` that no command runs, and files a stopped Kition left.
    fn clean(&self, keep: Option<&str>) {
        let Ok(entries) = fs::read_dir(self.folder()) else {
            return;
        };
        for entry in entries.flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let Some(name) = name.to_str() else { continue };
            if name.starts_with(TEMPORARY) {
                let _ = fs::remove_file(path);
            } else if path.is_dir() && Some(name) != keep && Version::parse(name).is_ok() {
                let _ = remove_version(&path, &self.folder().join(format!("{name}.use")));
            }
        }
    }
}

/// Deletes one version. A command that runs holds `used`: its version stays.
fn remove_version(folder: &Path, used: &Path) -> io::Result<()> {
    let hold = lock_file(used)?;
    if hold.try_lock().is_err() {
        return Ok(());
    }
    fs::remove_dir_all(folder)?;
    fs::remove_file(used)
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

/// Whether `program` runs and is `version`; the error is why not.
fn answers(program: &Path, version: &str) -> Result<(), String> {
    match version_of(program, PATIENCE)? {
        stated if stated == version => Ok(()),
        stated => Err(format!("it is version {stated}, not {version}")),
    }
}

/// The version the `kition` at `program` states (`kition --version`: `kition 1.2.3 ...`), waiting
/// for it no longer than `patience`. The error is the system's reason or what the program said.
pub fn version_of(program: &Path, patience: Duration) -> Result<String, String> {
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
    let deadline = Instant::now() + patience;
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
            started => break started.map_err(|error| error.to_string())?,
        }
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(PAUSE),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer within {} seconds", patience.as_secs()));
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    let (said, complaint) = (text(child.stdout.take()), text(child.stderr.take()));
    if !status.success() {
        return Err(
            match complaint.lines().find(|line| !line.trim().is_empty()) {
                Some(line) => format!("{status}: {}", line.trim()),
                None => status.to_string(),
            },
        );
    }
    said.strip_prefix("kition ")
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|version| Version::parse(version).is_ok())
        .map(str::to_owned)
        .ok_or_else(|| format!("it is not the kition command: {}", said.trim()))
}

fn text(output: Option<impl Read>) -> String {
    let mut bytes = Vec::new();
    if let Some(output) = output {
        let _ = output.take(4096).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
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
        assert_eq!(command.with_lock(PATIENCE, || Ok(())), Ok(()));
    }
}
