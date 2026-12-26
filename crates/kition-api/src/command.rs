//! The `kition` command line this Kition brings (`kition_command`): put in place when Kition starts,
//! and again or taken away when the person asks for it in Settings, AI apps (`apps.rs`). At the start
//! only one process of an installed Kition does, the one with the main window: the desktop shell says
//! which, and where the installer left the program.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kition_command::{Brought, DesktopCommand, Off, PlaceError, Placed};
use kition_kits::KitDefinition;
use serde::Deserialize;

use crate::apps::{BroughtCommand, CommandState, other_provider};
use crate::kit_programs::{host_pins, this_app};
use crate::kit_resources::default_home;

/// The version of `@kition/cli` in the installers.
const PIN: &str = include_str!("../../../kits/cli.lock.json");

/// The command of the running Kition.
pub struct KitionCommand {
    home: PathBuf,
    /// The file this Kition is started from.
    own: PathBuf,
    there: DesktopCommand,
    brought: Brought,
    /// A Kition that is being developed: the command there is an installed Kition's, and stays as it is.
    development: bool,
    env: fn(&str) -> Option<String>,
    state: Mutex<CommandState>,
    /// One change at a time: the last one says the state.
    turn: Mutex<()>,
}

impl KitionCommand {
    /// The command whose file the installer left at `program`, for the kits of `manifests` (their
    /// `kit.json`) in Kition `version`. `None` when this computer tells no home folder. `places`: this
    /// process is about to [`settle`](Self::settle) it; another sees what is there. `development`: this
    /// Kition is being developed, whether or not it is built for release.
    pub fn new(
        program: PathBuf,
        manifests: &[String],
        version: &str,
        places: bool,
        development: bool,
    ) -> Option<Self> {
        let kits = told(manifests, version, &this_app()?);
        let mut command = Self::in_home(&default_home()?, program, kits, places)?;
        command.development = development;
        Some(command)
    }

    fn in_home(home: &Path, program: PathBuf, kits: String, places: bool) -> Option<Self> {
        #[derive(Deserialize)]
        struct Pin {
            version: String,
        }
        let pin: Pin = serde_json::from_str(PIN).ok()?;
        Some(Self {
            home: home.to_path_buf(),
            own: this_app()?,
            there: DesktopCommand::in_home(home),
            brought: Brought {
                program,
                version: pin.version,
                kits,
            },
            development: cfg!(debug_assertions),
            env: |name| std::env::var(name).ok(),
            state: Mutex::new(if places {
                CommandState::Placing
            } else {
                CommandState::Placed
            }),
            turn: Mutex::new(()),
        })
    }

    /// The command as this Kition is to have it: put in place, or taken away when it is turned off,
    /// waiting no longer than `patience`. Kition works without it: what goes wrong is the answer.
    pub fn settle(&self, patience: Duration) -> CommandState {
        let _turn = held(&self.turn);
        let start = Instant::now();
        let state = match self.off() {
            None => self.there.place_within(patience, &self.brought).into(),
            // The command there is an installed Kition's.
            Some(Off::Build) => CommandState::Off(Off::Build),
            Some(Off::Environment) => {
                self.without(Off::Environment, &self.there.remove_within(patience))
            }
            Some(Off::Person) => match self.there.stay_off(patience) {
                // Turned on since, perhaps in another window.
                Ok(false) => {
                    let left = patience.saturating_sub(start.elapsed());
                    self.there.place_within(left, &self.brought).into()
                }
                taken => self.without(Off::Person, &taken.map(drop)),
            },
        };
        if let CommandState::Refused(error) = &state {
            tracing::warn!(%error, "the kition command could not be put in place");
        }
        self.now(state)
    }

    /// This Kition is being uninstalled: its command goes with it, but for a version that an app is using.
    /// `false`, and the command stays, when another installed Kition provides it now, or this one never
    /// did. What the person chose in Settings is kept for a Kition that is installed later.
    pub fn uninstall(&self, patience: Duration) -> Result<bool, PlaceError> {
        if self.development {
            return Ok(false);
        }
        let _turn = held(&self.turn);
        self.there
            .remove_when(patience, || other_provider(&self.home, &self.own).is_none())
    }

