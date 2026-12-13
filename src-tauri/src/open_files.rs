//! Files handed to Kition by Finder or Explorer. Only the native shell sees the source paths.
//! Keep them until a workspace is ready, even if no window or event listener exists yet.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::desktop::{Desktop, MAIN_WINDOW, blocking};
use crate::kit_files::workspace_relative;
use crate::request::Request;
use crate::workspace::safety::invalid;
use crate::workspace::{files, formats};

#[derive(Default)]
pub struct OpenFiles {
    paths: Mutex<Vec<PathBuf>>,
    ready: AtomicBool,
}

impl OpenFiles {
    pub fn enqueue(&self, paths: impl IntoIterator<Item = PathBuf>) {
        self.paths
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(paths);
    }

    pub fn window_ready(&self) {
        self.ready.store(true, Ordering::Release);
    }

    fn take(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.paths.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Both the original argv and the single-instance plugin's argv include the executable.
/// Explorer passes absolute paths. Flags, workspace launch parameters and URLs are not paths.
pub fn arguments(argv: &[String]) -> impl Iterator<Item = PathBuf> + '_ {
    argv.iter()
        .skip(1)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(any(target_os = "macos", test))]
pub fn file_urls(urls: Vec<url::Url>) -> impl Iterator<Item = PathBuf> {
    urls.into_iter()
        .filter(|url| url.scheme() == "file" && url.host_str().is_none())
        .filter_map(|url| url.to_file_path().ok())
}

pub fn receive(app: &AppHandle, paths: impl IntoIterator<Item = PathBuf>) {
    let pending = app.state::<OpenFiles>();
    let mut paths = paths.into_iter().peekable();
    if paths.peek().is_some() {
        pending.enqueue(paths);
        // The event is a wake-up only. The renderer also checks the queue after subscribing.
        let _ = app.emit_to(MAIN_WINDOW, "desktop:open-files", ());
    }
    // Finder can deliver the first event before setup has restored the workspace and started
    // the runtime. Let setup create that first window. Later requests can reopen a closed one.
    if pending.ready.load(Ordering::Acquire) {
        crate::window::show_main(app);
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum OpenResult {
    Opened { path: String, imported: bool },
    Failed { name: String, error: String },
}

fn open_file(root: &Path, source: &Path, name: &str) -> io::Result<OpenResult> {
    if !source.is_absolute() || !formats::is_supported(name) || name.starts_with('.') {
        return Err(invalid("unsupported workspace file type"));
    }
    if !fs::symlink_metadata(source)?.is_file() {
        return Err(invalid("expected a regular file"));
    }
    // Also recognize a workspace reached through a different spelling of its root (e.g. /tmp
    // on macOS). A hidden or unsafe workspace path must never fall through to an import.
    let real_root = fs::canonicalize(root)?;
    let real_source = fs::canonicalize(source)?;
    let inside = if source.starts_with(root) {
        Some((root, source))
    } else if real_source.starts_with(&real_root) {
        Some((real_root.as_path(), real_source.as_path()))
    } else {
        None
    };
    if let Some((base, target)) = inside {
        let relative =
            workspace_relative(base, target).ok_or_else(|| invalid("hidden workspace file"))?;
        let resolved = files::resolve_safe(root, &relative, false, false)?;
        if fs::canonicalize(&resolved.absolute)? != real_source {
            return Err(invalid("invalid workspace path"));
        }
        return Ok(OpenResult::Opened {
            path: resolved.relative,
            imported: false,
        });
    }

    let request = Request::new(Some(json!({ "source_path": source, "filename": name })));
    let path = files::import_file_path(root, &request)?;
    Ok(OpenResult::Opened {
        path,
        imported: true,
    })
}

fn open_batch(root: &Path, paths: Vec<PathBuf>) -> Vec<OpenResult> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .map(|path| {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            open_file(root, &path, name).unwrap_or_else(|error| OpenResult::Failed {
                name: name.to_owned(),
                error: error.to_string(),
            })
        })
        .collect()
}

#[tauri::command]
pub async fn take_open_files(
    pending: State<'_, OpenFiles>,
    desktop: State<'_, Desktop>,
    expected_root: String,
) -> Result<Vec<OpenResult>, String> {
    let root = desktop.workspace_root();
    if root != Path::new(&expected_root) {
        return Err(files::WORKSPACE_CHANGED.to_owned());
    }
    let paths = pending.take();
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    blocking(move || Ok(open_batch(&root, paths))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_and_forwarded_arguments_skip_the_executable_flags_and_links() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let first = folder.path().join("第一 份.DOCX");
        let second = folder.path().join("Costs.xlsx");
        let mut argv = vec![
            folder.path().join("Kition.exe").display().to_string(),
            "--user-data-dir=/test".to_owned(),
            "kition://account/callback".to_owned(),
            first.display().to_string(),
        ];
        let pending = OpenFiles::default();
        pending.enqueue(arguments(&argv));
        argv[3] = second.display().to_string();
        pending.enqueue(arguments(&argv));
        assert_eq!(pending.take(), [first, second]);
        assert!(pending.take().is_empty());
        Ok(())
    }

    #[test]
    fn finder_decodes_paths_once_and_ignores_other_schemes()
    -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("演示 # %20.pptx");
        let file = url::Url::from_file_path(&path).map_err(|_| invalid("file URL"))?;
        let urls = vec![
            url::Url::parse("kition://open/file.docx")?,
            file,
            url::Url::parse("https://example.com/a.pdf")?,
        ];
        assert_eq!(file_urls(urls).collect::<Vec<_>>(), [path]);
        Ok(())
    }

    #[test]
    fn opens_in_place_and_imports_a_copy_without_overwriting_or_exposing_hidden_paths()
    -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path().join("workspace");
        fs::create_dir_all(root.join("sub"))?;
        fs::create_dir_all(root.join(".kition"))?;
        let existing = root.join("sub/Plan.DOCX");
        let hidden = root.join(".kition/data.txt");
        let outside = folder.path().join("Plan.xlsx");
        fs::write(&existing, b"inside")?;
        fs::write(&hidden, b"private")?;
        fs::write(&outside, b"outside")?;
        fs::write(root.join("Plan.xlsx"), b"keep")?;
        let results = open_batch(
            &root,
            vec![
                existing,
                hidden,
                root.join("missing.pdf"),
                outside.clone(),
                outside.clone(),
                root.join("tool.exe"),
            ],
        );
        assert!(
            matches!(&results[0], OpenResult::Opened { path, imported: false } if path == "sub/Plan.DOCX")
        );
        assert!(matches!(&results[1], OpenResult::Failed { .. }));
        assert!(matches!(&results[2], OpenResult::Failed { .. }));
        assert!(
            matches!(&results[3], OpenResult::Opened { path, imported: true } if path == "Plan 2.xlsx")
        );
        assert!(matches!(&results[4], OpenResult::Failed { .. }));
        assert_eq!(results.len(), 5);
        assert_eq!(fs::read(root.join("Plan.xlsx"))?, b"keep");
        assert_eq!(fs::read(root.join("Plan 2.xlsx"))?, b"outside");
        assert_eq!(fs::read(outside)?, b"outside");
        assert!(!root.join("Plan.DOCX").exists());
        assert!(!root.join("data.txt").exists());
        Ok(())
    }
}
