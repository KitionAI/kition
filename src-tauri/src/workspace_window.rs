//! Opening a workspace in a window of its own, showing another one in a window, and closing a
//! window. A workspace is open in one window at most (`windows.rs`): opened again, its window comes to
//! the front.
//!
//! A window's data folder is `workspace-window-profiles/<hash of the workspace's path>` in the app's
//! data. The first window's is the app's data folder itself.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::desktop::{Desktop, io_error};
use crate::env::{DesktopEnv, window_port};
use crate::supervisor::STILL_SAVING;
use crate::windows::{CLOSING, Claim, Windows, real};
use crate::workspace::safety::lexical_resolve;

const PROFILES_DIRECTORY: &str = "workspace-window-profiles";

/// What the windows do on the screen.
pub trait Screen: Clone + Send + Sync + 'static {
    /// Brings the window to the front, on the screen first when it is not there.
    fn show(&self, desktop: &Desktop) -> Result<(), String>;
    /// Sends the page of the window `label` an event.
    fn tell(&self, label: &str, event: &str, payload: Value);
    /// Whether the window `label` shows its page.
    fn is_shown(&self, label: &str) -> bool;
    /// Loads the page of the window `label` anew.
    fn reload(&self, label: &str);
    /// A window opened, closed, or shows another workspace: names them all.
    fn name_windows(&self);
}

fn absolute(path: &str) -> PathBuf {
    let path = Path::new(path);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    lexical_resolve(&joined)
}

/// The data folder of the window that opens `workspace_path`.
pub fn profile_path(shared_data_dir: &Path, workspace_path: &str) -> PathBuf {
    let digest = Sha256::digest(absolute(workspace_path).to_string_lossy().as_bytes());
    shared_data_dir
        .join(PROFILES_DIRECTORY)
        .join(&hex::encode(digest)[..16])
}

/// Whether `profile` is a data folder [`profile_path`] or [`Windows::claim_profile`] gave.
pub fn is_profile(shared_data_dir: &Path, profile: &Path) -> bool {
    profile.parent() == Some(&*shared_data_dir.join(PROFILES_DIRECTORY))
}

/// Whether a window has what it asked for, or another one has it, which is in front now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    Here,
    Elsewhere,
}

/// Takes `workspace` for the window `label`. A window that has it comes to the front; one that opens
/// it or closes is waited for, unless `gives_up` ends first.
async fn claim(
    windows: &Windows,
    screen: &impl Screen,
    workspace: &Path,
    label: &str,
    gives_up: impl Future<Output = ()>,
) -> Result<Placed, String> {
    let mut gives_up = std::pin::pin!(gives_up);
    let mut changes = windows.changes();
    loop {
        changes.mark_unchanged();
        let holder = match windows.claim_workspace(workspace, label) {
            Claim::Taken => return Ok(Placed::Here),
            Claim::HeldBy(holder) => holder,
        };
        // The first window has the folder its runtime runs on also while it shows the launcher. One
        // that has the workspace and runs elsewhere is about to show it, or to let it go again.
        let shows = |desktop: &Desktop| {
            !desktop.active_workspace().is_empty()
                || real(&desktop.workspace_root()) == real(workspace)
        };
        if let Some(desktop) = windows.of(&holder).filter(|desktop| shows(desktop)) {
            if desktop.active_workspace().is_empty() {
                show_in(screen, &desktop, &workspace.to_string_lossy())?;
                screen.reload(&holder);
            }
            screen.show(&desktop)?;
            return Ok(Placed::Elsewhere);
        }
        tokio::select! {
            changed = changes.changed() => changed.map_err(io_error)?,
            () = &mut gives_up => return Err(CLOSING.into()),
        }
    }
}

/// The window shows `path`, the folder its runtime runs on.
fn show_in(screen: &impl Screen, desktop: &Desktop, path: &str) -> Result<(), String> {
    desktop
        .shared
        .registry()
        .set_active(path)
        .map_err(io_error)?;
    desktop.show_workspace(path);
    desktop.start_watcher(screen);
    screen.name_windows();
    Ok(())
}

