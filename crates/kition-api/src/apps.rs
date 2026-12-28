//! The AI apps on this computer and the `kition` command line Kition brings for them (Settings, AI
//! apps). The page shows where the command is, which apps are here, and the line that connects each;
//! the person runs that line. Nothing here changes another app, and reading starts no program.
//!
//! - `GET /apps`: the command and how putting it in place went, the `kition` a terminal finds, and
//!   the apps.
//! - `POST /apps/command/retry`: puts the command in place again after a refusal.
//! - `PUT /apps/command` `{"enabled": bool}`: puts it in place, or takes it away and keeps it away.
//! - `PUT /apps/terminal` `{"enabled": bool, "first": bool}`: new terminals of the person find the command,
//!   or do not. `first`: it answers Kition's question, and changes no answer given before.
//!
//! Each answers the state after it (`contracts/runtime/apps.schema.json`). Only Kition's own window,
//! with this launch's token, may ask. The desktop shell registers the command it puts in place
//! (`command.rs`, [`register_command`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{FromRef, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use kition_agent::external::locate;
use kition_cli::home::{Home, read_small};
use kition_cli::host_pins::HostPins;
use kition_command::{
    DesktopCommand, InTerminal, Off, PlaceError, Shell, Terminal, WINDOWS_KEY, line,
};
use kition_core::{AppError, AppResult};
use kition_http::{AuthConfig, JsonBody, ok};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::kit_programs::{Window, on_disk, this_app};

/// The apps `kition agent add` connects, by the names it takes.
const APPS: [(&str, &str); 3] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("cursor", "Cursor"),
];

/// The `kition` command of the running Kition. Its methods may take seconds and are called off the
/// runtime's threads.
pub trait BroughtCommand: Send + Sync {
    fn state(&self) -> CommandState;
    /// Puts it in place now and answers how that went. A Kition that is to have no command changes nothing.
    fn place(&self) -> CommandState;
    /// The person wants the command, which is put in place, or does not: it is taken away. The error
    /// is why it stays as it was.
    fn set_enabled(&self, enabled: bool) -> Result<CommandState, PlaceError>;
}

/// How the last attempt to put the command in place went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandState {
    /// Still at it.
    Placing,
    Placed,
    Refused(PlaceError),
    /// This Kition puts no command there.
    Off(Off),
    /// The same, and the command an earlier start put there could not be taken away: it still works.
    Left(Off, PlaceError),
}

static COMMAND: OnceLock<Arc<dyn BroughtCommand>> = OnceLock::new();

/// The command of the process that embeds the runtime. Registered once, before the runtime starts.
pub fn register_command(command: Arc<dyn BroughtCommand>) {
    if COMMAND.set(command).is_err() {
        tracing::warn!("the kition command was registered twice; the first stays");
    }
}

/// Finds an installed program by its name.
type Find = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct AppsState {
    auth: AuthConfig,
    /// The Kition home (`~/.kition`).
    home: PathBuf,
    /// The person's home folder, where Cursor keeps its settings.
    person: Option<PathBuf>,
    /// `None` in a build that brings no command.
    command: Option<Arc<dyn BroughtCommand>>,
    find: Find,
    /// Finds what typing a name in a terminal starts, as far as that can be told from here.
    typed: Find,
    /// What reads the person's PATH in a terminal, once it is known.
    shell: Arc<OnceLock<Shell>>,
    /// The file this Kition is started from.
    own: Option<PathBuf>,
}

impl FromRef<AppsState> for AuthConfig {
    fn from_ref(state: &AppsState) -> Self {
        state.auth.clone()
    }
}

impl AppsState {
    pub(crate) fn new(auth: AuthConfig, home: &Path) -> Self {
        Self {
            auth,
            home: home.to_path_buf(),
            person: std::env::home_dir(),
            command: COMMAND.get().cloned(),
            find: Arc::new(locate::find),
            typed: Arc::new(locate::find_typed),
            shell: Arc::default(),
            own: this_app(),
        }
    }

    fn state(&self) -> Value {
        let there = DesktopCommand::in_home(&self.home);
        let command = self.command.as_ref().map(|command| command.state());
        // What is left on the disk by a command that is turned off, or by an installed Kition while
        // this one is a build for development, is nothing this Kition offers.
        let brings = !matches!(
            command,
            None | Some(CommandState::Off(_) | CommandState::Left(..))
        );
        let version = there.works().filter(|_| brings);
        let entry = version.as_ref().map(|_| there.entry());
        let (state, off_by, problem) = match command {
            None | Some(CommandState::Off(Off::Build)) => ("absent", None, None),
            Some(CommandState::Off(off)) => ("off", by(off), None),
            Some(CommandState::Left(off, error)) => ("failed", by(off), Some(problem(&error))),
            Some(CommandState::Placing) => ("placing", None, None),
            Some(CommandState::Placed) if version.is_some() => ("placed", None, None),
            Some(CommandState::Placed) => {
                // What is there now is not what Kition put there and saw running.
                let changed = there.changed();
                let path = changed.clone().unwrap_or_else(|| there.entry());
                let problem = match there.refuses(&path) {
                    Some(error) => problem(&error),
                    None if changed.is_some() => {
                        let kept = text(&there.kept());
                        json!({ "kind": "changed", "path": text(&path), "also": kept, "why": null })
                    }
                    None => json!({ "kind": "gone", "path": text(&path), "why": null }),
                };
                ("failed", None, Some(problem))
            }
            Some(CommandState::Refused(error)) => ("failed", None, Some(problem(&error))),
        };
        let apps: Vec<Value> = APPS
            .into_iter()
            .filter(|(id, _)| self.is_here(id))
            .map(|(id, name)| {
                let line = entry.as_deref().map(|entry| line(entry, id, cfg!(windows)));
                json!({ "id": id, "name": name, "line": line, "used": self.used(id) })
            })
            .collect();
        let (typed, terminal) = self.terminal(version.as_deref());
        let mut state = json!({
            "command": {
                "state": state,
                "path": entry.as_deref().map(text),
                "version": version,
                "offBy": off_by,
                "problem": problem,
                "other": self.other().filter(|_| brings).as_deref().map(text),
            },
            "typed": typed,
            "terminal": terminal,
            "apps": apps,
        });
        if state["command"]["state"] != "absent" {
            state["inTerminal"] = self.in_terminal();
        }
        state
    }