    /// The state of a Kition that is to have no command, after it was `taken` away or was not. Files
    /// that start nothing and tell nothing are no command: they go the next time.
    fn without(&self, off: Off, taken: &Result<(), PlaceError>) -> CommandState {
        let Err(error) = taken else {
            return CommandState::Off(off);
        };
        tracing::warn!(%error, "the kition command is turned off and could not be taken away");
        if self.there.is_left() {
            CommandState::Left(off, error.clone())
        } else {
            CommandState::Off(off)
        }
    }

    fn off(&self) -> Option<Off> {
        self.there.off_in(self.development, &self.env)
    }

    /// Whether the window of this Kition may change nothing: neither the command there nor what the person
    /// chose for it.
    fn is_kept_out(&self) -> bool {
        matches!(self.off(), Some(Off::Build | Off::Environment))
    }

    fn now(&self, state: CommandState) -> CommandState {
        *held(&self.state) = state.clone();
        state
    }
}

/// How long the command may take when Kition starts or the person asks: a virus scanner reads a new
/// program first.
pub const PATIENCE: Duration = Duration::from_secs(20);

impl BroughtCommand for KitionCommand {
    /// How the last attempt went, unless another window turned the command off or on since.
    fn state(&self) -> CommandState {
        match (self.off(), held(&self.state).clone()) {
            (Some(_), state @ CommandState::Left(..)) if self.there.is_left() => state,
            (Some(off), _) => CommandState::Off(off),
            (None, CommandState::Off(_) | CommandState::Left(..)) => CommandState::Placed,
            (None, state) => state,
        }
    }

    fn place(&self) -> CommandState {
        if self.is_kept_out() {
            return self.state();
        }
        self.settle(PATIENCE)
    }

    fn set_enabled(&self, enabled: bool) -> Result<CommandState, PlaceError> {
        if self.is_kept_out() {
            return Err(PlaceError::TurnedOff);
        }
        if enabled {
            self.there.turn_on()?;
            return Ok(self.settle(PATIENCE));
        }
        let _turn = held(&self.turn);
        let taken = self.there.turn_off();
        // Not all of it may have gone, and the command be off all the same. When it is not off, it is as
        // it was.
        let off = self.off();
        if let Some(off) = off {
            self.now(self.without(off, &taken));
        }
        taken.map(|()| CommandState::Off(off.unwrap_or(Off::Person)))
    }
}

impl From<Result<Placed, PlaceError>> for CommandState {
    fn from(placed: Result<Placed, PlaceError>) -> Self {
        match placed {
            Ok(_) => Self::Placed,
            Err(PlaceError::TurnedOff) => Self::Off(Off::Person),
            Err(error) => Self::Refused(error),
        }
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the command is told (`kits/host.json`) by the Kition `version` at `app`, which has the kits
/// of `manifests`.
fn told(manifests: &[String], version: &str, app: &Path) -> String {
    let kits: Vec<&KitDefinition> = manifests
        .iter()
        .filter_map(|text| KitDefinition::from_manifest_text(text).ok())
        .collect();
    format!("{:#}\n", host_pins(&kits, version, app))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    fn good<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error:?}"))
    }

    /// A command of an installed Kition whose program is a stand-in that states its version
    /// (`examples/stand_in_command.rs`), in a home of its own. (The real program:
    /// `crates/kition-command/tests`.)
    fn installed(folder: &Path, env: fn(&str) -> Option<String>) -> KitionCommand {
        installed_for(&folder.join("home"), folder, true, env)
    }

    /// [`installed`] in `folder`, for the Kition home `home`; `places` as in [`KitionCommand::new`].
    pub(crate) fn installed_for(
        home: &Path,
        folder: &Path,
        places: bool,
        env: fn(&str) -> Option<String>,
    ) -> KitionCommand {
        let shipped = folder.join("shipped");
        good(fs::create_dir_all(&shipped));
        let program = shipped.join("kition-cli");
        let made = KitionCommand::in_home(home, program, "the kits".into(), places);
        let mut command = made.unwrap_or_else(|| panic!("no command"));
        command.development = false;
        command.env = env;
        good(fs::copy(stand_in(), &command.brought.program));
        #[cfg(windows)]
        good(fs::copy(stand_in(), shipped.join("kition-entry.exe")));
        command
    }

