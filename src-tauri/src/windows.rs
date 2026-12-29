//! Every window of Kition. One process has them all, each with a runtime, a workspace and a data
//! folder of its own (`desktop.rs`); what they share is in [`Shared`]. A command finds the window
//! whose page calls it through [`Here`], never one window of the whole app.
//!
//! A workspace is open in one window at most, and so is a data folder: [`Windows::claim_workspace`]
//! and [`Windows::claim_profile`] say who has one, from before its runtime starts until everything
//! that writes for it has ended. The store lock in a workspace tells processes apart, not two
//! windows of one, and two runtimes on one data folder would write over each other.

use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use tauri::ipc::{CommandArg, CommandItem, InvokeError};
use tauri::{Manager, Runtime};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::desktop::{Desktop, Halted, MAIN_WINDOW, Shared};
use crate::workspace::safety::lexical_resolve;

/// How long Kition waits, before it ends, for what still works in it once no file is being saved.
const ENDS_WITHIN: Duration = Duration::from_secs(15);

/// The workspaces and the data folders that are taken, each by the label of its window.
#[derive(Default)]
struct Claims {
    workspaces: HashMap<PathBuf, String>,
    profiles: HashMap<PathBuf, String>,
}

/// Whether a workspace is the window's that asked for it, or which window has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    Taken,
    HeldBy(String),
}

pub struct Windows {
    pub shared: Arc<Shared>,
    /// Where every window logs.
    pub logs_dir: PathBuf,
    /// The number of the last window but the first.
    last: AtomicU64,
    open: RwLock<Vec<Arc<Desktop>>>,
    /// The windows that closed and have not ended yet.
    closing: Mutex<Vec<Arc<Desktop>>>,
    /// The windows that are on the screen, by label, the one last in front first.
    used: Mutex<Vec<String>>,
    claims: Mutex<Claims>,
    /// Counts what changed: a window opened or closed, a claim ended.
    changes: watch::Sender<u64>,
}

/// `path` as one spelling: its real place on the disk, links followed. Of one that is not there, the
/// folders that are.
pub fn real(path: &Path) -> PathBuf {
    let plain = lexical_resolve(path);
    let mut there = Some(plain.as_path());
    while let Some(folder) = there {
        if let Ok(place) = std::fs::canonicalize(folder) {
            let rest = plain.strip_prefix(folder).unwrap_or(Path::new(""));
            return if rest.as_os_str().is_empty() {
                place
            } else {
                place.join(rest)
            };
        }
        there = folder.parent();
    }
    plain
}

impl Windows {
    /// Kition with its first window's `main`, which has its claims from the start.
    pub fn new(shared: Arc<Shared>, main: Arc<Desktop>) -> Self {
        let windows = Self {
            shared,
            logs_dir: main.env().logs_dir,
            last: AtomicU64::new(0),
            open: RwLock::default(),
            closing: Mutex::default(),
            used: Mutex::default(),
            claims: Mutex::default(),
            changes: watch::Sender::new(0),
        };
        windows.claim_profile(&main.env().data_dir, &main.label);
        windows.add(main);
        windows
    }

    fn claims(&self) -> MutexGuard<'_, Claims> {
        self.claims.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn used(&self) -> MutexGuard<'_, Vec<String>> {
        self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn closing(&self) -> MutexGuard<'_, Vec<Arc<Desktop>>> {
        self.closing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changed(&self) {
        self.changes.send_modify(|count| *count += 1);
    }

    /// The changes from now on: a window opened or closed, a claim ended.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// The name of the next window. It says nothing of what the window shows.
    pub fn next_label(&self) -> String {
        format!(
            "workspace-{}",
            self.last.fetch_add(1, Ordering::Relaxed) + 1
        )
    }

