//! The Kition windows open now, for the Window menu of macOS (`window_menu.rs`). Each workspace
//! window is its own process (`workspace_window.rs`), and macOS lists only a process's own windows
//! there. So every process keeps one file in the shared data directory, `open-windows/<process
//! id>`, which names the workspace of its window while the window is open. The process holds the
//! file's lock as long as it runs: a file nobody holds is left from a process that ended without
//! removing it. `<process id>.show` beside it asks that process to bring its window to the front.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use serde::{Deserialize, Serialize};

const DIRECTORY: &str = "open-windows";
/// The Window menu's row of a window: this, then the id of its process.
const ROW: &str = "open-window:";

/// What a process's file says while its window is open; the file is empty while it is not.
#[derive(Deserialize, Serialize)]
struct Shown {
    /// The workspace's folder; empty while the window shows the launcher.
    workspace: String,
}

/// One open window: its process and what the Window menu calls it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenWindow {
    pub process: u32,
    pub label: String,
}

/// This process's place among the open windows.
pub struct OpenWindows {
    directory: PathBuf,
    process: u32,
    /// This process's file, locked.
    own: Mutex<File>,
    watcher: Mutex<Option<RecommendedWatcher>>,
}

impl OpenWindows {
    /// Takes the place of `process`, its window not open yet. The file is locked before it has its
    /// name, so no other process takes it for one left behind.
    pub fn join(shared_data_dir: &Path, process: u32) -> io::Result<Self> {
        let directory = shared_data_dir.join(DIRECTORY);
        fs::create_dir_all(&directory)?;
        let pending = directory.join(format!("{process}.new"));
        let own = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&pending)?;
        own.lock()?;
        fs::rename(&pending, directory.join(process.to_string()))?;
        let windows = Self {
            directory,
            process,
            own: Mutex::new(own),
            watcher: Mutex::default(),
        };
        // Left for an earlier process of this id.
        windows.asked();
        Ok(windows)
    }

    /// Calls `changed` whenever a window opens, closes, shows another workspace or is asked for.
    pub fn watch(&self, changed: impl Fn() + Send + 'static) -> notify::Result<()> {
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(_) => changed(),
                Err(error) => eprintln!("open windows: {error}"),
            })?;
        watcher.watch(&self.directory, RecursiveMode::NonRecursive)?;
        *self.watcher.lock().unwrap_or_else(PoisonError::into_inner) = Some(watcher);
        Ok(())
    }

    /// This process's window shows `workspace` (empty: the launcher), or is closed (`None`).
    pub fn set(&self, workspace: Option<&str>) -> io::Result<()> {
        let text = match workspace {
            Some(workspace) => serde_json::to_string(&Shown {
                workspace: workspace.to_owned(),
            })?,
            None => String::new(),
        };
        let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        own.set_len(0)?;
        own.rewind()?;
        own.write_all(text.as_bytes())
    }

    /// Every open window, in the order of the menu. Removes what ended processes left.
    pub fn list(&self) -> Vec<OpenWindow> {
        let shown: Vec<(u32, String)> = fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let process = entry.file_name().to_str()?.parse().ok()?;
                Some((process, shown_workspace(&entry.path())?))
            })
            .collect();
        labelled(shown)
    }

    /// Asks `process` to bring its window to the front.
    pub fn ask(&self, process: u32) -> io::Result<()> {
        fs::write(self.request_of(process), [])
    }

    /// Whether another process asked for this one's window since the last call.
    pub fn asked(&self) -> bool {
        fs::remove_file(self.request_of(self.process)).is_ok()
    }

    /// Gives the place up, as the process ends.
    pub fn leave(&self) {
        *self.watcher.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let _ = fs::remove_file(self.directory.join(self.process.to_string()));
    }

    fn request_of(&self, process: u32) -> PathBuf {
        self.directory.join(format!("{process}.show"))
    }
}

/// The workspace the file at `path` names, or `None` when its process has no window open or ended
/// (its file is then removed).
fn shown_workspace(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    match file.try_lock() {
        Err(TryLockError::WouldBlock) => {}
        Ok(()) => {
            let _ = fs::remove_file(path);
            return None;
        }
        Err(TryLockError::Error(_)) => return None,
    }
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    Some(serde_json::from_str::<Shown>(&text).ok()?.workspace)
}

/// The windows by the name of their workspace's folder; two of one name also say the folder each
/// is in.
fn labelled(shown: Vec<(u32, String)>) -> Vec<OpenWindow> {
    let name = |workspace: &str| {
        Path::new(workspace)
            .file_name()
            .map_or("Kition Desktop".to_owned(), |name| {
                name.to_string_lossy().into_owned()
            })
    };
    let names: Vec<String> = shown.iter().map(|(_, workspace)| name(workspace)).collect();
    let mut windows: Vec<OpenWindow> = shown
        .iter()
        .zip(&names)
        .map(|((process, workspace), own)| {
            let alone = names.iter().filter(|other| *other == own).count() == 1;
            let folder = Path::new(workspace)
                .parent()
                .filter(|_| !alone)
                .map(|folder| format!(" \u{2014} {}", folder.display()));
            OpenWindow {
                process: *process,
                label: format!("{own}{}", folder.unwrap_or_default()),
            }
        })
        .collect();
    windows.sort_by_key(|window| (window.label.to_lowercase(), window.process));
    windows
}

