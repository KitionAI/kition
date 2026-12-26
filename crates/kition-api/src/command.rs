//! The `kition` command line this Kition brings (`kition_command`): put in place when Kition starts,
//! and again or taken away when the person asks for it in Settings, AI apps (`apps.rs`). At the start
//! only one process of an installed Kition does, the one with the main window: the desktop shell says
//! which, and where the installer left the program.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use kition_command::{Brought, DesktopCommand, Off, PlaceError, Placed};
use kition_kits::KitDefinition;
use serde::Deserialize;

use crate::apps::{BroughtCommand, CommandState};
use crate::kit_programs::{host_pins, this_app};
use crate::kit_resources::default_home;

/// The version of `@kition/cli` in the installers.
const PIN: &str = include_str!("../../../kits/cli.lock.json");

/// The command of the running Kition.
pub struct KitionCommand {
    there: DesktopCommand,
    brought: Brought,
    /// A build for developing Kition puts none there.
    development: bool,
    env: fn(&str) -> Option<String>,
    state: Mutex<CommandState>,
    /// One change at a time: the last one says the state.
    turn: Mutex<()>,
}

impl KitionCommand {
    /// The command whose file the installer left at `program`, for the kits of `manifests` (their
    /// `kit.json`) in Kition `version`. `None` when this computer tells no home folder. `places`: this
    /// process is about to [`settle`](Self::settle) it; another sees what is there.
    pub fn new(
        program: PathBuf,
        manifests: &[String],
        version: &str,
        places: bool,
    ) -> Option<Self> {
        let kits = told(manifests, version, &this_app()?);
        Self::in_home(&default_home()?, program, kits, places)
    }

    fn in_home(home: &Path, program: PathBuf, kits: String, places: bool) -> Option<Self> {
        #[derive(Deserialize)]
        struct Pin {
            version: String,
        }
        let pin: Pin = serde_json::from_str(PIN).ok()?;
        Some(Self {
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

    /// The command as this Kition is to have it: put in place, waiting no longer than `patience`, or
    /// taken away when it is turned off. Kition works without it: what goes wrong is the answer.
    pub fn settle(&self, patience: Duration) -> CommandState {
        let _turn = held(&self.turn);
        let state = match self.off() {
            None => self.there.place_within(patience, &self.brought).into(),
            // The command there is an installed Kition's.
            Some(Off::Build) => CommandState::Off(Off::Build),
            Some(off) => {
                if let Err(error) = self.there.remove() {
                    tracing::warn!(%error, "the kition command is turned off and could not be taken away");
                }
                CommandState::Off(off)
            }
        };
        if let CommandState::Refused(error) = &state {
            tracing::warn!(%error, "the kition command could not be put in place");
        }
        self.now(state)
    }

    fn off(&self) -> Option<Off> {
        self.there.off_in(self.development, &self.env)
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
            (Some(off), _) => CommandState::Off(off),
            (None, CommandState::Off(_)) => CommandState::Placed,
            (None, state) => state,
        }
    }

    fn place(&self) -> CommandState {
        self.settle(PATIENCE)
    }

    fn set_enabled(&self, enabled: bool) -> Result<CommandState, PlaceError> {
        if enabled {
            self.there.turn_on()?;
            return Ok(self.settle(PATIENCE));
        }
        let _turn = held(&self.turn);
        if let Err(error) = self.there.turn_off() {
            tracing::warn!(%error, "the kition command could not be taken away");
            // What is left when it is off no longer starts, and goes the next time.
            if self.off().is_none() {
                return Err(error);
            }
        }
        Ok(self.now(CommandState::Off(self.off().unwrap_or(Off::Person))))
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
mod tests {
    use super::*;
    use std::fs;

    fn good<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error:?}"))
    }

    /// A command of an installed Kition whose program is a script that states the pinned version, in
    /// a home of its own. (The program itself: `crates/kition-command/tests`.)
    fn installed(folder: &Path, env: fn(&str) -> Option<String>) -> KitionCommand {
        let shipped = folder.join("shipped");
        good(fs::create_dir_all(&shipped));
        let program = shipped.join("kition-cli");
        let made = KitionCommand::in_home(&folder.join("home"), program, "the kits".into(), true);
        let mut command = made.unwrap_or_else(|| panic!("no command"));
        command.development = false;
        command.env = env;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let program = command.brought.program.clone();
            let says = format!("#!/bin/sh\necho kition {}\n", command.brought.version);
            good(fs::write(&program, says));
            good(fs::set_permissions(
                &program,
                fs::Permissions::from_mode(0o755),
            ));
        }
        command
    }

    fn told_in(folder: &Path) -> Option<String> {
        fs::read_to_string(folder.join("home").join("kits").join("host.json")).ok()
    }

    /// The command and the kits it is told come and go together.
    #[cfg(unix)]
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
    #[cfg(unix)]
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
