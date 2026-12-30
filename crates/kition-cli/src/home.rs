// Copied from kition-sdk crates/kition-cli/src/home.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The Kition home: `~/.kition` on every system, or the folder `KITION_HOME` names. The `kition` that
//! Kition Desktop put in a home belongs to that one, whatever the variable says: the apps that start it do
//! not pass Kition Desktop's environment on.
//!
//! ```text
//! ~/.kition/
//!   bin/                      kition itself, when an installer put it there
//!   apps/<app>.seen           when an app last used `kition mcp --app <app>` (`app_use.rs`)
//!   desktop/bin/              the kition that Kition Desktop brought: <version>/kition, `current` naming the
//!                             version to run, and kition, which starts that one; <version>.use is
//!                             held by each running one ([`Home::hold_command`])
//!   kits/<kit>/<version>/     an installed kit version: kit.json and kition-<kit> (.exe on Windows)
//!   kits/<kit>/pinned         optional: the version to use instead of the newest
//!   kits/host.json            optional: the kits' versions Kition Desktop wants (`host_pins.rs`)
//!   resources/                the files the kits bring that not every document needs, once for all of them
//!   cache/                    the last kit index read from each address
//!   locks/<kit>.lock          held by the program that changes which version of a kit is in use
//!   locks/<kit>-<version>.use held by each running program that uses that version (`store.rs`)
//!   locks/resources.use       held by a program that brings files for a kit it is about to add
//!   locks/app-<app>.lock      held by the program that changes what is registered with an app
//!   tmp/                      downloads and unpacking in progress; never read as kits
//! ```

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, Instant, SystemTime};

/// The variable that names the Kition home instead of `~/.kition`.
pub const HOME_VARIABLE: &str = "KITION_HOME";

/// The Kition home's folders.
#[derive(Clone, Debug)]
pub struct Home {
    root: PathBuf,
}

impl Home {
    /// The home at `root`.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The home this program is in when Kition Desktop put it there; else the one `KITION_HOME` names; else
    /// `.kition` in the person's home folder. An absolute path, whatever the variable's is.
    pub fn from_env() -> Result<Self, String> {
        let named = std::env::var_os(HOME_VARIABLE)
            .filter(|value| !value.is_empty())
            .map(|root| Self::at(std::path::absolute(&root).unwrap_or_else(|_| PathBuf::from(root))));
        if let Some(own) = std::env::current_exe().ok().and_then(|exe| Self::of_desktop_command(&exe)) {
            if let Some(named) = named.filter(|named| !same_folder(&named.root, &own.root)) {
                static SAID: Once = Once::new();
                SAID.call_once(|| {
                    eprintln!(
                        "kition: this kition is Kition Desktop's and uses the folder it is in, {}, not the one {HOME_VARIABLE} names, {}",
                        own.root.display(),
                        named.root.display()
                    );
                });
            }
            return Ok(own);
        }
        if let Some(named) = named {
            return Ok(named);
        }
        match std::env::home_dir() {
            Some(home) => Ok(Self::at(home.join(".kition"))),
            None => Err(format!("cannot tell where your home folder is: set {HOME_VARIABLE} to the folder kition keeps its kits in")),
        }
    }

    /// The home that Kition Desktop put this `kition` in: `executable` is in `desktop/bin/<version>/`
    /// there, and `desktop/bin/current` is there. A link to such a program is the program.
    pub fn of_desktop_command(executable: &Path) -> Option<Self> {
        Self::desktop_command(executable).map(|(home, _)| home)
    }

    /// [`Home::of_desktop_command`], and the version `executable` is.
    fn desktop_command(executable: &Path) -> Option<(Self, String)> {
        let above = |executable: &Path| {
            let folder = executable.parent()?;
            let version = folder.file_name()?.to_str()?;
            semver::Version::parse(version).ok()?;
            let bin = folder.parent()?;
            let home = Self::at(bin.parent()?.parent()?);
            (home.desktop_bin() == bin && bin.join("current").is_file()).then(|| (home, version.to_owned()))
        };
        above(executable).or_else(|| above(&written(std::fs::canonicalize(executable).ok()?)))
    }