    /// Every window Kition has.
    pub fn all(&self) -> Vec<Arc<Desktop>> {
        self.open
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The window `label`, unless it is closing.
    pub fn of(&self, label: &str) -> Option<Arc<Desktop>> {
        self.all()
            .into_iter()
            .find(|desktop| desktop.label == label)
    }

    /// From now on `desktop` is one of the windows.
    pub fn add(&self, desktop: Arc<Desktop>) {
        self.open
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(desktop);
        self.changed();
    }

    /// The window `label` is no longer one of the windows; its claims go on until it has ended.
    pub fn remove(&self, label: &str) -> Option<Arc<Desktop>> {
        self.off_screen(label);
        let mut open = self.open.write().unwrap_or_else(PoisonError::into_inner);
        let at = open.iter().position(|desktop| desktop.label == label)?;
        let desktop = open.remove(at);
        self.closing().push(Arc::clone(&desktop));
        Some(desktop)
    }

    /// Waits until no window saves a file any more, for a while; whether it came to that.
    pub async fn saves_end(&self) -> bool {
        let mut waits = JoinSet::new();
        let closing = self.closing().clone();
        for desktop in self.all().into_iter().chain(closing) {
            waits.spawn(async move { desktop.saves_end().await });
        }
        let mut ended = true;
        while let Some(done) = waits.join_next().await {
            ended &= done.unwrap_or(false);
        }
        ended
    }

    /// Ends all that works for the windows, also for those that opened or closed a moment ago, for a
    /// while: Kition ends then in any case. The pages' writes wait until the answer is dropped.
    pub async fn all_end(&self) -> Vec<Halted> {
        let (mut asked, mut halted) = (Vec::new(), Vec::new());
        let ended = tokio::time::timeout(ENDS_WITHIN, async {
            // Again for a window that was only opening.
            for _ in 0..2 {
                let mut halts = JoinSet::new();
                for desktop in self.all() {
                    if !asked.contains(&desktop.label) {
                        asked.push(desktop.label.clone());
                        halts.spawn(async move { desktop.halt().await });
                    }
                }
                while let Some(done) = halts.join_next().await {
                    halted.extend(done.ok());
                }
                self.closed_ones_end().await;
            }
        });
        if ended.await.is_err() {
            tracing::warn!("Kition ends while something in it still works");
        }
        halted
    }

    /// Waits until every window that closed has ended: nothing writes for it any more.
    pub async fn closed_ones_end(&self) {
        let mut changes = self.changes();
        loop {
            changes.mark_unchanged();
            let open: Vec<String> = self
                .all()
                .iter()
                .map(|window| window.label.clone())
                .collect();
            let ends = {
                let claims = self.claims();
                let mut holders = claims.workspaces.values().chain(claims.profiles.values());
                holders.all(|holder| open.contains(holder))
            };
            if ends || changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// The window `label` is on the screen and in front of the others.
    pub fn in_front(&self, label: &str) {
        let mut used = self.used();
        used.retain(|other| other != label);
        used.insert(0, label.to_owned());
    }

    /// The window `label` is no longer on the screen.
    pub fn off_screen(&self, label: &str) {
        self.used().retain(|other| other != label);
    }

    /// The windows on the screen, the one last in front first.
    pub fn on_screen(&self) -> Vec<Arc<Desktop>> {
        let used = self.used().clone();
        used.iter().filter_map(|label| self.of(label)).collect()
    }

    /// The window last in front, or `main` when none is on the screen.
    pub fn front(&self) -> Option<Arc<Desktop>> {
        self.on_screen()
            .into_iter()
            .next()
            .or_else(|| self.of(MAIN_WINDOW))
    }

    /// The window that shows `workspace`.
    pub fn showing(&self, workspace: &Path) -> Option<Arc<Desktop>> {
        let workspace = real(workspace);
        self.all().into_iter().find(|desktop| {
            !desktop.active_workspace().is_empty() && real(&desktop.workspace_root()) == workspace
        })
    }

    /// The window whose workspace has `file` in it; of two, one in the other, the inner one's.
    pub fn holding(&self, file: &Path) -> Option<Arc<Desktop>> {
        let file = real(file);
        self.all()
            .into_iter()
            .filter(|desktop| !desktop.active_workspace().is_empty())
            .map(|desktop| (real(&desktop.workspace_root()), desktop))
            .filter(|(root, _)| file.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())
            .map(|(_, desktop)| desktop)
    }

    /// Takes `workspace` for the window `label`, unless another window has it.
    pub fn claim_workspace(&self, workspace: &Path, label: &str) -> Claim {
        let mut claims = self.claims();
        let holder = claims
            .workspaces
            .entry(real(workspace))
            .or_insert_with(|| label.to_owned());
        if holder == label {
            Claim::Taken
        } else {
            Claim::HeldBy(holder.clone())
        }
    }

    /// The window `label` no longer has `workspace`.
    pub fn release_workspace(&self, workspace: &Path, label: &str) {
        self.claims()
            .workspaces
            .retain(|path, holder| holder != label || *path != real(workspace));
        self.changed();
    }

    /// Takes the data folder `usual` for the window `label`, or the first of `usual-2`, `usual-3`…
    /// that no window has: the one whose workspace `usual` was made for may show another by now.
    pub fn claim_profile(&self, usual: &Path, label: &str) -> PathBuf {
        let mut claims = self.claims();
        let mut number = 1;
        loop {
            let folder = if number == 1 {
                usual.to_path_buf()
            } else {
                let mut name = usual.file_name().unwrap_or_default().to_os_string();
                name.push(format!("-{number}"));
                usual.with_file_name(name)
            };
            if claims
                .profiles
                .get(&folder)
                .is_none_or(|holder| holder == label)
            {
                claims.profiles.insert(folder.clone(), label.to_owned());
                return folder;
            }
            number += 1;
        }
    }

    /// Everything the window `label` had is free: nothing writes for it any more.
    pub fn release_all(&self, label: &str) {
        let mut claims = self.claims();
        claims.workspaces.retain(|_, holder| holder != label);
        claims.profiles.retain(|_, holder| holder != label);
        drop(claims);
        self.closing().retain(|desktop| desktop.label != label);
        self.changed();
    }
}

/// The window whose page calls a command.
pub struct Here(pub Arc<Desktop>);

impl<'de, R: Runtime> CommandArg<'de, R> for Here {
    fn from_command(command: CommandItem<'de, R>) -> Result<Self, InvokeError> {
        let webview = command.message.webview_ref();
        webview
            .state::<Windows>()
            .of(webview.label())
            .map(Self)
            .ok_or_else(|| InvokeError::from(CLOSING))
    }
}

/// Why a command of a window that closes is refused.
pub const CLOSING: &str = "this window is closing";

impl Deref for Here {
    type Target = Desktop;

    fn deref(&self) -> &Desktop {
        &self.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::env::{DesktopEnv, window_port};

    /// Kition with the windows `labels`, its data in `data`, no workspace open and nothing started.
    pub(crate) fn kition(data: &Path, labels: &[&str]) -> Windows {
        let shared = Arc::new(Shared::new(data, "0.0.0"));
        let desktop = |label: &str| {
            let profile = if label == MAIN_WINDOW {
                data.to_path_buf()
            } else {
                data.join(label)
            };
            let env =
                DesktopEnv::in_folder(&profile, &data.join("logs"), window_port().unwrap_or(1))
                    .unwrap_or_else(|error| panic!("{error}"));
            Arc::new(Desktop::new(label, env, Arc::clone(&shared)))
        };
        let windows = Windows::new(Arc::clone(&shared), desktop(MAIN_WINDOW));
        for label in labels.iter().filter(|label| **label != MAIN_WINDOW) {
            windows.add(desktop(label));
        }
        windows
    }

    fn folder(parent: &Path, name: &str) -> PathBuf {
        let folder = parent.join(name);
        std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
        folder
    }

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn one_window_at_most_has_a_workspace() {
        let data = temp();
        let windows = kition(data.path(), &["main", "workspace-1"]);
        let notes = folder(data.path(), "notes");
        assert_eq!(windows.claim_workspace(&notes, "main"), Claim::Taken);
        assert_eq!(windows.claim_workspace(&notes, "main"), Claim::Taken);
        let held = Claim::HeldBy("main".to_owned());
        assert_eq!(windows.claim_workspace(&notes, "workspace-1"), held);
        // Other spellings of the same folder.
        let slash = PathBuf::from(format!("{}/", notes.display()));
        assert_eq!(windows.claim_workspace(&slash, "workspace-1"), held);
        let around = notes.join("../notes");
        assert_eq!(windows.claim_workspace(&around, "workspace-1"), held);
        #[cfg(unix)]
        {
            let link = data.path().join("link");
            std::os::unix::fs::symlink(&notes, &link).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(windows.claim_workspace(&link, "workspace-1"), held);
        }

        // Only its own window lets it go.
        windows.release_workspace(&notes, "workspace-1");
        assert_eq!(windows.claim_workspace(&notes, "workspace-1"), held);
        windows.release_workspace(&slash, "main");
        assert_eq!(windows.claim_workspace(&notes, "workspace-1"), Claim::Taken);

        // Asked for by many at once, one has it.
        let work = folder(data.path(), "work");
        let taken = std::thread::scope(|scope| {
            let asked: Vec<_> = (0..16)
                .map(|number| {
                    let (windows, work) = (&windows, &work);
                    scope.spawn(move || windows.claim_workspace(work, &format!("window-{number}")))
                })
                .collect();
            asked
                .into_iter()
                .filter_map(|thread| thread.join().ok())
                .filter(|claim| *claim == Claim::Taken)
                .count()
        });
        assert_eq!(taken, 1);
    }

    #[test]
    fn a_taken_data_folder_gets_a_number() {
        let data = temp();
        let windows = kition(data.path(), &["main"]);
        let usual = data
            .path()
            .join("workspace-window-profiles/0123456789abcdef");
        let numbered = |number: u32| PathBuf::from(format!("{}-{number}", usual.display()));
        assert_eq!(windows.claim_profile(&usual, "workspace-1"), usual);
        assert_eq!(windows.claim_profile(&usual, "workspace-2"), numbered(2));
        assert_eq!(windows.claim_profile(&usual, "workspace-3"), numbered(3));
        // The first free one is taken, and the usual one before all others.
        windows.release_all("workspace-2");
        assert_eq!(windows.claim_profile(&usual, "workspace-4"), numbered(2));
        windows.release_all("workspace-1");
        assert_eq!(windows.claim_profile(&usual, "workspace-5"), usual);
        // The first window's data folder is its own from the start.
        assert_ne!(
            windows.claim_profile(data.path(), "workspace-6"),
            data.path()
        );
    }

    #[test]
    fn a_file_belongs_to_the_innermost_workspace() {
        let data = temp();
        let windows = kition(data.path(), &["main", "workspace-1", "workspace-2"]);
        let outer = folder(data.path(), "clients");
        let inner = folder(&outer, "a");
        let show = |label: &str, workspace: &Path| {
            let desktop = windows.of(label).unwrap_or_else(|| panic!("no {label}"));
            desktop.show_workspace(&workspace.to_string_lossy());
        };
        show("workspace-1", &outer);
        show("workspace-2", &inner);
        let holder = |file: &Path| windows.holding(file).map(|desktop| desktop.label.clone());
        assert_eq!(
            holder(&inner.join("x.kidoc")).as_deref(),
            Some("workspace-2")
        );
        assert_eq!(
            holder(&outer.join("x.kidoc")).as_deref(),
            Some("workspace-1")
        );
        assert_eq!(
            holder(&outer.join("ab/x.kidoc")).as_deref(),
            Some("workspace-1")
        );
        // `main` shows no workspace; a file beside them is in none.
        assert_eq!(holder(&data.path().join("x.kidoc")), None);
    }

    #[test]
    fn the_front_window_is_the_last_used_one_still_open() {
        let data = temp();
        let windows = kition(data.path(), &["main", "workspace-1", "workspace-2"]);
        let front = || windows.front().map(|desktop| desktop.label.clone());
        assert_eq!(front().as_deref(), Some("main"), "none is on the screen");
        for label in ["main", "workspace-1", "workspace-2", "workspace-1"] {
            windows.in_front(label);
        }
        assert_eq!(front().as_deref(), Some("workspace-1"));
        windows.off_screen("workspace-1");
        assert_eq!(front().as_deref(), Some("workspace-2"));
        windows.off_screen("workspace-2");
        windows.off_screen("main");
        assert_eq!(front().as_deref(), Some("main"));
    }

    /// A command that reads one window of the whole app would act on another window's workspace once
    /// two windows are open.
    #[test]
    fn no_command_reads_a_window_of_the_whole_app() {
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![sources];
        let mut read = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    read += 1;
                    for whole in [
                        concat!("state::", "<Desktop>"),
                        concat!("State<'_, ", "Desktop>"),
                    ] {
                        assert!(!text.contains(whole), "{} has {whole}", path.display());
                    }
                }
            }
        }
        assert!(read > 30, "{read} sources were read");
    }
}
