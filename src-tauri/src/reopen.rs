//! Kition starts itself anew, for an update or the proxy: the windows that are open now are open again
//! after it, each with its workspace and its data folder. They are written down before Kition ends
//! (`reopen-windows.json` in the app's data), and the next start reads that once, in place of the
//! workspace it opens otherwise.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::desktop::{Desktop, Halted, MAIN_WINDOW};
use crate::quit::{self, QUIT};
use crate::supervisor::STILL_SAVING;
use crate::windows::{Claim, Windows};
use crate::workspace::safety::write_atomically;
use crate::workspace_window::{self, Screen};

const FILE: &str = "reopen-windows.json";
/// The longest a window has to show its page before the next one opens over it.
const SHOWN_WITHIN: Duration = Duration::from_secs(3);

/// One window that is open again.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Reopen {
    /// Empty: the launcher.
    workspace: String,
    /// The window's data folder; none for the first window, whose data is the app's.
    profile: Option<PathBuf>,
    /// Whether it is on the screen. On macOS the first window goes on without that.
    shown: bool,
}

/// The windows there are, the front one first.
fn now(windows: &Windows) -> Vec<Reopen> {
    let reopen = |desktop: &Desktop, shown: bool| Reopen {
        workspace: desktop.active_workspace(),
        profile: (desktop.label != MAIN_WINDOW).then(|| desktop.env().data_dir),
        shown,
    };
    let shown = windows.on_screen();
    let mut list: Vec<Reopen> = shown.iter().map(|desktop| reopen(desktop, true)).collect();
    let main = windows.of(MAIN_WINDOW);
    if let Some(main) = main.filter(|_| list.iter().all(|window| window.profile.is_some())) {
        list.push(reopen(&main, false));
    }
    list
}

fn write(data_dir: &Path, list: &[Reopen]) -> io::Result<()> {
    write_atomically(&data_dir.join(FILE), &serde_json::to_vec(list)?)
}

fn forget(data_dir: &Path) {
    if let Err(error) = std::fs::remove_file(data_dir.join(FILE))
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "the list of windows to open again stays");
    }
}

/// The windows to open again, once; none after a start that was no restart.
fn take(data_dir: &Path) -> Vec<Reopen> {
    let Ok(text) = std::fs::read(data_dir.join(FILE)) else {
        return Vec::new();
    };
    forget(data_dir);
    let mut list: Vec<Reopen> = serde_json::from_slice(&text).unwrap_or_default();
    list.retain(|window| match &window.profile {
        None => true,
        Some(profile) => {
            workspace_window::is_profile(data_dir, profile) && !window.workspace.is_empty()
        }
    });
    list
}

/// At launch, before anything runs: gives the first window its workspace, and answers the windows to
/// open again.
pub fn prepare(windows: &Windows) -> Vec<Reopen> {
    let list = take(&windows.shared.data_dir);
    if let Some(main) = windows.of(MAIN_WINDOW) {
        let first = list.iter().find(|window| window.profile.is_none());
        let requested = first.map(|window| window.workspace.as_str());
        // Without the first window among them it opens nothing, and has nothing of another one.
        main.restore_workspace(requested.or((!list.is_empty()).then_some("")));
        if first.is_some() || list.is_empty() {
            windows.claim_workspace(&main.workspace_root(), MAIN_WINDOW);
        }
    }
    list
}

/// Opens the windows of `list`, or the first one when there is none.
pub async fn open(windows: &Windows, screen: &impl Screen, list: Vec<Reopen>) {
    let Some(main) = windows.of(MAIN_WINDOW) else {
        return;
    };
    let list = if list.is_empty() {
        vec![Reopen {
            workspace: String::new(),
            profile: None,
            shown: true,
        }]
    } else {
        list
    };
    let mut started = false;
    // The front one last, so it is in front again.
    for window in list.iter().rev() {
        let opened = match &window.profile {
            None => {
                start_first(&main, screen).await;
                started = true;
                if window.shown {
                    screen.show(&main)
                } else {
                    Ok(())
                }
            }
            Some(profile) => {
                let path = &window.workspace;
                let opened = workspace_window::open(windows, screen, path, None, Some(profile));
                opened.await.map(|_| ())
            }
        };
        match opened {
            Ok(()) => shows(windows, screen).await,
            Err(error) => tracing::warn!(%error, "a window does not open again"),
        }
    }
    let none = windows.on_screen().is_empty();
    if !started && (none || cfg!(target_os = "macos")) {
        let claimed = windows.claim_workspace(&main.workspace_root(), MAIN_WINDOW);
        if claimed == Claim::Taken {
            start_first(&main, screen).await;
        }
    } else if !started {
        // Closing the first window ends it on the other systems.
        windows.remove(MAIN_WINDOW);
        windows.release_all(MAIN_WINDOW);
    }
    if none && let Err(error) = screen.show(&main) {
        eprintln!("failed to create the first window: {error}");
    }
    if let Some(front) = windows.front().map(|desktop| desktop.active_workspace())
        && list.len() > 1
        && !front.is_empty()
        && let Err(error) = windows.shared.registry().set_active(&front)
    {
        tracing::warn!(%error, "the workspace in front is not the one Kition opens next time");
    }
}