    /// `cargo test` builds the examples too, in a folder above this program's or beside one.
    fn stand_in() -> PathBuf {
        let name = format!("stand_in_command{}", std::env::consts::EXE_SUFFIX);
        let own = good(std::env::current_exe());
        own.ancestors()
            .map(|folder| folder.join("examples").join(&name))
            .find(|built| built.is_file())
            .unwrap_or_else(|| panic!("{name} is not built"))
    }

    fn told_in(folder: &Path) -> Option<String> {
        fs::read_to_string(folder.join("home").join("kits").join("host.json")).ok()
    }

    /// The command and the kits it is told come and go together.
    #[test]
    fn the_command_is_put_in_place_turned_off_and_on() {
        let folder = good(tempfile::tempdir());
        let command = installed(folder.path(), |_| None);
        assert_eq!(command.state(), CommandState::Placing);
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        assert_eq!(command.state(), CommandState::Placed);
        let version = Some(command.brought.version.clone());
        assert_eq!(command.there.in_place(), version);
        assert_eq!(told_in(folder.path()).as_deref(), Some("the kits"));

        let off = CommandState::Off(Off::Person);
        assert_eq!(command.set_enabled(false), Ok(off.clone()));
        assert_eq!(command.there.in_place(), None);
        assert_eq!(told_in(folder.path()), None);
        // The next start, and "Try again" in a window that was not told, leave it that way.
        assert_eq!(command.settle(PATIENCE), off);
        assert_eq!(command.place(), off);
        assert_eq!(command.there.in_place(), None);
        let next = installed(folder.path(), |_| None);
        assert_eq!(next.settle(PATIENCE), off);
        assert_eq!(next.there.in_place(), None);
        assert_eq!(told_in(folder.path()), None);

        assert_eq!(command.set_enabled(true), Ok(CommandState::Placed));
        assert_eq!(command.there.in_place(), version);

        // Another window of the same Kition turns it off, and on again.
        let other = installed(folder.path(), |_| None);
        assert_eq!(other.set_enabled(false), Ok(off.clone()));
        assert_eq!(command.state(), off);
        assert_eq!(other.set_enabled(true), Ok(CommandState::Placed));
        assert_eq!(command.state(), CommandState::Placed);
    }

    /// A Kition that starts with `KITION_NO_COMMAND=1` takes away what an earlier start put there; one
    /// for development leaves what an installed Kition put there.
    #[test]
    fn a_kition_that_is_to_have_no_command_takes_it_away() {
        let folder = good(tempfile::tempdir());
        let mut command = installed(folder.path(), |_| None);
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        command.development = true;
        assert_eq!(command.settle(PATIENCE), CommandState::Off(Off::Build));
        assert!(command.there.in_place().is_some());
        command.development = false;
        command.env = |name| (name == kition_command::NO_COMMAND).then(|| "1".into());
        assert_eq!(
            command.settle(PATIENCE),
            CommandState::Off(Off::Environment)
        );
        assert_eq!(command.there.in_place(), None);
        assert_eq!(told_in(folder.path()), None);
    }

    /// A Kition that is being developed, and one started to have no command, change nothing in the
    /// window: not the command, and not what the person chose for the installed Kition.
    #[test]
    fn a_kition_without_a_command_leaves_what_the_person_chose() {
        let folder = good(tempfile::tempdir());
        let mut command = installed(folder.path(), |_| None);
        let mark = folder.path().join("home").join("desktop").join("off");
        for turned_off in [false, true] {
            assert_eq!(command.settle(PATIENCE), CommandState::Placed);
            if turned_off {
                good(command.set_enabled(false));
            }
            let (version, told) = (command.there.in_place(), told_in(folder.path()));
            assert_eq!(version.is_none(), turned_off);
            for off in [Off::Build, Off::Environment] {
                command.development = off == Off::Build;
                command.env = |name| (name == kition_command::NO_COMMAND).then(|| "1".into());
                let unchanged = || {
                    assert_eq!(mark.exists(), turned_off, "{off:?}");
                    assert_eq!(command.there.in_place(), version, "{off:?}");
                    assert_eq!(told_in(folder.path()), told, "{off:?}");
                };
                for enabled in [true, false] {
                    assert_eq!(command.set_enabled(enabled), Err(PlaceError::TurnedOff));
                    unchanged();
                }
                assert_eq!(command.place(), CommandState::Off(off));
                unchanged();
            }
            command.development = false;
            command.env = |_| None;
        }
        assert_eq!(command.set_enabled(true), Ok(CommandState::Placed));
    }