    /// Whether new terminals find the command, the settings files that say so, and what a person adds
    /// themselves where Kition cannot.
    fn in_terminal(&self) -> Value {
        let terminal = self.shells();
        let state = match terminal.state() {
            InTerminal::Unasked => "unasked",
            InTerminal::On => "on",
            InTerminal::Off => "off",
            InTerminal::Unknown => "unknown",
        };
        json!({
            "state": state,
            "files": terminal.files().iter().map(|file| text(file)).collect::<Vec<_>>(),
            "byHand": terminal.by_hand(),
        })
    }

    /// The command in the person's terminals.
    fn shells(&self) -> Terminal {
        // A shell that did not answer is not waited for each time the page is read.
        let ask = || self.person.as_deref().and_then(person_shell);
        let shell = self.shell.get_or_init(|| ask().unwrap_or(Shell::Other));
        Terminal::new(&self.home, shell.clone())
    }

    /// New terminals find the command from now on, or do not; the state after it.
    fn set_in_terminal(&self, SetTerminal { enabled, first }: SetTerminal) -> AppResult<Value> {
        let now = self.state();
        let command = &now["command"];
        if command["state"] == "absent" || (enabled && command["path"].is_null()) {
            return Err(AppError::conflict("the kition command is not in place"));
        }
        let terminal = self.shells();
        let set = match (first, enabled) {
            (true, _) => terminal.answer_once(enabled),
            (false, true) => terminal.turn_on(),
            (false, false) => terminal.turn_off(),
        };
        set.map(|()| self.state())
            .map_err(|error| AppError::conflict(error.to_string()).with_data(problem(&error)))
    }

    /// Whether the app is on this computer: its program is, or, for Cursor, whose program in the
    /// terminal is optional, its settings folder, which is what `kition agent add` writes to.
    fn is_here(&self, id: &str) -> bool {
        let settings = || {
            let person = self.person.as_ref().filter(|_| id == "cursor");
            person.is_some_and(|person| person.join(".cursor").is_dir())
        };
        (self.find)(id).is_some() || settings()
    }

    /// When the app last used the command, which leaves a note then (kition-sdk, `kition mcp --app`).
    fn used(&self, id: &str) -> Option<i64> {
        let note = self.home.join("apps").join(format!("{id}.seen"));
        let note: Value = serde_json::from_str(&read_small(&note).ok()?).ok()?;
        // One of another app, or of a clock that was wrong, says nothing.
        note["seen"]
            .as_i64()
            .filter(|seen| note["format"] == 1 && note["app"] == id && (0..=now()).contains(seen))
    }

    fn other(&self) -> Option<PathBuf> {
        other_provider(&self.home, self.own.as_ref()?)
    }

    /// What typing `kition` in a terminal starts, and which it is unless it is the one Kition put in
    /// place: `none`, `own`, `other`, or `maybe` for one that is where a terminal may look, which
    /// depends on the terminal's settings.
    fn terminal(&self, placed: Option<&str>) -> (&'static str, Option<Value>) {
        // Something else in the command's folder may be somebody's own.
        let there = DesktopCommand::in_home(&self.home);
        let program = there.in_place().map(|version| there.program(&version));
        let own = [Some(there.entry()), program];
        let is_own = |path: &Path| {
            let mut own = own.iter().flatten();
            own.any(|own| path == own || real(path) == real(own))
        };
        // What this Kition was started with, or a login shell says, may be from before the last change.
        let new = self.shells().state();
        let gone = cfg!(windows) && matches!(new, InTerminal::Off | InTerminal::Unasked);
        let (typed, path) = match ((self.typed)("kition"), (self.find)("kition")) {
            (Some(path), _) if is_own(&path) => return (if gone { "none" } else { "own" }, None),
            (Some(path), _) => ("other", path),
            (None, Some(path)) if !is_own(&path) => ("maybe", path),
            _ if new == InTerminal::On && placed.is_some() => return ("own", None),
            _ => return ("none", None),
        };
        // It is another's program, and is not started to say its version.
        let npm = npm_version(&path);
        let version = npm.clone().or_else(|| kition_version(&path));
        let parsed = |version: Option<&str>| version.and_then(|text| Version::parse(text).ok());
        let older = matches!(
            (parsed(version.as_deref()), parsed(placed)),
            (Some(theirs), Some(ours)) if theirs < ours
        );
        let found = json!({ "path": text(&path), "version": version, "npm": npm.is_some(), "older": older });
        (typed, Some(found))
    }

    /// The state after `change`, off the runtime's threads.
    async fn changed(
        self,
        change: impl FnOnce(&dyn BroughtCommand) -> Result<CommandState, PlaceError> + Send + 'static,
    ) -> AppResult<Response> {
        let Some(command) = self.command.clone() else {
            return Err(AppError::conflict(
                "this build of Kition brings no kition command",
            ));
        };
        on_disk(move || change(command.as_ref()).map(|_| self.state()))
            .await?
            .map(ok)
            // The page says it in the person's language, by its kind.
            .map_err(|error| AppError::conflict(error.to_string()).with_data(problem(&error)))
    }
}

pub(crate) fn router(state: AppsState) -> Router {
    Router::new()
        .route("/apps", get(apps))
        .route("/apps/command/retry", post(retry))
        .route("/apps/command", put(set_command))
        .route("/apps/terminal", put(set_terminal))
        .with_state(state)
}

async fn apps(_: Window, State(state): State<AppsState>) -> AppResult<Response> {
    on_disk(move || state.state()).await.map(ok)
}