/// The first window opens also without its runtime: its page says what is wrong.
async fn start_first(main: &Desktop, screen: &impl Screen) {
    if let Err(error) = main.start(screen).await {
        eprintln!("failed to start the Kition runtime: {error}");
    }
}

/// Waits until the front window shows its page: one that does so later would come over the next.
async fn shows(windows: &Windows, screen: &impl Screen) {
    let Some(front) = windows.on_screen().into_iter().next() else {
        return;
    };
    let _ = tokio::time::timeout(SHOWN_WITHIN, async {
        while !screen.is_shown(&front.label) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Runs `install` once nothing of any window works any more, with the windows written down for the next
/// start. The pages' writes wait until the answer is dropped. When it fails, all goes on as before.
async fn with_all_ended(
    windows: &Windows,
    screen: &impl Screen,
    install: impl Future<Output = Result<(), String>>,
) -> Result<Vec<Halted>, String> {
    if !windows.saves_end().await {
        return Err(STILL_SAVING.into());
    }
    let ended = windows.all_end().await;
    let data_dir = &windows.shared.data_dir;
    if let Err(error) = write(data_dir, &now(windows)) {
        tracing::warn!(%error, "the windows will not all be open again");
    }
    if let Err(error) = install.await {
        forget(data_dir);
        for desktop in windows.all() {
            if let Err(error) = desktop.start(screen).await {
                tracing::error!(window = %desktop.label, %error, "a runtime did not start again");
            }
        }
        return Err(error);
    }
    Ok(ended)
}

/// Runs `install` and starts Kition anew, when every window may go; `first` is the one whose page asks
/// for it, and has asked its own person. Answers `installed`, or `stayed` when a window stays: then
/// nothing was done.
pub async fn restart(
    app: &AppHandle,
    first: &str,
    install: impl Future<Output = Result<(), String>>,
) -> Result<&'static str, String> {
    if !quit::all_may_go(app, first).await {
        return Ok("stayed");
    }
    let windows = app.state::<Windows>();
    match with_all_ended(&windows, app, install).await {
        Ok(ended) => {
            crate::STAR_ANSWERS.finish().await;
            crate::CLEANED_UP.store(true, Ordering::SeqCst);
            // No page writes any more, however long the rest takes.
            std::mem::forget(ended);
            // The system asked meanwhile, and ends Kition itself.
            if QUIT.ended(app) {
                return Ok("installed");
            }
            app.restart()
        }
        Err(error) => {
            QUIT.stays(app);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_window::tests::Stub;

    fn folder(parent: &Path, name: &str) -> PathBuf {
        let folder = parent.join(name);
        std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
        folder
    }

    async fn open_in_new(kition: &Stub, workspace: &Path) {
        let path = workspace.to_string_lossy();
        let opened = workspace_window::open(&kition.windows, kition, &path, None, None).await;
        assert!(opened.is_ok(), "{opened:?}");
    }

    /// The windows on the screen, the front one first: each one's workspace and data folder.
    fn on_screen(kition: &Stub) -> Vec<(String, PathBuf)> {
        let shown = kition.windows.on_screen();
        let window = |desktop: &std::sync::Arc<Desktop>| {
            (desktop.active_workspace(), desktop.env().data_dir)
        };
        shown.iter().map(window).collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_windows_open_again_once_in_their_data_folders() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let [notes, work, site, gone] =
            ["notes", "work", "site", "gone"].map(|name| folder(data.path(), name));
        let kition = Stub::new(data.path(), &["main"]);
        let list = prepare(&kition.windows);
        assert_eq!(list, [], "no restart wrote a list");
        let main = kition.window(MAIN_WINDOW);
        main.show_workspace(&notes.to_string_lossy());
        open(&kition.windows, &kition, list).await;
        for workspace in [&work, &gone, &site] {
            open_in_new(&kition, workspace).await;
        }
        // One shows another workspace by now, in the data folder it was made with.
        let moved = folder(data.path(), "moved");
        let second = kition.window("workspace-1");
        let to = moved.to_string_lossy();
        let switched = workspace_window::switch(&kition.windows, &kition, &second, &to).await;
        assert!(switched.is_ok(), "{switched:?}");
        kition.windows.in_front(MAIN_WINDOW);
        kition.windows.in_front("workspace-1");
        let before = on_screen(&kition);
        assert_eq!(before.len(), 4);
        let ended = with_all_ended(&kition.windows, &kition, async { Ok(()) }).await;
        assert!(ended.is_ok());
        drop(ended);
        std::fs::remove_dir_all(&gone)?;

        let kition = Stub::new(data.path(), &["main"]);
        let list = prepare(&kition.windows);
        assert_eq!(list.len(), 4);
        open(&kition.windows, &kition, list).await;
        let there = |(workspace, _): &(String, PathBuf)| Path::new(workspace) != gone;
        let expected: Vec<_> = before.into_iter().filter(there).collect();
        assert_eq!(on_screen(&kition), expected);
        kition.windows.all_end().await;

        // A start after that opens the workspace last in front, and nothing else.
        let kition = Stub::new(data.path(), &["main"]);
        let list = prepare(&kition.windows);
        assert_eq!(list, []);
        open(&kition.windows, &kition, list).await;
        assert_eq!(
            on_screen(&kition),
            [(
                moved.to_string_lossy().into_owned(),
                data.path().to_path_buf()
            )]
        );
        kition.windows.all_end().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_first_window_that_was_closed_stays_closed() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let [notes, work] = ["notes", "work"].map(|name| folder(data.path(), name));
        let profile = |workspace: &Path| {
            Some(workspace_window::profile_path(
                data.path(),
                &workspace.to_string_lossy(),
            ))
        };
        let shown = |workspace: &Path, profile: Option<PathBuf>, shown: bool| Reopen {
            workspace: workspace.to_string_lossy().into_owned(),
            profile,
            shown,
        };
        let mut list = vec![shown(&work, profile(&work), true)];
        if cfg!(target_os = "macos") {
            list.push(shown(&notes, None, false));
        }
        // A data folder that is none of Kition's is not used.
        list.push(shown(&notes, Some(data.path().join("elsewhere")), true));
        write(data.path(), &list)?;
        let kition = Stub::new(data.path(), &["main"]);
        let list = prepare(&kition.windows);
        open(&kition.windows, &kition, list).await;
        let work = work.to_string_lossy().into_owned();
        let folders: Vec<_> = on_screen(&kition)
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        assert_eq!(folders, [work]);
        let main = kition
            .windows
            .of(MAIN_WINDOW)
            .map(|main| main.active_workspace());
        let expected = cfg!(target_os = "macos").then(|| notes.to_string_lossy().into_owned());
        assert_eq!(main, expected);
        kition.windows.all_end().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_default_workspace_opens_again_in_the_window_it_was_in() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let kition = Stub::new(data.path(), &["main"]);
        let default = kition.window(MAIN_WINDOW).workspace_root();
        std::fs::create_dir_all(&default)?;
        let path = default.to_string_lossy().into_owned();
        let profile = workspace_window::profile_path(data.path(), &path);
        let list = [Reopen {
            workspace: path.clone(),
            profile: Some(profile.clone()),
            shown: true,
        }];
        write(data.path(), &list)?;
        let list = prepare(&kition.windows);
        open(&kition.windows, &kition, list).await;
        assert_eq!(on_screen(&kition), [(path, profile)]);
        let main = kition.windows.of(MAIN_WINDOW);
        assert_eq!(main.is_some(), cfg!(target_os = "macos"));
        assert!(main.is_none_or(|main| main.supervisor.status()["running"] == false));
        kition.windows.all_end().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_install_gives_every_window_its_runtime_and_page_back() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let work = folder(data.path(), "work");
        let kition = Stub::new(data.path(), &["main"]);
        let list = prepare(&kition.windows);
        open(&kition.windows, &kition, list).await;
        open_in_new(&kition, &work).await;
        let running = || {
            let windows = kition.windows.all();
            let runs =
                |desktop: &std::sync::Arc<Desktop>| desktop.supervisor.status()["running"] == true;
            windows.iter().filter(|desktop| runs(desktop)).count()
        };
        assert_eq!(running(), 2);
        let refused = with_all_ended(&kition.windows, &kition, async {
            assert_eq!(running(), 0, "a runtime works during the installation");
            assert!(data.path().join(FILE).exists());
            Err("the installer was refused".to_owned())
        });
        assert_eq!(
            refused.await.err().as_deref(),
            Some("the installer was refused")
        );
        assert_eq!(running(), 2);
        assert!(!data.path().join(FILE).exists());
        for desktop in kition.windows.all() {
            assert!(
                desktop.writing().await.is_ok(),
                "{} does not write",
                desktop.label
            );
        }
        kition.windows.all_end().await;
        Ok(())
    }
}