    /// Holds this program's version until the answer is dropped, when Kition Desktop put it in a home: the
    /// app deletes the versions before the one it brings, and leaves one that is held. `None` when there
    /// is nothing to hold; a home whose disk has no locks is not held. An error when the app deletes this
    /// version now, or did while this program started.
    pub fn hold_command() -> Result<Option<File>, String> {
        let Ok(executable) = std::env::current_exe() else { return Ok(None) };
        let Some((home, version)) = Self::desktop_command(&executable) else { return Ok(None) };
        let held = hold(&home.desktop_bin().join(format!("{version}.use")));
        // Linux names a program that was deleted as such, so this is never another's file.
        let here = executable.is_file();
        match held {
            Ok(held) if here => Ok(Some(held)),
            Err(NotHeld::NotPossible(_)) if here => Ok(None),
            _ => Err(format!("Kition Desktop is replacing or removing this kition ({version}): start it again. If there is none then, open Kition")),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `bin/`: where an installer puts `kition`.
    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// `desktop/bin/`: where Kition Desktop puts the `kition` it brings.
    pub fn desktop_bin(&self) -> PathBuf {
        self.root.join("desktop").join("bin")
    }

    /// `apps/`: when each app that was registered with a name last used `kition mcp`.
    pub fn apps(&self) -> PathBuf {
        self.root.join("apps")
    }

    /// `kits/`: one folder per kit, one folder per installed version in it.
    pub fn kits(&self) -> PathBuf {
        self.root.join("kits")
    }

    /// `resources/`: the kits' fonts and other such files, by their kind and content (`kition-resources`).
    pub fn resources(&self) -> PathBuf {
        self.root.join("resources")
    }

    /// `cache/`: the kit index as last read from each address.
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// `locks/`: one file a kit, locked while a program changes its version in use (`Store::hold`), one a
    /// version, locked while a program uses it (`Store::keep`), one for the files the kits share
    /// ([`Home::share_resources`]), and one an app that kits are registered with ([`Home::turn_at`]).
    /// Nobody deletes them.
    pub fn locks(&self) -> PathBuf {
        self.root.join("locks")
    }

    fn resources_lock(&self) -> PathBuf {
        self.locks().join("resources.use")
    }

    /// Held by a program that puts files in `resources/` for a kit that is not in the store yet: nobody
    /// takes them for files that no kit lists meanwhile. One that removes those is waited for, and an error
    /// when it goes on; `None` on a disk without locks. Whoever holds this waits for nothing else that a
    /// kition holds: no file is removed meanwhile.
    pub fn share_resources(&self) -> Result<Option<File>, String> {
        let _ = std::fs::create_dir_all(self.locks());
        match hold_for(&self.resources_lock(), CLEANING) {
            Ok(file) => Ok(Some(file)),
            Err(NotHeld::NotPossible(_)) => Ok(None),
            Err(NotHeld::Taken) => Err("another kition is removing the files no kit lists: try again in a moment".to_owned()),
        }
    }

    /// Held by the program that removes the files no kit lists; an error while another one brings some.
    /// The kits' lists are read once it is held.
    pub fn clean_resources(&self) -> Result<Option<File>, String> {
        in_turn(&self.resources_lock(), CLEANING, &mut || {})
            .map_err(|_| "another kition is bringing files for a kit: try again in a moment".to_owned())
    }

    /// The turn of this program at what `name` keeps (an app's list of servers), until the answer is
    /// dropped: of two that read it, change it and write it back, the second reads what the first wrote.
    /// `waiting` is called when another program has it, before this one waits.
    pub fn turn_at(&self, name: &str, limit: Duration, waiting: &mut dyn FnMut()) -> Result<Option<File>, String> {
        in_turn(&self.locks().join(format!("app-{name}.lock")), limit, waiting)
            .map_err(|_| "another kition is changing the same registrations and is not done: try again in a moment".to_owned())
    }

    /// `kept/`: what was in the place of something kition installed and is not known to be kition's. Only the
    /// person deletes it.
    pub fn kept(&self) -> PathBuf {
        self.root.join("kept")
    }

    /// Moves `there`, which is in the place of something that is to be installed, into `kept/`, under a name of
    /// its own that begins with `name`; answers where it is, or `None` when it was an empty folder, which goes.
    /// When it cannot be moved it stays, and that is an error.
    pub(crate) fn keep_aside(&self, there: &Path, name: &str) -> Result<Option<PathBuf>, String> {
        let is_folder = std::fs::symlink_metadata(there).is_ok_and(|there| there.is_dir());
        // The system deletes no folder that has something in it.
        if is_folder && std::fs::remove_dir(there).is_ok() {
            return Ok(None);
        }
        let kept = crate::fetch::scratch(&self.kept(), name);
        // A link may lead to a folder that is cleaned, `tmp/` for one.
        if is_link(&self.kept()) {
            return Err(format!(
                "{} is in the way, and {} is a link: move the first elsewhere, then try again",
                there.display(),
                self.kept().display()
            ));
        }
        std::fs::create_dir_all(self.kept()).and_then(|()| std::fs::rename(there, &kept)).map_err(|error| {
            format!("{} is in the way and cannot be moved to {}: {error}: move it elsewhere, then try again", there.display(), kept.display())
        })?;
        Ok(Some(kept))
    }

    /// `data/`: what a gateway keeps for a person beside a workspace, never in it (view state),
    /// one folder per workspace.
    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    /// `tmp/`: work in progress. It is on the same volume as `kits/`, so a finished kit moves
    /// into place with one rename.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// `tmp/`, there: the way to it for whatever this program downloads, unpacks or takes away there. An error
    /// when it is a link: the folder it leads to is not kition's to work in.
    pub fn work_folder(&self) -> Result<PathBuf, String> {
        let tmp = self.tmp();
        if is_link(&tmp) {
            return Err(format!("{} is a link, and kition works in a folder of its own there: remove the link, then try again", tmp.display()));
        }
        std::fs::create_dir_all(&tmp).map_err(|error| format!("cannot write {}: {error}", tmp.display()))?;
        Ok(tmp)
    }

    /// A new folder in `tmp/` to work in, its name beginning with `what`. It has the mark by which
    /// [`Home::sweep`] knows it, should this program die before it deletes the folder.
    pub(crate) fn work(&self, what: &str) -> Result<PathBuf, String> {
        let work = crate::fetch::scratch(&self.work_folder()?, what);
        std::fs::create_dir(&work)
            .and_then(|()| std::fs::write(work.join(WORK_MARK), "kition works in this folder, and deletes it.\n"))
            .map_err(|error| format!("cannot write {}: {error}", work.display()))?;
        Ok(work)
    }

    /// Deletes the work that a kition, or an installer of it, left in `tmp/` more than a day ago (a process
    /// that was killed); work in progress is younger. Only a folder with [`WORK_MARK`] in it is that, whatever
    /// its name: `KITION_HOME` may name a folder that has a `tmp/` of the person's.
    pub(crate) fn sweep(&self) {
        if let Ok(tmp) = self.work_folder() {
            delete_marked(&tmp, Duration::from_secs(24 * 3600));
        }
    }
}

/// The file in each folder that [`Home::work`] makes in `tmp/`, and each that `install/install.sh` and
/// `install/install.ps1` work in.
const WORK_MARK: &str = ".kition-work";

/// Deletes the folders in `tmp` with [`WORK_MARK`] in them that are as old as `age` or older. A link is neither
/// such a folder nor such a mark.
fn delete_marked(tmp: &Path, age: Duration) {
    for entry in std::fs::read_dir(tmp).into_iter().flatten().flatten() {
        let folder = entry.path();
        let Ok(there) = std::fs::symlink_metadata(&folder) else { continue };
        let marked = there.is_dir() && std::fs::symlink_metadata(folder.join(WORK_MARK)).is_ok_and(|mark| mark.is_file());
        let old = there.modified().ok().and_then(|at| SystemTime::now().duration_since(at).ok()).is_some_and(|since| since >= age);
        if marked && old {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}

/// Whether there is a link at `path`, wherever it leads.
pub(crate) fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|there| there.file_type().is_symlink())
}

/// An error when `folder` is a link: what is in the folder it leads to is not kition's to change.
pub(crate) fn no_link(folder: &Path) -> Result<(), String> {
    if !is_link(folder) {
        return Ok(());
    }
    Err(format!("{} is a link, and what it leads to is not kition's to change: remove the link, then try again", folder.display()))
}

/// The most that [`read_small`] reads.
const SMALL: u64 = 16 * 1024 * 1024;

/// The text of a small file that a program keeps, in the home or elsewhere: `current`, a `kit.json`. A pipe
/// in its place is refused, and never waited for.
pub fn read_small(path: &Path) -> std::io::Result<String> {
    kition_resources::read_plain(path, SMALL)
}

/// Why a file that stands for a version (`<version>.use`) is not held.
#[derive(Debug)]
pub(crate) enum NotHeld {
    /// Another program has it: one that uses the version, or one that deletes it.
    Taken,
    /// The disk has no locks, or takes no file there.
    NotPossible(std::io::Error),
}

/// How long a program that deletes a version is waited for. It takes a moment.
const DELETING: Duration = Duration::from_secs(3);

/// How long one that removes the files no kit lists, or brings some, is waited for.
const CLEANING: Duration = Duration::from_secs(10);

/// The file at `path`, made when it is not there. Nobody deletes such a file: a program that waits for
/// it, or has it, would then hold another than the next program asks for.
fn lock_file(path: &Path) -> Result<File, NotHeld> {
    let made = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path);
    // One that another account made can be read, which is enough to lock it.
    made.or_else(|error| kition_resources::open_plain(path).map_err(|_| NotHeld::NotPossible(error)))
}

/// Holds the file at `path`, shared with other programs, until the answer is dropped. A program that has
/// it alone is waited for: what the file stands for may be gone then, which is the caller's to see.
/// [`NotHeld::Taken`] when that program does not let go.
pub(crate) fn hold(path: &Path) -> Result<File, NotHeld> {
    hold_for(path, DELETING)
}

/// [`hold`], waiting `limit` at most.
fn hold_for(path: &Path, limit: Duration) -> Result<File, NotHeld> {
    let (file, start) = (lock_file(path)?, Instant::now());
    loop {
        match file.try_lock_shared() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(error)) => return Err(NotHeld::NotPossible(error)),
            Err(TryLockError::WouldBlock) if start.elapsed() > limit => return Err(NotHeld::Taken),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Has the file at `path` alone until the answer is dropped, waiting `limit` at most for the programs that
/// have it: they do one after another what must not be done at once. `None` when the disk has no locks.
/// `waiting` is called once, before it waits.
pub(crate) fn in_turn(path: &Path, limit: Duration, waiting: &mut dyn FnMut()) -> Result<Option<File>, NotHeld> {
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let (start, mut waits) = (Instant::now(), false);
    loop {
        match hold_alone(path) {
            Ok(file) => return Ok(Some(file)),
            Err(NotHeld::NotPossible(_)) => return Ok(None),
            Err(NotHeld::Taken) if start.elapsed() > limit => return Err(NotHeld::Taken),
            Err(NotHeld::Taken) => {
                if !std::mem::replace(&mut waits, true) {
                    waiting();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Has the file at `path` alone until the answer is dropped. Without it nothing that the file stands for
/// may be deleted.
pub(crate) fn hold_alone(path: &Path) -> Result<File, NotHeld> {
    let file = lock_file(path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::Error(error)) => Err(NotHeld::NotPossible(error)),
        Err(TryLockError::WouldBlock) => Err(NotHeld::Taken),
    }
}

/// Whether two paths name one folder.
fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// A canonical path as a person writes it, and as every program takes it: on Windows without the
/// `\\?\` before the drive.
fn written(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")).filter(|rest| rest.as_bytes().get(1) == Some(&b':')) {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// This machine's platform as the kit index names it: `darwin-arm64`, `darwin-x64`,
/// `linux-arm64`, `linux-x64`, `win32-x64`.
pub fn platform() -> String {
    kition_kits::definitions::bundle_platform()
}

/// A kit's executable file name on this system: `kition-note`, `kition-note.exe`.
pub fn executable_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}