async fn retry(_: Window, State(state): State<AppsState>) -> AppResult<Response> {
    state.changed(|command| Ok(command.place())).await
}

#[derive(Deserialize)]
struct SetCommand {
    enabled: bool,
}

#[derive(Deserialize)]
struct SetTerminal {
    enabled: bool,
    /// The answer to Kition's question: one that was given before stays.
    #[serde(default)]
    first: bool,
}

async fn set_command(
    _: Window,
    State(state): State<AppsState>,
    JsonBody(wanted): JsonBody<SetCommand>,
) -> AppResult<Response> {
    state
        .changed(move |command| command.set_enabled(wanted.enabled))
        .await
}

async fn set_terminal(
    _: Window,
    State(state): State<AppsState>,
    JsonBody(wanted): JsonBody<SetTerminal>,
) -> AppResult<Response> {
    on_disk(move || state.set_in_terminal(wanted))
        .await?
        .map(ok)
}

/// What reads the PATH of `person` when they open a terminal; `None` when their shell does not say it.
fn person_shell(person: &Path) -> Option<Shell> {
    if cfg!(windows) {
        return Some(Shell::Windows(WINDOWS_KEY.into()));
    }
    let shell = locate::shell();
    let name = Path::new(&shell).file_name()?.to_str()?;
    Some(match name {
        "zsh" => {
            let folder = locate::zsh_folder(&shell).ok()?;
            Shell::Zsh(folder.unwrap_or_else(|| person.into()))
        }
        "bash" => Shell::Bash(person.into()),
        "fish" => {
            let settings = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
            let settings = settings.filter(|folder| folder.is_absolute());
            let settings = settings.unwrap_or_else(|| person.join(".config"));
            Shell::Fish(settings.join("fish"))
        }
        _ => Shell::Other,
    })
}

/// Who turned the command off.
fn by(off: Off) -> Option<&'static str> {
    match off {
        Off::Person => Some("person"),
        Off::Environment => Some("environment"),
        Off::Passing => Some("place"),
        Off::Build => None,
    }
}

/// Another installed Kition than the one at `own` that provides the command in the Kition home `home` now,
/// by the rules the command goes by: the one started last does.
pub(crate) fn other_provider(home: &Path, own: &Path) -> Option<PathBuf> {
    let provider = HostPins::read(&Home::at(home))?.executable;
    (real(&provider) != real(own)).then_some(provider)
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `path` with its links followed, for comparing.
pub(crate) fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn now() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}

fn problem(error: &PlaceError) -> Value {
    let told = |kind: &str, path: Option<&Path>, why: Option<&str>| json!({ "kind": kind, "path": path.map(text), "why": why });
    match error {
        PlaceError::NotWritten { path, why } => told("write", Some(path), Some(why)),
        PlaceError::NotRun { program, why } => told("run", Some(program), Some(why)),
        PlaceError::Silent { program } => told("silent", Some(program), None),
        PlaceError::Wrong { program, why } => told("wrong", Some(program), Some(why)),
        PlaceError::NotOurs { path } => told("theirs", Some(path), None),
        PlaceError::Edited { path } => told("edited", Some(path), None),
        PlaceError::Damaged { folder, told: also } => {
            let mut problem = told("damaged", Some(folder), None);
            problem["also"] = text(also).into();
            problem
        }
        // A command that was turned off meanwhile is there again at the next try.
        PlaceError::Busy | PlaceError::TurnedOff => told("busy", None, None),
    }
}

/// The version of a `kition` a Kition put in a home: the name of the folder the program is in.
fn kition_version(program: &Path) -> Option<String> {
    let real = real(program);
    let version = real.parent()?;
    let name = version.file_name()?.to_str()?;
    (version.parent()?.ends_with("desktop/bin") && Version::parse(name).is_ok())
        .then(|| name.to_owned())
}