    /// The uninstaller takes the command away when it is this Kition's, and leaves that it was turned off.
    #[test]
    fn a_kition_that_is_uninstalled_takes_its_command_with_it() {
        let folder = good(tempfile::tempdir());
        let mut command = installed(folder.path(), |_| None);
        command.brought.kits = host_pins(&[], "1.2.3", &command.own).to_string();
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        let home = folder.path().join("home");
        let told = home.join("kits").join("host.json");
        let version = command.there.in_place();

        // Another Kition was started since: the command is told its kits.
        let beside = folder.path().join("Kition Beta");
        let mut other = installed_for(&home, &beside, true, |_| None);
        let app = beside.join("Kition");
        good(fs::write(&app, "Kition"));
        other.brought.kits = host_pins(&[], "1.2.3", &app).to_string();
        assert_eq!(other.settle(PATIENCE), CommandState::Placed);
        assert_eq!(command.uninstall(PATIENCE), Ok(false));
        assert_eq!(command.there.in_place(), version);
        // This one is only being developed.
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        command.development = true;
        assert_eq!(command.uninstall(PATIENCE), Ok(false));
        assert_eq!(command.there.in_place(), version);

        command.development = false;
        assert_eq!(command.uninstall(PATIENCE), Ok(true));
        assert_eq!(command.there.in_place(), None);
        assert!(!command.there.entry().exists() && !told.exists());

        good(command.set_enabled(false));
        assert_eq!(command.uninstall(PATIENCE), Ok(true));
        assert_eq!(command.state(), CommandState::Off(Off::Person));
    }

    /// Another Kition is at it and does not end: the wait has the limit that the installer says, also
    /// when the command is to be taken away.
    #[test]
    fn a_kition_that_never_ends_is_not_waited_for_longer_than_said() {
        let folder = good(tempfile::tempdir());
        let mut command = installed(folder.path(), |_| None);
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        let desktop = folder.path().join("home").join("desktop");
        let lock = good(fs::File::open(desktop.join(".lock")));
        good(lock.lock());
        let start = Instant::now();
        let short = Duration::from_millis(100);
        assert_eq!(
            command.settle(short),
            CommandState::Refused(PlaceError::Busy)
        );
        good(fs::write(desktop.join("off"), ""));
        let left = |off| CommandState::Left(off, PlaceError::Busy);
        assert_eq!(command.settle(short), left(Off::Person));
        command.env = |name| (name == kition_command::NO_COMMAND).then(|| "1".into());
        assert_eq!(command.settle(short), left(Off::Environment));
        assert!(start.elapsed() < PATIENCE);
    }

    /// The person turned the command on in another window after this Kition had seen that it is off.
    #[test]
    fn a_command_that_is_turned_on_meanwhile_is_put_in_place() {
        let folder = good(tempfile::tempdir());
        let command = installed(folder.path(), |_| None);
        good(command.set_enabled(false));
        let desktop = folder.path().join("home").join("desktop");
        let lock = good(fs::File::open(desktop.join(".lock")));
        good(lock.lock());
        let state = std::thread::scope(|threads| {
            let settled = threads.spawn(|| command.settle(PATIENCE));
            // It has seen the mark by now, and waits for the lock.
            std::thread::sleep(Duration::from_millis(300));
            good(fs::remove_file(desktop.join("off")));
            good(lock.unlock());
            settled.join()
        });
        assert!(matches!(state, Ok(CommandState::Placed)), "{state:?}");
        assert!(command.there.in_place().is_some());
        assert!(told_in(folder.path()).is_some());
    }

    /// What the system does not let go is an error and not "off", whatever part of the command it is:
    /// asked for in the window, and when Kition starts. (A folder with something in it is no file to
    /// delete.)
    #[test]
    fn a_command_that_cannot_be_taken_away_is_not_off() {
        let folder = good(tempfile::tempdir());
        let mut command = installed(folder.path(), |_| None);
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        let version = command.there.in_place();
        let told = folder.path().join("home").join("kits").join("host.json");
        good(fs::remove_file(&told));
        good(fs::create_dir_all(told.join("a folder")));
        let refused = command.set_enabled(false);
        assert!(
            matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == told),
            "{refused:?}"
        );
        assert_eq!(command.state(), CommandState::Placed);
        assert_eq!(command.there.in_place(), version);