/// The folder `path` names, when it is one that can be read.
fn folder(path: &str) -> Result<String, String> {
    let path = path.trim();
    if path.is_empty() || path.contains('\0') {
        return Err("workspace path is required".into());
    }
    if !std::fs::metadata(path).map_err(io_error)?.is_dir() {
        return Err("workspace path must be a directory".into());
    }
    std::fs::read_dir(path).map_err(io_error)?;
    Ok(path.to_owned())
}

/// Opens `path` in a window of its own, or brings the window that has it to the front. `asker` is the
/// window that asks for it: when it closes meanwhile, nothing more is waited for. `profile` is the
/// data folder the window had before Kition restarted.
pub async fn open(
    windows: &Windows,
    screen: &impl Screen,
    path: &str,
    asker: Option<&Desktop>,
    profile: Option<&Path>,
) -> Result<Placed, String> {
    let path = folder(path)?;
    let label = windows.next_label();
    let gives_up = async {
        match asker {
            Some(asker) => asker.closes().await,
            None => std::future::pending().await,
        }
    };
    if claim(windows, screen, Path::new(&path), &label, gives_up).await? == Placed::Elsewhere {
        return Ok(Placed::Elsewhere);
    }
    let opened = open_claimed(windows, screen, &path, &label, profile).await;
    if opened.is_err() {
        windows.release_all(&label);
    }
    opened.map(|()| Placed::Here)
}

async fn open_claimed(
    windows: &Windows,
    screen: &impl Screen,
    path: &str,
    label: &str,
    profile: Option<&Path>,
) -> Result<(), String> {
    let shared = &windows.shared;
    let usual = profile.map_or_else(|| profile_path(&shared.data_dir, path), Path::to_path_buf);
    let profile = windows.claim_profile(&usual, label);
    let port = window_port().map_err(io_error)?;
    let env = DesktopEnv::in_folder(&profile, &windows.logs_dir, port).map_err(io_error)?;
    let desktop = Arc::new(Desktop::new(label, env, Arc::clone(shared)));
    desktop.show_workspace(path);
    desktop.supervisor.set_workspace_dir(Path::new(path));
    let started = desktop.start(screen).await.and_then(|()| {
        let listed = shared.registry().set_active(path);
        listed.map(|_| ()).map_err(io_error)
    });
    if started.is_err() {
        drop(desktop.halt().await);
        return started;
    }
    windows.add(Arc::clone(&desktop));
    if let Err(error) = screen.show(&desktop) {
        windows.remove(label);
        desktop.close().await;
        return Err(error);
    }
    screen.name_windows();
    Ok(())
}

/// Shows `path` in the window of `desktop`, in place of the workspace it has. A window that has `path`
/// already comes to the front instead, and this one stays as it is. When the runtime does not start on
/// `path`, the window has its workspace back.
pub async fn switch(
    windows: &Windows,
    screen: &impl Screen,
    desktop: &Desktop,
    path: &str,
) -> Result<Placed, String> {
    let path = folder(path)?;
    let _move = desktop.moves.lock().await;
    if desktop.is_closing() {
        return Err(CLOSING.into());
    }
    let (old, new) = (desktop.workspace_root(), PathBuf::from(&path));
    if real(&old) == real(&new) {
        show_in(screen, desktop, &path)?;
        return Ok(Placed::Here);
    }
    if claim(windows, screen, &new, &desktop.label, desktop.closes()).await? == Placed::Elsewhere {
        return Ok(Placed::Elsewhere);
    }
    let moved = move_to(screen, desktop, &old, &path).await;
    // Until now both were this window's: nobody took the one it may have to go back to.
    let left = if moved.is_ok() { &old } else { &new };
    windows.release_workspace(left, &desktop.label);
    screen.name_windows();
    moved.map(|()| Placed::Here)
}

async fn move_to(
    screen: &impl Screen,
    desktop: &Desktop,
    old: &Path,
    path: &str,
) -> Result<(), String> {
    if !desktop.saves_end().await {
        return Err(STILL_SAVING.into());
    }
    let gate = desktop.halt().await;
    desktop.supervisor.set_workspace_dir(Path::new(path));
    let started = desktop.supervisor.start().await.and_then(|_| {
        let listed = desktop.shared.registry().set_active(path);
        listed.map(|_| ()).map_err(io_error)
    });
    if started.is_ok() {
        desktop.show_workspace(path);
    } else {
        desktop.supervisor.stop().await;
        desktop.supervisor.set_workspace_dir(old);
        if let Err(error) = desktop.supervisor.start().await {
            tracing::error!(%error, "the runtime did not start again on the workspace the window has");
        }
    }
    desktop.start_watcher(screen);
    drop(gate);
    started
}