/// The id of the Window menu's row of the window of `process`.
pub fn row_id(process: u32) -> String {
    format!("{ROW}{process}")
}

/// The process whose window the row `id` names, if it names one.
pub fn process_of_row(id: &str) -> Option<u32> {
    id.strip_prefix(ROW)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;

    type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn labels(windows: &OpenWindows) -> Vec<(u32, String)> {
        windows
            .list()
            .into_iter()
            .map(|window| (window.process, window.label))
            .collect()
    }

    #[test]
    fn every_process_lists_the_open_windows_of_all() -> Result {
        let dir = tempfile::tempdir()?;
        let notes = OpenWindows::join(dir.path(), 11)?;
        let work = OpenWindows::join(dir.path(), 12)?;
        assert_eq!(labels(&notes), [], "no window is open yet");

        notes.set(Some("/Users/alice/notes"))?;
        work.set(Some("/Users/alice/Client Work"))?;
        let both = [(12, "Client Work".to_owned()), (11, "notes".to_owned())];
        assert_eq!(labels(&notes), both);
        assert_eq!(labels(&work), both);

        // Another workspace in the window, then the launcher, then the window closed.
        work.set(Some("/Users/alice/a"))?;
        assert_eq!(
            labels(&notes),
            [(12, "a".to_owned()), (11, "notes".to_owned())]
        );
        work.set(Some(""))?;
        assert_eq!(
            labels(&notes),
            [(12, "Kition Desktop".to_owned()), (11, "notes".to_owned())]
        );
        work.set(None)?;
        assert_eq!(labels(&notes), [(11, "notes".to_owned())]);

        work.set(Some("/Users/alice/a"))?;
        work.leave();
        assert_eq!(labels(&notes), [(11, "notes".to_owned())]);
        Ok(())
    }

    #[test]
    fn two_workspaces_of_one_name_say_their_folders() {
        let windows = labelled(vec![
            (1, "/clients/b/site".into()),
            (2, "/clients/a/site".into()),
            (3, "/clients/a".into()),
        ]);
        let labels: Vec<_> = windows
            .iter()
            .map(|window| (window.process, window.label.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                (3, "a"),
                (2, "site \u{2014} /clients/a"),
                (1, "site \u{2014} /clients/b")
            ]
        );
    }

    #[test]
    fn a_process_that_ended_without_leaving_is_removed() -> Result {
        let dir = tempfile::tempdir()?;
        let notes = OpenWindows::join(dir.path(), 11)?;
        notes.set(Some("/notes"))?;
        let crashed = OpenWindows::join(dir.path(), 12)?;
        crashed.set(Some("/work"))?;
        assert_eq!(notes.list().len(), 2);
        // The operating system lets go of the lock when the process ends; its file stays.
        drop(crashed);
        let left = dir.path().join(DIRECTORY).join("12");
        assert!(left.exists());
        // A program that another test starts at this moment holds the lock as well, until it runs:
        // then the window counts as open. The first list made while nobody holds it is right.
        let free = || File::open(&left).is_ok_and(|file| file.try_lock().is_ok());
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let was_free = free();
            if labels(&notes) == [(11, "notes".to_owned())] {
                break;
            }
            assert!(!(was_free && free()), "a window nobody holds was listed");
            assert!(Instant::now() < until, "the lock was held all the time");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!left.exists());
        Ok(())
    }

    #[test]
    fn a_window_asked_for_hears_it_once() -> Result {
        let dir = tempfile::tempdir()?;
        let notes = OpenWindows::join(dir.path(), 11)?;
        let work = OpenWindows::join(dir.path(), 12)?;
        let (sender, receiver) = mpsc::channel();
        work.watch(move || {
            let _ = sender.send(());
        })?;
        notes.ask(12)?;
        receiver.recv_timeout(Duration::from_secs(20))?;
        assert!(!notes.asked(), "the other window was asked for");
        assert!(work.asked());
        assert!(!work.asked());

        // A request left for an ended process does not raise the next one of its id.
        notes.ask(13)?;
        assert!(!OpenWindows::join(dir.path(), 13)?.asked());
        Ok(())
    }

    #[test]
    fn a_row_names_the_process_of_its_window() {
        assert_eq!(process_of_row(&row_id(4321)), Some(4321));
        assert_eq!(process_of_row("window:center"), None);
        assert_eq!(process_of_row("open-window:x"), None);
    }
}