        // A Kition that starts to have no command, and finds the same.
        command.env = |name| (name == kition_command::NO_COMMAND).then(|| "1".into());
        for state in [command.settle(PATIENCE), command.state(), command.place()] {
            assert!(
                matches!(&state, CommandState::Left(Off::Environment, PlaceError::NotWritten { path, .. })
                    if *path == told),
                "{state:?}"
            );
        }
        assert_eq!(command.there.in_place(), version);

        // Somebody deleted it since, and another window took the command away.
        good(fs::remove_dir_all(&told));
        good(command.there.remove());
        let off = CommandState::Off(Off::Environment);
        assert_eq!(command.state(), off);
        assert_eq!(command.place(), off);
    }

    /// The command is off, and a file of it stays: the person hears of it once, and the next start
    /// deletes it.
    #[test]
    fn what_stays_of_a_command_that_is_off_is_said() {
        let folder = good(tempfile::tempdir());
        let command = installed(folder.path(), |_| None);
        assert_eq!(command.settle(PATIENCE), CommandState::Placed);
        let stuck = command.there.program("0.0.9");
        good(fs::create_dir_all(stuck.join("a folder")));
        let refused = command.set_enabled(false);
        assert!(
            matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == stuck),
            "{refused:?}"
        );
        let off = CommandState::Off(Off::Person);
        assert_eq!(command.state(), off);
        assert_eq!(told_in(folder.path()), None);
        good(fs::remove_dir_all(&stuck));
        assert_eq!(installed(folder.path(), |_| None).settle(PATIENCE), off);
        // The files that a running command holds its version by stay always.
        let bin = folder.path().join("home").join("desktop").join("bin");
        let mut left = Vec::new();
        for entry in good(fs::read_dir(bin)) {
            let entry = good(entry);
            assert!(good(entry.file_type()).is_file(), "{entry:?}");
            left.push(entry.file_name().to_string_lossy().into_owned());
        }
        left.sort();
        let version = command.brought.version.as_str();
        let mut held = ["0.0.9", version].map(|version| format!("{version}.use"));
        held.sort();
        assert_eq!(left, held);
    }

    /// An installation without the program, on every system: the reason is the state.
    #[test]
    fn a_command_that_is_missing_from_the_installation_is_refused() {
        let folder = good(tempfile::tempdir());
        let mut command = installed(folder.path(), |_| None);
        let nothing = folder.path().join("nothing");
        command.brought.program = nothing.join("kition-cli");
        let refused = command.settle(PATIENCE);
        assert!(
            matches!(&refused, CommandState::Refused(PlaceError::NotWritten { path, .. })
                if path.starts_with(&nothing)),
            "{refused:?}"
        );
        assert_eq!(command.state(), refused);
        assert_eq!(told_in(folder.path()), None);
    }

    #[test]
    fn the_command_is_told_the_kits_of_this_kition() {
        let note = serde_json::json!({
            "khp": "1.0", "id": "kit.note", "name": "Note", "version": "0.1.0", "license": "Apache-2.0",
            "formats": [{ "id": "note", "extensions": ["md"], "role": "edit" }],
            "agent": { "prefix": "note" },
            "headless": { "executable": "kition-note", "protocol": "kition-kit/1" },
        });
        let manifests = [note.to_string(), "no manifest".to_owned()];
        let app = this_app().unwrap_or_else(|| panic!("no program"));
        let told = told(&manifests, "1.2.3", &app);
        let told: serde_json::Value = good(serde_json::from_str(&told));
        assert_eq!(told["version"], "1.2.3");
        assert_eq!(
            told["executable"].as_str().map(PathBuf::from),
            std::env::current_exe().ok()
        );
        let pinned: serde_json::Value = good(serde_json::from_str(include_str!(
            "../../../kits/kits.lock.json"
        )));
        assert_eq!(told["kits"]["note"]["version"], pinned["note"]["version"]);
        assert_eq!(
            told["kits"]["note"]["extensions"],
            serde_json::json!(["md"])
        );
        assert_eq!(told["kits"].as_object().map(|kits| kits.len()), Some(1));
    }
}