/// Ends the window of `desktop`, which is no longer among the `windows`: what it had is free once all
/// that works for it has ended.
pub async fn close(windows: &Windows, screen: &impl Screen, desktop: &Desktop) {
    screen.name_windows();
    desktop.close().await;
    windows.release_all(&desktop.label);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    use super::*;
    use crate::windows::tests::kition;

    /// Windows without a screen: what they were told.
    #[derive(Clone)]
    pub(crate) struct Stub {
        pub windows: Arc<Windows>,
        did: Arc<Mutex<Vec<String>>>,
    }

    impl Stub {
        pub fn new(data: &Path, labels: &[&str]) -> Self {
            Self {
                windows: Arc::new(kition(data, labels)),
                did: Arc::default(),
            }
        }

        fn note(&self, what: String) {
            self.did
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(what);
        }

        /// What was done since the last call.
        pub fn did(&self) -> Vec<String> {
            std::mem::take(&mut *self.did.lock().unwrap_or_else(PoisonError::into_inner))
        }

        pub fn window(&self, label: &str) -> Arc<Desktop> {
            let window = self.windows.of(label);
            window.unwrap_or_else(|| panic!("there is no window {label}"))
        }

        async fn open(&self, workspace: &Path) -> Result<Placed, String> {
            open(
                &self.windows,
                self,
                &workspace.to_string_lossy(),
                None,
                None,
            )
            .await
        }

        /// The window `label` is closed on the screen, and ends in the background.
        fn close(&self, label: &str) -> tokio::task::JoinHandle<()> {
            let desktop = self.windows.remove(label);
            let desktop = desktop.unwrap_or_else(|| panic!("there is no window {label}"));
            let stub = self.clone();
            tokio::spawn(async move { close(&stub.windows, &stub, &desktop).await })
        }
    }

    impl Screen for Stub {
        fn show(&self, desktop: &Desktop) -> Result<(), String> {
            self.windows.in_front(&desktop.label);
            self.note(format!("show {}", desktop.label));
            Ok(())
        }

        fn tell(&self, _: &str, _: &str, _: Value) {}

        fn is_shown(&self, _: &str) -> bool {
            true
        }

        fn reload(&self, label: &str) {
            self.note(format!("reload {label}"));
        }

        fn name_windows(&self) {}
    }

    fn folder(parent: &Path, name: &str) -> PathBuf {
        let folder = parent.join(name);
        std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
        folder
    }

    /// A workspace no runtime starts on.
    fn broken(parent: &Path, name: &str) -> PathBuf {
        let folder = folder(parent, name);
        std::fs::write(folder.join(".kition"), b"a file").unwrap_or_else(|error| panic!("{error}"));
        folder
    }

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"))
    }

    fn ok<T>(result: Result<T, String>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    fn runs(desktop: &Desktop) -> bool {
        desktop.supervisor.status()["running"] == true
    }

    /// Whether `work` is still going on after a moment.
    async fn waits<T>(work: &mut tokio::task::JoinHandle<T>) -> bool {
        tokio::time::timeout(Duration::from_millis(300), work)
            .await
            .is_err()
    }

    async fn ends<T>(work: tokio::task::JoinHandle<T>) -> T {
        let ended = tokio::time::timeout(Duration::from_secs(30), work).await;
        match ended {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => panic!("{error}"),
            Err(_) => panic!("it does not end"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_workspace_that_closes_is_opened_after_it_closed() {
        let data = temp();
        let notes = folder(data.path(), "notes");
        let kition = Stub::new(data.path(), &["main"]);
        assert_eq!(ok(kition.open(&notes).await), Placed::Here);
        assert_eq!(kition.did(), ["show workspace-1"]);
        assert!(runs(&kition.window("workspace-1")));
        // Opened again, its window comes to the front.
        assert_eq!(ok(kition.open(&notes).await), Placed::Elsewhere);
        assert_eq!(kition.did(), ["show workspace-1"]);

        // Its page still writes as it is closed.
        let first = kition.window("workspace-1");
        let writing = ok(first.writing().await);
        let mut closes = kition.close("workspace-1");
        let (again, path) = (kition.clone(), notes.clone());
        let mut opens = tokio::spawn(async move { again.open(&path).await });
        assert!(waits(&mut closes).await);
        assert!(waits(&mut opens).await, "two windows have the workspace");
        drop(writing);
        ends(closes).await;
        assert_eq!(ok(ends(opens).await), Placed::Here);
        assert!(!runs(&first));
        assert!(first.writing().await.is_err(), "a closed window writes");
        let labels: Vec<_> = kition
            .windows
            .all()
            .iter()
            .map(|w| w.label.clone())
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        let second = kition
            .windows
            .showing(&notes)
            .map(|window| window.label.clone());
        assert_eq!(
            kition.did(),
            [format!("show {}", second.unwrap_or_default())]
        );
        kition.windows.all_end().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_claim_ends_only_after_its_writes() {
        let data = temp();
        let notes = folder(data.path(), "notes");
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let first = kition.window("workspace-1");
        let profile = first.env().data_dir;
        let writing = ok(first.writing().await);
        let mut closes = kition.close("workspace-1");
        assert!(waits(&mut closes).await);
        let held = Claim::HeldBy("workspace-1".to_owned());
        assert_eq!(kition.windows.claim_workspace(&notes, "other"), held);
        assert_ne!(kition.windows.claim_profile(&profile, "other"), profile);
        drop(writing);
        ends(closes).await;
        assert_eq!(
            kition.windows.claim_workspace(&notes, "other"),
            Claim::Taken
        );
        assert_eq!(kition.windows.claim_profile(&profile, "another"), profile);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn two_windows_that_ask_for_each_other_and_close_both_end() {
        let data = temp();
        let (notes, work) = (folder(data.path(), "notes"), folder(data.path(), "work"));
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        ok(kition.open(&work).await);
        // Each waits for what the other has, as both are closed.
        let closed = [("workspace-1", &work), ("workspace-2", &notes)].map(|(label, path)| {
            let desktop = kition.windows.remove(label);
            let desktop = desktop.unwrap_or_else(|| panic!("there is no window {label}"));
            (desktop, path)
        });
        let mut switches: Vec<_> = closed
            .into_iter()
            .map(|(desktop, path)| {
                let (stub, path) = (kition.clone(), path.to_string_lossy().into_owned());
                let asks = Arc::clone(&desktop);
                let work =
                    tokio::spawn(async move { switch(&stub.windows, &stub, &asks, &path).await });
                (desktop, work)
            })
            .collect();
        for (_, switched) in &mut switches {
            assert!(waits(switched).await);
        }
        let ending: Vec<_> = switches
            .into_iter()
            .map(|(desktop, switched)| {
                let (stub, closed) = (kition.clone(), Arc::clone(&desktop));
                let closes =
                    tokio::spawn(async move { close(&stub.windows, &stub, &closed).await });
                (desktop, switched, closes)
            })
            .collect();
        for (desktop, switched, closes) in ending {
            // The one that ends last may still get what the first had, and ends with it.
            let switched = ends(switched).await;
            assert!(switched == Err(CLOSING.to_owned()) || switched == Ok(Placed::Here));
            ends(closes).await;
            assert!(!runs(&desktop));
        }
        for path in [&notes, &work] {
            assert_eq!(kition.windows.claim_workspace(path, "other"), Claim::Taken);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_switch_lets_the_old_workspace_go_after_its_last_sync() {
        let data = temp();
        let (notes, work) = (folder(data.path(), "notes"), folder(data.path(), "work"));
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let desktop = kition.window("workspace-1");
        let writing = ok(desktop.writing().await);
        let (stub, asks, path) = (kition.clone(), Arc::clone(&desktop), work.clone());
        let mut switched = tokio::spawn(async move {
            switch(&stub.windows, &stub, &asks, &path.to_string_lossy()).await
        });
        assert!(waits(&mut switched).await);
        let held = Claim::HeldBy("workspace-1".to_owned());
        assert_eq!(kition.windows.claim_workspace(&notes, "other"), held);
        assert_eq!(kition.windows.claim_workspace(&work, "other"), held);
        assert_eq!(desktop.workspace_root(), notes);
        drop(writing);
        assert_eq!(ok(ends(switched).await), Placed::Here);
        assert_eq!(
            kition.windows.claim_workspace(&notes, "other"),
            Claim::Taken
        );
        assert_eq!(kition.windows.claim_workspace(&work, "other"), held);
        assert_eq!(desktop.workspace_root(), work);
        assert!(runs(&desktop));
        kition.windows.all_end().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_switch_that_fails_gives_the_old_workspace_back() {
        let data = temp();
        let (notes, bad) = (folder(data.path(), "notes"), broken(data.path(), "bad"));
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let desktop = kition.window("workspace-1");
        let path = bad.to_string_lossy();
        assert!(
            switch(&kition.windows, &kition, &desktop, &path)
                .await
                .is_err()
        );
        assert_eq!(desktop.workspace_root(), notes);
        assert!(runs(&desktop));
        ok(desktop.writing().await);
        let held = Claim::HeldBy("workspace-1".to_owned());
        assert_eq!(kition.windows.claim_workspace(&notes, "other"), held);
        assert_eq!(kition.windows.claim_workspace(&bad, "other"), Claim::Taken);
        kition.windows.all_end().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_launcher_on_its_way_to_a_workspace_is_waited_for() {
        let data = temp();
        let (notes, bad) = (folder(data.path(), "notes"), broken(data.path(), "bad"));
        let kition = Stub::new(data.path(), &["main"]);
        let main = kition.window("main");
        let default = main.workspace_root();
        kition.windows.claim_workspace(&default, "main");
        ok(main.start(&kition).await);
        for path in [&bad, &notes] {
            let writing = ok(main.writing().await);
            let (stub, asks, to) = (kition.clone(), Arc::clone(&main), path.clone());
            let mut switched = tokio::spawn(async move {
                switch(&stub.windows, &stub, &asks, &to.to_string_lossy()).await
            });
            assert!(waits(&mut switched).await);
            let (stub, to) = (kition.clone(), path.clone());
            let mut opens = tokio::spawn(async move { stub.open(&to).await });
            assert!(waits(&mut opens).await);
            assert_eq!(main.active_workspace(), "", "it shows what it may not get");
            drop(writing);
            let (switched, opened) = (ends(switched).await, ends(opens).await);
            assert!(runs(&main));
            if path == &bad {
                // It goes on as it was, and the workspace is free for the window that waited.
                assert!(switched.is_err() && opened.is_err());
                assert_eq!(main.active_workspace(), "");
                assert_eq!(main.workspace_root(), default);
                assert_eq!(kition.windows.claim_workspace(&bad, "other"), Claim::Taken);
            } else {
                assert_eq!(
                    (ok(switched), ok(opened)),
                    (Placed::Here, Placed::Elsewhere)
                );
                assert_eq!(main.workspace_root(), notes);
            }
        }
        kition.windows.all_end().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_runtime_that_is_halted_is_not_started_by_its_page() {
        let data = temp();
        let notes = folder(data.path(), "notes");
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let desktop = kition.window("workspace-1");
        let halted = desktop.halt().await;
        let here = crate::windows::Here(Arc::clone(&desktop));
        let mut retried = tokio::spawn(crate::commands::retry_backend_start(here));
        assert!(waits(&mut retried).await);
        assert!(!runs(&desktop));
        drop(halted);
        assert!(ends(retried).await.is_ok());
        assert!(runs(&desktop));
        // The page of a window that closed starts nothing.
        ends(kition.close("workspace-1")).await;
        let here = crate::windows::Here(Arc::clone(&desktop));
        assert!(crate::commands::retry_backend_start(here).await.is_err());
        assert!(!runs(&desktop));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_window_closed_during_a_switch_leaves_no_runtime() {
        let data = temp();
        let (notes, work) = (folder(data.path(), "notes"), folder(data.path(), "work"));
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let desktop = kition.window("workspace-1");
        let writing = ok(desktop.writing().await);
        let (stub, asks, path) = (kition.clone(), Arc::clone(&desktop), work.clone());
        let mut switched = tokio::spawn(async move {
            switch(&stub.windows, &stub, &asks, &path.to_string_lossy()).await
        });
        assert!(waits(&mut switched).await);
        let mut closes = kition.close("workspace-1");
        assert!(waits(&mut closes).await);
        drop(writing);
        ok(ends(switched).await);
        ends(closes).await;
        assert!(!runs(&desktop));
        for path in [&notes, &work] {
            assert_eq!(kition.windows.claim_workspace(path, "other"), Claim::Taken);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_runtime_that_does_not_start_leaves_no_claim_and_no_window() {
        let data = temp();
        let bad = broken(data.path(), "bad");
        let kition = Stub::new(data.path(), &["main"]);
        assert!(kition.open(&bad).await.is_err());
        assert_eq!(kition.did(), [""; 0]);
        assert_eq!(kition.windows.all().len(), 1);
        assert_eq!(kition.windows.claim_workspace(&bad, "other"), Claim::Taken);
        let profile = profile_path(data.path(), &bad.to_string_lossy());
        assert_eq!(kition.windows.claim_profile(&profile, "other"), profile);
        assert!(kition.open(&data.path().join("missing")).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_last_window_waits_for_those_still_closing() {
        let data = temp();
        let notes = folder(data.path(), "notes");
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let desktop = kition.window("workspace-1");
        let writing = ok(desktop.writing().await);
        let closes = kition.close("workspace-1");
        let windows = Arc::clone(&kition.windows);
        let mut quits = tokio::spawn(async move { windows.all_end().await.len() });
        assert!(waits(&mut quits).await, "Kition ends while a window writes");
        let windows = Arc::clone(&kition.windows);
        let mut saves = tokio::spawn(async move { windows.saves_end().await });
        assert!(waits(&mut saves).await, "what a page writes is no save");
        drop(writing);
        assert!(ends(saves).await);
        // Only the first window is left to halt.
        assert_eq!(ends(quits).await, 1);
        ends(closes).await;
        assert!(!runs(&desktop));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_window_keeps_the_data_folder_it_had() {
        let data = temp();
        let (notes, work) = (folder(data.path(), "notes"), folder(data.path(), "work"));
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let first = kition.window("workspace-1");
        let usual = profile_path(data.path(), &notes.to_string_lossy());
        assert!(is_profile(data.path(), &usual));
        assert_eq!(first.env().data_dir, usual);
        ok(switch(&kition.windows, &kition, &first, &work.to_string_lossy()).await);
        assert_eq!(first.env().data_dir, usual);
        // The workspace it was made for opens in another window, with a folder of its own.
        assert_eq!(ok(kition.open(&notes).await), Placed::Here);
        let second = kition
            .windows
            .showing(&notes)
            .map(|window| window.env().data_dir);
        let numbered = PathBuf::from(format!("{}-2", usual.display()));
        assert_eq!(second, Some(numbered.clone()));
        assert!(is_profile(data.path(), &numbered));
        kition.windows.all_end().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_closed_window_leaves_no_file_tokens() {
        let data = temp();
        let notes = folder(data.path(), "notes");
        let kition = Stub::new(data.path(), &["main"]);
        ok(kition.open(&notes).await);
        let desktop = kition.window("workspace-1");
        let outside = desktop.external.token(data.path().join("Budget.xlsx"));
        let sent = crate::transfers::tests::uploaded_in("workspace-1", b"a large file");
        let other = crate::transfers::tests::uploaded_in("workspace-9", b"another one");
        assert!(desktop.external.path(&outside).is_ok());
        ends(kition.close("workspace-1")).await;
        assert!(desktop.external.path(&outside).is_err());
        assert!(crate::transfers::take_upload(&sent).is_err());
        assert!(crate::transfers::take_upload(&other).is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_workspace_the_first_window_runs_on_opens_there() {
        let data = temp();
        let kition = Stub::new(data.path(), &["main"]);
        let main = kition.window("main");
        // It shows the launcher, and its runtime runs on the default workspace.
        let default = main.workspace_root();
        kition.windows.claim_workspace(&default, "main");
        assert_eq!(ok(kition.open(&default).await), Placed::Elsewhere);
        assert_eq!(kition.did(), ["reload main", "show main"]);
        assert_eq!(main.active_workspace(), default.to_string_lossy());
    }
}