/// The version of npm's `@kition/cli` when `program` is its `kition`: a link into the package, or on
/// Windows a script beside `node_modules`: npm makes `kition`, `kition.cmd` and `kition.ps1`. A program with
/// another end there, such as `kition.exe` or `kition.bat`, is somebody else's.
fn npm_version(program: &Path) -> Option<String> {
    let real = real(program);
    let beside = program
        .parent()?
        .join("node_modules")
        .join("@kition")
        .join("cli");
    let package = |folder: &Path| -> Option<String> {
        let package = read_small(&folder.join("package.json")).ok()?;
        let package: Value = serde_json::from_str(&package).ok()?;
        let version = package["version"].as_str()?;
        (package["name"] == "@kition/cli").then(|| version.to_owned())
    };
    real.ancestors()
        .skip(1)
        .take(4)
        .find_map(package)
        .or_else(|| {
            let script = program.extension().is_none_or(|kind| {
                let npms = |end: &&str| kind.eq_ignore_ascii_case(end);
                ["cmd", "ps1"].iter().any(npms)
            });
            script.then(|| package(&beside)).flatten()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::tests::installed_for;
    use crate::kit_programs::{host_pins, host_pins_file};
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use http_body_util::BodyExt;
    use kition_http::gate::Access;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::fs;
    use std::sync::Mutex;
    use tower::ServiceExt;

    fn good<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    /// A command whose attempts go as the test says: it is put in place as files, with what the
    /// command line is told (`command.rs` does both; its tests are there).
    struct Stand {
        command: DesktopCommand,
        /// `kits/host.json`.
        told: PathBuf,
        /// The Kition that is running.
        own: PathBuf,
        state: Mutex<CommandState>,
        /// How the next attempt goes.
        next: Mutex<CommandState>,
    }

    impl Stand {
        fn set(&self, state: CommandState) -> CommandState {
            let mut held = self.state.lock().unwrap_or_else(|error| panic!("{error}"));
            *held = state.clone();
            state
        }
    }

    impl BroughtCommand for Stand {
        fn state(&self) -> CommandState {
            let held = self.state.lock().unwrap_or_else(|error| panic!("{error}"));
            held.clone()
        }

        fn place(&self) -> CommandState {
            let next = self.next.lock().unwrap_or_else(|error| panic!("{error}"));
            if *next == CommandState::Placed {
                put(&self.command, "1.2.0");
                tell(&self.told, &self.own);
            }
            self.set(next.clone())
        }

        fn set_enabled(&self, enabled: bool) -> Result<CommandState, PlaceError> {
            if enabled {
                return Ok(self.place());
            }
            self.command.remove()?;
            Ok(self.set(CommandState::Off(Off::Person)))
        }
    }

    /// A command of `version` in place, as files that Kition put there.
    fn put(command: &DesktopCommand, version: &str) {
        let (program, entry) = (command.program(version), command.entry());
        good(fs::create_dir_all(program.parent().unwrap_or(&program)));
        good(fs::write(&program, "a program"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            good(fs::set_permissions(
                &program,
                fs::Permissions::from_mode(0o755),
            ));
            let _ = fs::remove_file(&entry);
            let link = Path::new(version).join("kition");
            good(std::os::unix::fs::symlink(link, &entry));
        }
        #[cfg(windows)]
        good(fs::write(&entry, "the entry"));
        good(fs::write(entry.with_file_name("current"), version));
        let home = entry.ancestors().nth(3).unwrap_or(&entry);
        let list = home.join("desktop").join("placed.json");
        if !list.is_file() {
            good(fs::write(&list, r#"{ "format": 1, "files": {} }"#));
        }
        for path in [&program, &entry, &entry.with_file_name("current")] {
            enlist(home, path);
        }
    }

    /// Kition's list of what it put in `home`, when there is one, has what is at `path`
    /// (`kition-command`, `ours.rs`).
    fn enlist(home: &Path, path: &Path) {
        let list = home.join("desktop").join("placed.json");
        let Ok(files) = fs::read_to_string(&list) else {
            return;
        };
        let mut files: Value = good(serde_json::from_str(&files));
        let is = match fs::read_link(path) {
            Ok(link) => format!("link {}", text(&link)),
            Err(_) => {
                let bytes = Sha256::digest(good(fs::read(path)));
                format!("sha256-{}", hex::encode(bytes))
            }
        };
        let name = text(path.strip_prefix(home).unwrap_or(path)).replace('\\', "/");
        // The programs have run for it.
        let ran = name.ends_with(&format!("/kition{}", std::env::consts::EXE_SUFFIX));
        files["files"][name] = json!({ "is": is, "ran": ran });
        good(fs::write(&list, files.to_string()));
    }

    /// What the Kition `app` tells the command line in the file `told`, as it writes it.
    fn tell(told: &Path, app: &Path) {
        good(fs::create_dir_all(told.parent().unwrap_or(told)));
        let kits = host_pins(&[], "1.2.0", app);
        assert!(kits["host"].is_string() && kits["version"] == "1.2.0");
        good(fs::write(told, kits.to_string()));
        enlist(told.ancestors().nth(2).unwrap_or(told), told);
    }

    struct Desk {
        folder: tempfile::TempDir,
        stand: Arc<Stand>,
        state: AppsState,
    }

    impl Desk {
        /// A computer where `programs` are installed, by name, with a Kition whose command is `state`.
        fn new(state: CommandState, programs: &[(&str, PathBuf)]) -> Self {
            Self::at(good(tempfile::tempdir()), state, programs)
        }

        fn at(
            folder: tempfile::TempDir,
            state: CommandState,
            programs: &[(&str, PathBuf)],
        ) -> Self {
            let person = folder.path().join("Ana Li");
            let home = person.join(".kition");
            let own = folder.path().join("Kition");
            good(fs::create_dir_all(&person));
            good(fs::write(&own, "Kition"));
            let stand = Arc::new(Stand {
                command: DesktopCommand::in_home(&home),
                told: host_pins_file(&home),
                own: own.clone(),
                state: Mutex::new(state),
                next: Mutex::new(CommandState::Placed),
            });
            let programs: HashMap<String, PathBuf> = programs
                .iter()
                .map(|(name, path)| ((*name).to_owned(), path.clone()))
                .collect();
            let find: Find = Arc::new(move |name| programs.get(name).cloned());
            let state = AppsState {
                auth: AuthConfig {
                    db: good(kition_store::Db::open_in_memory()),
                },
                home,
                person: Some(person),
                command: Some(stand.clone()),
                typed: find.clone(),
                find,
                shell: Arc::new(Shell::Other.into()),
                own: Some(own),
            };
            Self {
                folder,
                stand,
                state,
            }
        }

        async fn ask(
            &self,
            access: Option<Access>,
            method: Method,
            path: &str,
            body: &Value,
        ) -> (StatusCode, Value) {
            let mut request = good(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string())),
            );
            if let Some(access) = access {
                request.extensions_mut().insert(access);
            }
            let answer = good(router(self.state.clone()).oneshot(request).await);
            let status = answer.status();
            let bytes = good(answer.into_body().collect().await).to_bytes();
            let answer: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            (status, answer["data"].clone())
        }

        /// The state after a request of Kition's own window, as the contract has it.
        async fn window(&self, method: Method, path: &str, body: Value) -> Value {
            let (status, state) = self.ask(Some(Access::Token), method, path, &body).await;
            assert_eq!(status, StatusCode::OK, "{state}");
            let schema: Value = good(serde_json::from_str(include_str!(
                "../../../contracts/runtime/apps.schema.json"
            )));
            let validator = good(jsonschema::validator_for(&schema));
            let errors: Vec<String> = validator
                .iter_errors(&state)
                .map(|error| format!("{error} at {}", error.instance_path()))
                .collect();
            assert!(errors.is_empty(), "{errors:?}\n{state}");
            state
        }

        async fn look(&self) -> Value {
            self.window(Method::GET, "/apps", Value::Null).await
        }
    }

    fn refused(desk: &Desk) -> CommandState {
        CommandState::Refused(PlaceError::NotRun {
            program: desk.stand.command.program("1.2.0"),
            why: "blocked by group policy".into(),
        })
    }

    #[tokio::test]
    async fn the_apps_on_this_computer_are_listed_with_the_line_that_connects_each() {
        let desk = Desk::new(
            CommandState::Placed,
            &[
                ("claude", "/opt/claude".into()),
                ("cursor", "/opt/cursor".into()),
            ],
        );
        put(&desk.stand.command, "1.2.0");
        let entry = desk.stand.command.entry();
        let state = desk.look().await;
        assert_eq!(state["command"]["state"], "placed");
        assert_eq!(state["command"]["path"], text(&entry));
        assert_eq!(state["command"]["version"], "1.2.0");
        assert_eq!(state["terminal"], Value::Null);
        let named = |id: &str, name: &str| json!({ "id": id, "name": name, "line": line(&entry, id, cfg!(windows)), "used": null });
        assert_eq!(
            state["apps"],
            json!([named("claude", "Claude Code"), named("cursor", "Cursor")])
        );

        // Cursor used the command; a note that is not one is no use.
        let notes = desk.state.home.join("apps");
        good(fs::create_dir_all(&notes));
        let note = json!({ "format": 1, "app": "cursor", "seen": 1_766_700_000_000_i64, "version": "1.2.0" });
        good(fs::write(notes.join("cursor.seen"), note.to_string()));
        good(fs::write(notes.join("claude.seen"), "half a no"));
        let state = desk.look().await;
        assert_eq!(state["apps"][0]["used"], Value::Null);
        assert_eq!(state["apps"][1]["used"], 1_766_700_000_000_i64);

        // A note of another app, and one of a time that has not come.
        good(fs::write(notes.join("claude.seen"), note.to_string()));
        let later =
            json!({ "format": 1, "app": "cursor", "seen": now() + 3_600_000, "version": "1.2.0" });
        good(fs::write(notes.join("cursor.seen"), later.to_string()));
        let state = desk.look().await;
        assert_eq!(state["apps"][0]["used"], Value::Null);
        assert_eq!(state["apps"][1]["used"], Value::Null);
    }

    #[tokio::test]
    async fn cursor_is_found_by_its_settings_folder() {
        let desk = Desk::new(CommandState::Placed, &[]);
        assert_eq!(desk.look().await["apps"], json!([]));
        good(fs::create_dir_all(
            desk.folder.path().join("Ana Li").join(".cursor"),
        ));
        assert_eq!(desk.look().await["apps"][0]["id"], "cursor");
    }

    #[test]
    fn the_line_starts_the_command_in_the_terminals_of_the_system() {
        let words = "agent add cursor --scope user --app cursor";
        let unix = |path: &str| line(Path::new(path), "cursor", false);
        assert_eq!(
            unix("/home/ana/.kition/desktop/bin/kition"),
            format!("/home/ana/.kition/desktop/bin/kition {words}")
        );
        assert_eq!(
            unix("/Users/Ana Li/.kition/desktop/bin/kition"),
            format!("'/Users/Ana Li/.kition/desktop/bin/kition' {words}")
        );
        assert_eq!(
            unix("/home/o'neil/$x/kition"),
            format!(r"'/home/o'\''neil/$x/kition' {words}")
        );
        let windows = |path: &str| line(Path::new(path), "cursor", true);
        assert_eq!(
            windows(r"C:\Users\王芳\.kition\desktop\bin\kition.exe"),
            format!(r"C:\Users\王芳\.kition\desktop\bin\kition.exe {words}")
        );
        assert_eq!(
            windows(r"C:\Users\Ana O'Neil\.kition\desktop\bin\kition.exe"),
            format!(
                r#"powershell -NoProfile -Command "& 'C:\Users\Ana O''Neil\.kition\desktop\bin\kition.exe' {words}""#
            )
        );
    }

    #[tokio::test]
    async fn a_command_that_was_refused_says_why_and_can_be_tried_again() {
        let desk = Desk::new(CommandState::Placing, &[("codex", "/opt/codex".into())]);
        assert_eq!(desk.look().await["command"]["state"], "placing");
        desk.stand.set(refused(&desk));
        let state = desk.look().await;
        let program = text(&desk.stand.command.program("1.2.0"));
        assert_eq!(state["command"]["state"], "failed");
        assert_eq!(state["command"]["path"], Value::Null);
        assert_eq!(
            state["command"]["problem"],
            json!({ "kind": "run", "path": program, "why": "blocked by group policy" })
        );
        assert_eq!(state["apps"][0]["line"], Value::Null);

        // An older command still works: so do the lines.
        put(&desk.stand.command, "1.1.0");
        let state = desk.look().await;
        assert_eq!(state["command"]["state"], "failed");
        assert_eq!(state["command"]["version"], "1.1.0");
        assert!(state["apps"][0]["line"].is_string());

        let state = desk
            .window(Method::POST, "/apps/command/retry", Value::Null)
            .await;
        assert_eq!(state["command"]["state"], "placed");
        assert_eq!(state["command"]["version"], "1.2.0");
        assert_eq!(state["command"]["problem"], Value::Null);

        // Something deleted it since.
        good(fs::remove_file(desk.stand.command.program("1.2.0")));
        let state = desk.look().await;
        assert_eq!(state["command"]["problem"]["kind"], "gone");
        assert_eq!(state["command"]["path"], Value::Null);
    }

    #[tokio::test]
    async fn the_command_is_turned_off_and_on() {
        let desk = Desk::new(CommandState::Placed, &[]);
        desk.stand.place();
        let told = host_pins_file(&desk.state.home);
        assert!(told.is_file());

        let set = |enabled: bool| {
            desk.window(Method::PUT, "/apps/command", json!({ "enabled": enabled }))
        };
        let state = set(false).await;
        assert_eq!(state["command"]["state"], "off");
        assert_eq!(state["command"]["offBy"], "person");
        assert_eq!(state["command"]["path"], Value::Null);
        assert!(!told.exists());

        let state = set(true).await;
        assert_eq!(state["command"]["state"], "placed");
        assert!(told.is_file());

        desk.stand.set(CommandState::Off(Off::Environment));
        assert_eq!(desk.look().await["command"]["offBy"], "environment");
    }

    /// A terminal finds the command once the person said so; the switch of the AI apps' command is another.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_command_is_put_in_new_terminals_and_taken_out() {
        let mut desk = Desk::new(CommandState::Placed, &[]);
        let person = desk.folder.path().join("Ana Li");
        desk.state.shell = Arc::new(Shell::Zsh(person.clone()).into());
        let file = person.join(".zshrc");

        // There is no command to find yet.
        let on = json!({ "enabled": true });
        let set = desk.ask(Some(Access::Token), Method::PUT, "/apps/terminal", &on);
        assert_eq!(set.await.0, StatusCode::CONFLICT);
        assert!(!file.exists());
        put(&desk.stand.command, "1.2.0");
        let state = desk.look().await;
        assert_eq!(
            (&state["typed"], &state["inTerminal"]["state"]),
            (&json!("none"), &json!("unasked"))
        );
        assert_eq!(state["inTerminal"]["files"], json!([text(&file)]));

        let state = desk.window(Method::PUT, "/apps/terminal", on.clone()).await;
        assert_eq!(
            (&state["typed"], &state["inTerminal"]["state"]),
            (&json!("own"), &json!("on"))
        );
        let line = state["inTerminal"]["byHand"].as_str().unwrap_or_default();
        assert!(good(fs::read_to_string(&file)).contains(line), "{line}");

        let state = desk
            .window(Method::PUT, "/apps/terminal", json!({ "enabled": false }))
            .await;
        assert_eq!(
            (&state["typed"], &state["inTerminal"]["state"]),
            (&json!("none"), &json!("off"))
        );
        assert_eq!(state["command"]["state"], "placed");
        assert!(desk.stand.command.entry().exists());

        // The system does not let the file be changed.
        good(std::os::unix::fs::symlink("/dev/null", &file));
        let (status, problem) = desk
            .ask(Some(Access::Token), Method::PUT, "/apps/terminal", &on)
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            (&problem["kind"], &problem["path"]),
            (&json!("write"), &json!(text(&file)))
        );
    }

    /// Another `kition` that a terminal finds stays the one that is named.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_kition_of_the_person_comes_before_the_one_in_new_terminals() {
        let mut desk = Desk::new(
            CommandState::Placed,
            &[("kition", "/opt/npm/kition".into())],
        );
        let person = desk.folder.path().join("Ana Li");
        desk.state.shell = Arc::new(Shell::Zsh(person).into());
        put(&desk.stand.command, "1.2.0");
        let on = json!({ "enabled": true });
        let state = desk.window(Method::PUT, "/apps/terminal", on).await;
        assert_eq!(state["inTerminal"]["state"], "on");
        assert_eq!(
            (&state["typed"], &state["terminal"]["path"]),
            (&json!("other"), &json!("/opt/npm/kition"))
        );
    }

    #[tokio::test]
    async fn a_build_without_the_command_says_so() {
        let mut desk = Desk::new(CommandState::Off(Off::Build), &[]);
        let state = desk.look().await;
        assert_eq!(state["command"]["state"], "absent");
        assert_eq!(state.get("inTerminal"), None);
        desk.state.command = None;
        assert_eq!(desk.look().await["command"]["state"], "absent");
        let (status, _) = desk
            .ask(
                Some(Access::Token),
                Method::POST,
                "/apps/command/retry",
                &Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn another_kition_that_provides_the_command_is_named() {
        let desk = Desk::new(CommandState::Placed, &[]);
        desk.stand.place();
        assert_eq!(desk.look().await["command"]["other"], Value::Null);

        let other = desk.folder.path().join("Kition Beta");
        tell(&desk.stand.told, &other);
        // Uninstalled since.
        assert_eq!(desk.look().await["command"]["other"], Value::Null);
        good(fs::write(&other, "Kition"));
        assert_eq!(desk.look().await["command"]["other"], text(&other));
        // A file of another form names nobody.
        let told = json!({ "format": 2, "executable": text(&other), "kits": {} });
        good(fs::write(&desk.stand.told, told.to_string()));
        assert_eq!(desk.look().await["command"]["other"], Value::Null);
    }

    /// Files a command that is turned off left behind, or an installed Kition put there while this is
    /// a build for development, are not offered.
    #[tokio::test]
    async fn a_command_that_is_not_this_kitions_to_give_has_no_path_and_no_line() {
        let programs = [("codex", PathBuf::from("/opt/codex"))];
        for off in [Off::Person, Off::Environment, Off::Build] {
            let desk = Desk::new(CommandState::Off(off), &programs);
            put(&desk.stand.command, "1.2.0");
            let other = desk.folder.path().join("Kition Beta");
            good(fs::write(&other, "Kition"));
            tell(&desk.stand.told, &other);
            let state = desk.look().await;
            for absent in ["path", "version", "other"] {
                assert_eq!(state["command"][absent], Value::Null, "{off:?} {absent}");
            }
            assert_eq!(state["apps"][0]["line"], Value::Null, "{off:?}");
        }
    }

    /// The command as Kition itself puts it there and takes it away (`command.rs`): what the system
    /// does not let go is an error, and nothing of the command went.
    #[tokio::test]
    async fn a_command_that_cannot_be_taken_away_says_why() {
        let mut desk = Desk::new(CommandState::Off(Off::Build), &[]);
        let there = desk.stand.command.clone();
        let real = installed_for(&desk.state.home, desk.folder.path(), false, |_| None);
        desk.state.command = Some(Arc::new(real));
        let starts = if cfg!(windows) {
            there.entry().with_file_name("current")
        } else {
            there.entry()
        };
        let told = desk.stand.told.clone();
        let off = json!({ "enabled": false });
        for stuck in [&starts, &told] {
            put(&there, "1.2.0");
            tell(&told, &desk.stand.own);
            assert_eq!(desk.look().await["command"]["state"], "placed");
            // A folder with something in it is no file to delete.
            good(fs::remove_file(stuck));
            good(fs::create_dir_all(stuck.join("a folder")));
            let before = desk.look().await;
            let token = Some(Access::Token);
            let (status, problem) = desk.ask(token, Method::PUT, "/apps/command", &off).await;
            assert_eq!(status, StatusCode::CONFLICT, "{stuck:?}");
            assert_eq!(problem["kind"], "write", "{stuck:?}");
            assert_eq!(problem["path"], text(stuck), "{stuck:?}");
            assert_eq!(desk.look().await, before, "{stuck:?}");
            assert!(starts.exists() && told.exists(), "{stuck:?}");
            assert!(there.program("1.2.0").is_file(), "{stuck:?}");

            good(fs::remove_dir_all(stuck));
            let state = desk.window(Method::PUT, "/apps/command", off.clone());
            assert_eq!(state.await["command"]["state"], "off", "{stuck:?}");
            assert!(!there.is_left(), "{stuck:?}");
            good(there.turn_on());
        }
    }

    /// A Kition that starts to have no command, and could not take an earlier start's away.
    #[tokio::test]
    async fn a_command_that_stays_although_it_is_off_is_a_failure() {
        for (off, by) in [(Off::Person, "person"), (Off::Environment, "environment")] {
            let desk = Desk::new(CommandState::Placed, &[("codex", "/opt/codex".into())]);
            desk.stand.place();
            let error = PlaceError::NotWritten {
                path: desk.stand.told.clone(),
                why: "access is denied".into(),
            };
            desk.stand.set(CommandState::Left(off, error));
            let state = desk.look().await;
            assert_eq!(state["command"]["state"], "failed");
            assert_eq!(state["command"]["offBy"], by);
            assert_eq!(
                state["command"]["problem"],
                json!({ "kind": "write", "path": text(&desk.stand.told), "why": "access is denied" })
            );
            assert_eq!(state["command"]["path"], Value::Null);
            assert_eq!(state["apps"][0]["line"], Value::Null);
        }
    }

    /// npm's `kition` as npm installs it, at `version`: what a terminal finds.
    fn npm_kition(folder: &Path, version: &str) -> PathBuf {
        let (package, found) = if cfg!(windows) {
            (folder.join("node_modules"), folder.join("kition.cmd"))
        } else {
            (
                folder.join("lib").join("node_modules"),
                folder.join("bin").join("kition"),
            )
        };
        let package = package.join("@kition").join("cli");
        good(fs::create_dir_all(package.join("dist")));
        let manifest = json!({ "name": "@kition/cli", "version": version });
        good(fs::write(
            package.join("package.json"),
            manifest.to_string(),
        ));
        good(fs::write(package.join("dist").join("cli.js"), "//"));
        good(fs::create_dir_all(found.parent().unwrap_or(folder)));
        #[cfg(unix)]
        good(std::os::unix::fs::symlink(
            package.join("dist").join("cli.js"),
            &found,
        ));
        #[cfg(windows)]
        good(fs::write(&found, "@rem npm's"));
        found
    }

    #[tokio::test]
    async fn the_kition_a_terminal_finds_is_named_unless_it_is_ours() {
        for (version, older) in [("1.1.0", true), ("1.3.0", false)] {
            let folder = good(tempfile::tempdir());
            let found = npm_kition(&folder.path().join("npm"), version);
            let desk = Desk::at(folder, CommandState::Placed, &[("kition", found.clone())]);
            put(&desk.stand.command, "1.2.0");
            assert_eq!(
                desk.look().await["terminal"],
                json!({ "path": text(&found), "version": version, "npm": true, "older": older })
            );
        }
        // One that is no program: it is named without a version.
        let folder = good(tempfile::tempdir());
        let found = folder.path().join("kition");
        good(fs::write(&found, "not a program"));
        let desk = Desk::at(folder, CommandState::Placed, &[("kition", found.clone())]);
        assert_eq!(
            desk.look().await["terminal"],
            json!({ "path": text(&found), "version": null, "npm": false, "older": false })
        );
        // The folder of Kition's own command is on the PATH.
        let folder = good(tempfile::tempdir());
        let own = DesktopCommand::in_home(folder.path().join("Ana Li").join(".kition"));
        let desk = Desk::at(folder, CommandState::Placed, &[("kition", own.entry())]);
        put(&own, "1.2.0");
        let state = desk.look().await;
        assert_eq!(state["terminal"], Value::Null);
        assert_eq!(state["typed"], "own");
    }

    /// On Windows npm's `kition.cmd` and a `kition.exe` may be in one folder: npm's version is the
    /// script's, not the program's.
    #[test]
    fn npms_version_is_not_given_to_a_program_beside_it() {
        let folder = good(tempfile::tempdir());
        let package = folder.path().join("node_modules").join("@kition/cli");
        good(fs::create_dir_all(&package));
        let manifest = json!({ "name": "@kition/cli", "version": "1.2.0" });
        good(fs::write(
            package.join("package.json"),
            manifest.to_string(),
        ));
        for (name, version) in [
            ("kition.cmd", Some("1.2.0")),
            ("kition", Some("1.2.0")),
            ("kition.exe", None),
            ("kition.ps1", Some("1.2.0")),
            ("kition.CMD", Some("1.2.0")),
            ("kition.bat", None),
            ("kition.com", None),
        ] {
            let program = folder.path().join(name);
            good(fs::write(&program, "a program"));
            assert_eq!(npm_version(&program).as_deref(), version, "{name}");
        }
    }

    /// What typing `kition` starts, told apart: nothing, another one, or one that only some terminals
    /// find. Another's program is not started to say its version.
    #[tokio::test]
    async fn what_a_terminal_finds_is_told_apart() {
        let desk = Desk::new(CommandState::Placed, &[]);
        assert_eq!(desk.look().await["typed"], "none");

        let folder = good(tempfile::tempdir());
        // Another home's command.
        let other = DesktopCommand::in_home(folder.path().join("other"));
        put(&other, "1.1.0");
        let mut desk = Desk::at(folder, CommandState::Placed, &[("kition", other.entry())]);
        put(&desk.stand.command, "1.2.0");
        let found = json!({ "path": text(&other.entry()), "npm": false });
        let state = desk.look().await;
        assert_eq!(state["typed"], "other");
        assert_eq!(state["terminal"]["path"], found["path"]);
        assert_eq!(state["terminal"]["npm"], found["npm"]);
        if cfg!(unix) {
            assert_eq!(state["terminal"]["version"], "1.1.0");
            assert_eq!(state["terminal"]["older"], true);
        }
        desk.state.typed = Arc::new(|_: &str| None);
        let state = desk.look().await;
        assert_eq!(state["typed"], "maybe");
        assert_eq!(state["terminal"]["path"], found["path"]);
    }

    /// A program of a person's own in the folder of Kition's command is another one.
    #[tokio::test]
    async fn another_program_beside_the_command_is_not_kitions() {
        let folder = good(tempfile::tempdir());
        let own = DesktopCommand::in_home(folder.path().join("Ana Li").join(".kition"));
        put(&own, "1.2.0");
        let mine = own.entry().with_file_name("kition.cmd");
        good(fs::write(&mine, "a person's own"));
        let desk = Desk::at(folder, CommandState::Placed, &[("kition", mine.clone())]);
        let state = desk.look().await;
        assert_eq!(state["typed"], "other");
        assert_eq!(state["terminal"]["path"], text(&mine));
        assert_eq!(state["terminal"]["version"], Value::Null);
    }

    /// The program was replaced since Kition saw it running: no path and no line is given, and the reason
    /// is told.
    #[tokio::test]
    async fn a_command_that_is_not_the_one_that_ran_is_not_given() {
        let desk = Desk::new(CommandState::Placed, &[("codex", "/opt/codex".into())]);
        put(&desk.stand.command, "1.2.0");
        assert_eq!(desk.look().await["command"]["state"], "placed");
        let program = desk.stand.command.program("1.2.0");
        good(fs::write(&program, "somebody's program"));
        let state = desk.look().await;
        assert_eq!(state["command"]["state"], "failed");
        assert_eq!(state["command"]["path"], Value::Null);
        let kept = text(&desk.stand.command.kept());
        assert_eq!(
            state["command"]["problem"],
            json!({ "kind": "changed", "path": text(&program), "also": kept, "why": null })
        );
        assert_eq!(state["apps"][0]["line"], Value::Null);
    }

    /// Where Kition has a link, a person's own program stays: a new try is not said to replace it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_program_in_the_place_of_the_link_is_the_persons() {
        let desk = Desk::new(CommandState::Placed, &[]);
        put(&desk.stand.command, "1.2.0");
        let entry = desk.stand.command.entry();
        good(fs::remove_file(&entry));
        good(fs::write(&entry, "a person's own"));
        let state = desk.look().await;
        assert_eq!(
            state["command"]["problem"],
            json!({ "kind": "theirs", "path": text(&entry), "why": null })
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reading_the_page_starts_no_program() {
        use std::os::unix::fs::PermissionsExt;
        let folder = good(tempfile::tempdir());
        let (found, ran) = (folder.path().join("kition"), folder.path().join("ran"));
        good(fs::write(
            &found,
            format!("#!/bin/sh\ntouch '{}'\necho kition 1.0.0\n", ran.display()),
        ));
        good(fs::set_permissions(
            &found,
            fs::Permissions::from_mode(0o755),
        ));
        let desk = Desk::at(folder, CommandState::Placed, &[("kition", found)]);
        assert_eq!(desk.look().await["terminal"]["version"], Value::Null);
        assert!(!ran.exists());
    }

    /// The computer's reason for a refusal is told by its kind.
    #[tokio::test]
    async fn a_refusal_is_told_by_its_kind() {
        let desk = Desk::new(CommandState::Placing, &[]);
        let program = desk.stand.command.program("1.2.0");
        let why = || "why".to_owned();
        for (error, kind) in [
            (
                PlaceError::NotWritten {
                    path: program.clone(),
                    why: why(),
                },
                "write",
            ),
            (
                PlaceError::Silent {
                    program: program.clone(),
                },
                "silent",
            ),
            (
                PlaceError::Wrong {
                    program: program.clone(),
                    why: why(),
                },
                "wrong",
            ),
            (
                PlaceError::NotOurs {
                    path: program.clone(),
                },
                "theirs",
            ),
            (PlaceError::Busy, "busy"),
        ] {
            desk.stand.set(CommandState::Refused(error));
            assert_eq!(desk.look().await["command"]["problem"]["kind"], kind);
        }

        // Kition begins again when both of these are gone.
        let (folder, told) = (desk.state.home.join("desktop"), &desk.stand.told);
        let problem =
            json!({ "kind": "damaged", "path": text(&folder), "also": text(told), "why": null });
        desk.stand.set(CommandState::Refused(PlaceError::Damaged {
            folder,
            told: told.clone(),
        }));
        assert_eq!(desk.look().await["command"]["problem"], problem);
    }

    #[tokio::test]
    async fn only_the_window_asks_for_the_apps() {
        let desk = Desk::new(CommandState::Placed, &[]);
        put(&desk.stand.command, "1.2.0");
        for access in [None, Some(Access::Scoped), Some(Access::Open)] {
            for (method, path) in [
                (Method::GET, "/apps"),
                (Method::POST, "/apps/command/retry"),
                (Method::PUT, "/apps/command"),
            ] {
                let (status, _) = desk
                    .ask(access, method.clone(), path, &json!({ "enabled": false }))
                    .await;
                assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
            }
        }
        assert_eq!(desk.stand.command.in_place().as_deref(), Some("1.2.0"));
    }
}
