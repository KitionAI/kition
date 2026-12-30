//! Files handed to Kition by Finder or Explorer. Only the native shell sees the source paths.
//! Keep them until a workspace is ready, even if no window or event listener exists yet.
//!
//! A file goes to the window whose workspace it is in, else to the front one, and waits there until
//! the page takes it.
//!
//! A file in the workspace opens in its place. A file anywhere else opens where it is too, in a
//! tab of its own (as an editor opens any file it is given): nothing is copied into the workspace.
//! The page gets a token for it, never its path; it reads the file and saves it back through that
//! token until its tab closes. Such a tab has no place in the workspace's tree, history, document
//! store or agent: it is a look at a file, and its saves go to that file.
//!
//! A copy someone sent (a Kition package, `workspace::package`) is the exception: its document
//! needs the pictures and files that came with it, so it is unpacked into the workspace and opens
//! there, and the file it came in stays as it is.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kition_document_store::Access;
use kition_workspace::earlier_design;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::desktop::{Desktop, blocking};
use crate::kit_files::workspace_relative;
use crate::originals;
use crate::windows::{Here, Windows};
use crate::workspace::guarded::SAVE_CONFLICT;
use crate::workspace::safety::{invalid, replace_atomically};
use crate::workspace::{files, formats};

/// The files handed over before Kition's windows were there.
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
    let shows_only = paths.peek().is_none();
    pending.enqueue(paths);
    // Finder can deliver the first event before setup has restored the workspaces and started
    // their runtimes. Let setup create those windows. Later requests can reopen a closed one.
    if !pending.ready.load(Ordering::Acquire) {
        return;
    }
    if shows_only {
        crate::window::show_front(app);
    }
    hand_out(app);
}

/// The windows are there: they get the files handed over so far, and later ones at once.
pub fn windows_ready(app: &AppHandle) {
    app.state::<OpenFiles>()
        .ready
        .store(true, Ordering::Release);
    hand_out(app);
}

fn hand_out(app: &AppHandle) {
    let paths = app.state::<OpenFiles>().take();
    for desktop in give(&app.state::<Windows>(), paths) {
        // The event is a wake-up only. The renderer also checks the queue after subscribing.
        let _ = app.emit_to(&desktop.label, "desktop:open-files", ());
        if let Err(error) = crate::window::show(app, &desktop) {
            eprintln!("failed to show the window a file opens in: {error}");
        }
    }
}

/// Gives each of `paths` to its window, and answers the windows that got one.
fn give(windows: &Windows, paths: Vec<PathBuf>) -> Vec<Arc<Desktop>> {
    let mut given: Vec<Arc<Desktop>> = Vec::new();
    for path in paths {
        let Some(desktop) = windows.holding(&path).or_else(|| windows.front()) else {
            tracing::warn!("a file is not opened: Kition has no window any more");
            continue;
        };
        desktop
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path);
        if !given.iter().any(|other| Arc::ptr_eq(other, &desktop)) {
            given.push(desktop);
        }
    }
    given
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum OpenResult {
    /// A workspace file, by its workspace path.
    Opened {
        path: String,
    },
    /// A copy someone sent, brought into the workspace: its document's path there, the files it
    /// links that had to go into a folder beside it, and whether its comments and version history
    /// did not come in.
    Received {
        received: String,
        aside: Vec<String>,
        incomplete: bool,
    },
    /// A file outside the workspace, by the token its tab reads and saves it through, and the
    /// version it has before the tab reads it. `earlier` is the name of the file it is the copy of
    /// (`earlier_design::to_mockup`), for the person to be told.
    External {
        external: String,
        name: String,
        version: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        earlier: Option<String>,
    },
    /// A file outside the workspace that no Kition opens any more, by its token: its tab says so and
    /// shows where the file is. Nobody reads it, whatever its size.
    Retired {
        retired: String,
        name: String,
    },
    /// An earlier design outside the workspace, `earlier`, whose copy cannot be written beside it
    /// (`error`): the copy opens unsaved as `name`, its bytes from `read_renewed_document`.
    Unsaved {
        unsaved: String,
        name: String,
        earlier: String,
        error: String,
    },
    Failed {
        name: String,
        error: String,
    },
}

/// The files outside the workspace whose tabs are open in a window, by token.
#[derive(Default)]
pub struct ExternalFiles(Mutex<HashMap<String, PathBuf>>);

impl ExternalFiles {
    fn files(&self) -> MutexGuard<'_, HashMap<String, PathBuf>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The token of the external file `path`: the one it has while its tab is open, so a second
    /// request shows that tab again.
    pub fn token(&self, path: PathBuf) -> String {
        let known = self
            .files()
            .iter()
            .find(|(_, known)| **known == path)
            .map(|(token, _)| token.clone());
        known.unwrap_or_else(|| self.own_token(path))
    }

    /// A token of its own for one more tab of the external file `path`.
    fn own_token(&self, path: PathBuf) -> String {
        let token = uuid::Uuid::new_v4().to_string();
        self.files().insert(token.clone(), path);
        token
    }

    pub fn path(&self, token: &str) -> Result<PathBuf, String> {
        self.files()
            .get(token)
            .cloned()
            .ok_or_else(|| "this file is not open any more".to_owned())
    }

    fn forget(&self, token: &str) {
        self.files().remove(token);
    }

    /// The page is gone, and all its tabs.
    pub fn forget_all(&self) {
        self.files().clear();
    }
}

/// The bytes of the external file `token`, as they are on disk now.
#[tauri::command]
pub async fn read_external_file(here: Here, token: String) -> Result<tauri::ipc::Response, String> {
    let path = here.external.path(&token)?;
    let bytes = blocking(move || fs::read(&path)).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The version of the file at `path` as it is on disk now, from its time and size; `None` when it
/// is not there.
fn version_of(path: &Path) -> io::Result<Option<String>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let time = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    Ok(Some(format!("{time}-{}", metadata.len())))
}

/// Refuses a save over a file that is no more the version `expected`, the one the editor read or last
/// wrote.
fn unchanged(path: &Path, expected: Option<&str>) -> io::Result<()> {
    if let (Some(expected), Some(now)) = (expected, version_of(path)?)
        && now != expected
    {
        return Err(io::Error::other(SAVE_CONFLICT));
    }
    Ok(())
}

/// Replaces the file at `path` with `bytes` and answers its new version, unless it changed since
/// `expected` (`unchanged`).
fn save_external(path: &Path, expected: Option<&str>, bytes: &[u8]) -> io::Result<String> {
    unchanged(path, expected)?;
    // Asked again once the bytes are on the disk: a large file on a slow disk takes a while.
    replace_atomically(path, bytes, || unchanged(path, expected))?;
    Ok(version_of(path)?.unwrap_or_default())
}

/// `save_external`, with the file as it was before Kition wrote over it kept (`crate::originals`). The
/// save goes on when it cannot be kept: refusing it would cost the person the work in the editor.
/// `protects`: the bytes give the file its password, so no copy anybody could read is kept (kition-sdk's
/// document-data standard, D21).
fn save_and_keep(
    shared_data_dir: &Path,
    path: &Path,
    expected: Option<&str>,
    bytes: &[u8],
    protects: bool,
) -> io::Result<String> {
    unchanged(path, expected)?;
    let originals = || originals::outside(shared_data_dir, path);
    if path.exists()
        && !protects
        && let Err(error) = originals().and_then(|originals| originals.keep(path))
    {
        tracing::warn!(
            "a file outside the workspace is saved without keeping it as it was: {error}"
        );
    }
    let version = save_external(path, expected, bytes)?;
    if let Err(error) = originals().and_then(|originals| originals.written(path)) {
        tracing::warn!("a file outside the workspace is not recorded as Kition's own: {error}");
    }
    Ok(version)
}

/// The version of the external file `token` on disk now; `null` when it is not there.
#[tauri::command]
pub async fn stamp_external_file(here: Here, token: String) -> Result<Option<String>, String> {
    let path = here.external.path(&token)?;
    blocking(move || version_of(&path)).await
}

/// Saves the external file the header `kition-external-file` names in its place: the raw body is
/// the whole file. The header `kition-external-expected` holds the version it replaces
/// (`save_and_keep`), and `kition-external-protects` says that the file gets its password. Answers the
/// version written.
#[tauri::command]
pub async fn write_external_file(
    here: Here,
    request: tauri::ipc::Request<'_>,
) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("write_external_file takes the file as raw bytes".into());
    };
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    let path = here
        .external
        .path(header("kition-external-file").unwrap_or_default())?;
    let expected = header("kition-external-expected").map(str::to_owned);
    let protects = header("kition-external-protects").is_some();
    let bytes = bytes.clone();
    let writing = here.writing().await?;
    let shared = Arc::clone(&here.shared);
    blocking(move || {
        let _writing = writing;
        // Another window may have the file open too.
        shared.guarded.exclusive(&path, || {
            save_and_keep(
                &shared.data_dir,
                &path,
                expected.as_deref(),
                &bytes,
                protects,
            )
        })
    })
    .await
}

/// Shows the external file `token` in the system's file manager; `false` when it is not there.
#[tauri::command]
pub fn reveal_external_file(app: AppHandle, here: Here, token: String) -> Result<bool, String> {
    let path = here.external.path(&token)?;
    if !path.is_file() {
        return Ok(false);
    }
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|error| error.to_string())?;
    Ok(true)
}

/// A file outside the workspace a tab saves to.
#[derive(Debug, Serialize)]
pub struct KeptOpen {
    external: String,
    /// The version the tab wrote.
    version: Option<String>,
}

/// The first save of a new document went to `path`, outside the workspace: the file is its tab's from
/// now on, by a token of the tab's own. What the tab wrote is no original to keep.
fn keep_open(open: &ExternalFiles, shared_data_dir: &Path, path: PathBuf) -> io::Result<KeptOpen> {
    let version = version_of(&path)?;
    if let Err(error) =
        originals::outside(shared_data_dir, &path).and_then(|originals| originals.written(&path))
    {
        tracing::warn!("a file outside the workspace is not recorded as Kition's own: {error}");
    }
    let external = open.own_token(path);
    Ok(KeptOpen { external, version })
}

/// Keeps the file `write_chosen_file` wrote with a receipt, `token`, open for the tab that wrote it.
#[tauri::command]
pub async fn keep_written_file(here: Here, token: String) -> Result<KeptOpen, String> {
    let writing = here.writing().await?;
    let path = here
        .places
        .take_written(&token)
        .ok_or_else(|| "this place was not written".to_owned())?;
    blocking(move || {
        let _writing = writing;
        keep_open(&here.external, &here.shared.data_dir, path)
    })
    .await
}

/// Its tab closed: the page can no longer read or save the file.
#[tauri::command]
pub fn forget_external_file(here: Here, token: String) {
    here.external.forget(&token);
}

fn open_file(
    open: &ExternalFiles,
    root: &Path,
    source: &Path,
    name: &str,
) -> io::Result<OpenResult> {
    if !source.is_absolute() || !formats::is_supported(name) || name.starts_with('.') {
        return Err(invalid("unsupported workspace file type"));
    }
    if !fs::symlink_metadata(source)?.is_file() {
        return Err(invalid("expected a regular file"));
    }
    // Also recognize a workspace reached through a different spelling of its root (e.g. /tmp
    // on macOS). A hidden or unsafe workspace path must never fall through to an outside file.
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
        });
    }
    if formats::infer_format(name) == "retired" {
        return Ok(OpenResult::Retired {
            retired: open.token(real_source),
            name: name.to_owned(),
        });
    }
    // One in the workspace is looked at when its tab opens (`renewal::renew_document`).
    let made = match earlier_design::to_mockup(&real_source, None) {
        Ok(made) => made.map(|copy| copy.path),
        // One too large for its editor has no copy anywhere.
        Err(error)
            if error.kind() != io::ErrorKind::FileTooLarge
                && matches!(earlier_design::is_earlier(&real_source), Ok(true)) =>
        {
            return Ok(OpenResult::Unsaved {
                name: earlier_design::copy_name(&real_source),
                unsaved: open.token(real_source),
                earlier: name.to_owned(),
                error: error.to_string(),
            });
        }
        Err(error) => return Err(error),
    };
    let earlier = made.is_some().then(|| name.to_owned());
    let source = made.unwrap_or(real_source);
    let version = version_of(&source)?;
    Ok(OpenResult::External {
        name: source
            .file_name()
            .filter(|_| earlier.is_some())
            .map_or_else(
                || name.to_owned(),
                |made| made.to_string_lossy().into_owned(),
            ),
        external: open.token(source),
        version,
        earlier,
    })
}

fn open_batch(open: &ExternalFiles, root: &Path, paths: Vec<PathBuf>) -> Vec<OpenResult> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .map(|path| {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            open_file(open, root, &path, name).unwrap_or_else(|error| OpenResult::Failed {
                name: name.to_owned(),
                error: error.to_string(),
            })
        })
        .collect()
}

/// `result` as it is, unless it is an outside file that is a copy someone sent: that one is brought
/// into the workspace (`files::receive_copy`).
fn receive_copy(
    open: &ExternalFiles,
    root: &Path,
    access: Access,
    result: OpenResult,
) -> OpenResult {
    let OpenResult::External {
        external,
        name,
        version,
        earlier,
    } = result
    else {
        return result;
    };
    let received = open
        .path(&external)
        .map_err(io::Error::other)
        .and_then(|source| files::receive_copy(root, &source, &name, access));
    match received {
        Ok(None) => OpenResult::External {
            external,
            name,
            version,
            earlier,
        },
        Ok(Some(files::Imported {
            path,
            aside,
            incomplete,
        })) => {
            open.forget(&external);
            OpenResult::Received {
                received: path,
                aside,
                incomplete,
            }
        }
        Err(error) => {
            open.forget(&external);
            OpenResult::Failed {
                name,
                error: error.to_string(),
            }
        }
    }
}

#[tauri::command]
pub async fn take_open_files(here: Here, expected_root: String) -> Result<Vec<OpenResult>, String> {
    let writing = here.writing().await?;
    let root = here.workspace_root();
    if root != Path::new(&expected_root) {
        return Err(files::WORKSPACE_CHANGED.to_owned());
    }
    let paths = std::mem::take(&mut *here.waiting.lock().unwrap_or_else(PoisonError::into_inner));
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    blocking(move || {
        let _writing = writing;
        let access = Access::of(&here.store_locks.lock_for(&root));
        Ok(open_batch(&here.external, &root, paths)
            .into_iter()
            .map(|result| receive_copy(&here.external, &root, access, result))
            .collect())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::tests::kition;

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
    fn opens_workspace_files_in_place_and_outside_files_where_they_are() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path().join("workspace");
        fs::create_dir_all(root.join("sub"))?;
        fs::create_dir_all(root.join(".kition"))?;
        let existing = root.join("sub/Plan.DOCX");
        let hidden = root.join(".kition/data.txt");
        let outside = folder.path().join("Room.kscene");
        fs::write(&existing, b"inside")?;
        fs::write(&hidden, b"private")?;
        fs::write(&outside, b"outside")?;
        let open = ExternalFiles::default();
        let results = open_batch(
            &open,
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
        assert!(matches!(&results[0], OpenResult::Opened { path } if path == "sub/Plan.DOCX"));
        assert!(matches!(&results[1], OpenResult::Failed { .. }));
        assert!(matches!(&results[2], OpenResult::Failed { .. }));
        let OpenResult::External {
            external,
            name,
            version,
            earlier: None,
        } = &results[3]
        else {
            panic!(
                "expected the outside file to open where it is: {:?}",
                results[3]
            );
        };
        assert_eq!(name, "Room.kscene");
        assert_eq!(*version, version_of(&outside)?);
        assert!(matches!(&results[4], OpenResult::Failed { .. }));
        assert_eq!(results.len(), 5);
        // Nothing is copied into the workspace; the token reads and saves the file in its place.
        assert!(!root.join("Room.kscene").exists());
        assert_eq!(fs::read(open.path(external).map_err(invalid)?)?, b"outside");
        // Opened again while its tab is open: the same token, so the same tab.
        let again = open_batch(&open, &root, vec![outside.clone()]);
        assert!(
            matches!(&again[0], OpenResult::External { external: token, .. } if token == external)
        );
        open.forget(external);
        assert!(open.path(external).is_err());
        assert_eq!(fs::read(outside)?, b"outside");
        Ok(())
    }

    /// regressions/issue-sent-copy-opened-outside: a board sent with Send a Copy and opened from
    /// Finder went to its editor packed, which cannot read it.
    #[test]
    fn a_sent_copy_opened_outside_is_brought_into_the_workspace() -> io::Result<()> {
        use crate::workspace::{assets, package};
        let folder = tempfile::tempdir()?;
        let (from, root) = (folder.path().join("theirs"), folder.path().join("mine"));
        fs::create_dir_all(&from)?;
        fs::create_dir_all(root.join("clips"))?;
        fs::write(root.join("clips/a.mov"), b"mine")?;
        let hash = assets::put(&from, b"picture", "image/png", None)?;
        let packed = package::pack(
            &from,
            &package::PackRequest {
                file_name: "Roadmap.kboard",
                kit: "kit.board",
                document: format!("board kition-asset:{hash}").as_bytes(),
                references: &std::collections::BTreeSet::from([hash.clone()]),
                text: false,
                linked: &[package::LinkedFile {
                    path: "clips/a.mov".to_owned(),
                    bytes: b"theirs".to_vec(),
                }],
                comments: None,
            },
        )?;
        let sent = folder.path().join("Roadmap.kboard");
        let plain = folder.path().join("Room.kscene");
        fs::write(&sent, &packed.bytes)?;
        fs::write(&plain, b"outside")?;
        let open = ExternalFiles::default();
        let mut results = open_batch(&open, &root, vec![sent.clone(), plain])
            .into_iter()
            .map(|result| receive_copy(&open, &root, Access::Writer, result));
        let Some(OpenResult::Received {
            received, aside, ..
        }) = results.next()
        else {
            panic!("the copy is brought in");
        };
        assert_eq!(received, "Roadmap.kboard");
        assert_eq!(aside, ["Roadmap files/a.mov"]);
        assert!(fs::read(root.join(&received))?.starts_with(b"board "));
        assert!(assets::has(&root, &hash)?);
        assert_eq!(fs::read(root.join("clips/a.mov"))?, b"mine");
        assert_eq!(fs::read(&sent)?, packed.bytes, "the file sent stays");
        assert!(matches!(results.next(), Some(OpenResult::External { .. })));
        Ok(())
    }

    /// regressions/issue-earlier-design-keeps-its-file: the design went to the Trash.
    #[cfg(unix)]
    #[test]
    fn an_earlier_design_outside_opens_as_its_copy_and_stays() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        const DESIGN: &[u8] =
            include_bytes!("../../crates/kition-workspace/tests/fixtures/earlier/App.kdesign");
        let folder = tempfile::tempdir()?;
        let root = folder.path().join("workspace");
        let sent = folder.path().join("sent");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&sent)?;
        let design = sent.join("App.kdesign");
        fs::write(&design, DESIGN)?;
        let files = ExternalFiles::default();
        let open = || open_batch(&files, &root, vec![design.clone()]).remove(0);

        // Its folder takes no file: the copy opens unsaved, and the person is told why.
        fs::set_permissions(&sent, fs::Permissions::from_mode(0o555))?;
        let refused = open();
        fs::set_permissions(&sent, fs::Permissions::from_mode(0o755))?;
        let OpenResult::Unsaved {
            unsaved,
            name,
            earlier,
            error,
        } = refused
        else {
            panic!("the copy opens unsaved: {refused:?}");
        };
        assert_eq!(
            (name.as_str(), earlier.as_str()),
            ("App.kmockup", "App.kdesign")
        );
        assert!(!error.is_empty());
        let bytes = files
            .path(&unsaved)
            .map_err(invalid)
            .and_then(|path| crate::workspace::renewal::renewed_bytes(&path, None))?;
        assert_eq!(fs::read_dir(&sent)?.count(), 1);

        for _ in 0..2 {
            let OpenResult::External {
                external,
                name,
                earlier,
                ..
            } = open()
            else {
                panic!("the copy opens where it is");
            };
            assert_eq!(
                (name.as_str(), earlier.as_deref()),
                ("App.kmockup", Some("App.kdesign"))
            );
            assert_eq!(fs::read(files.path(&external).map_err(invalid)?)?, bytes);
        }
        assert_eq!(fs::read(&design)?, DESIGN);
        assert_eq!(fs::read_dir(&sent)?.count(), 2);
        assert_eq!(fs::read_dir(&root)?.count(), 0);
        Ok(())
    }

    #[test]
    fn a_file_goes_to_the_window_of_its_workspace() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let windows = kition(data.path(), &["main", "workspace-1", "workspace-2"]);
        let folder = |name: &str| -> io::Result<PathBuf> {
            let folder = data.path().join(name);
            fs::create_dir_all(&folder)?;
            Ok(folder)
        };
        let (notes, work) = (folder("notes")?, folder("work")?);
        for (label, workspace) in [("workspace-1", &notes), ("workspace-2", &work)] {
            windows.in_front(label);
            if let Some(desktop) = windows.of(label) {
                desktop.show_workspace(&workspace.to_string_lossy());
            }
        }
        let outside = data.path().join("Budget.xlsx");
        let files = vec![
            notes.join("a.kidoc"),
            outside.clone(),
            notes.join("b.kidoc"),
        ];
        let given: Vec<_> = give(&windows, files)
            .iter()
            .map(|desktop| desktop.label.clone())
            .collect();
        assert_eq!(given, ["workspace-1", "workspace-2"]);
        let waiting = |label: &str| {
            let desktop = windows.of(label);
            desktop.map(|desktop| {
                desktop
                    .waiting
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            })
        };
        assert_eq!(
            waiting("workspace-1"),
            Some(vec![notes.join("a.kidoc"), notes.join("b.kidoc")])
        );
        // One in no workspace goes to the front window.
        assert_eq!(waiting("workspace-2"), Some(vec![outside]));
        assert_eq!(waiting("main"), Some(Vec::new()));
        Ok(())
    }

    #[test]
    fn two_windows_hold_one_outside_file_apart() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path().join("workspace");
        fs::create_dir_all(&root)?;
        let outside = folder.path().join("Budget.xlsx");
        fs::write(&outside, b"as opened")?;
        let windows = [ExternalFiles::default(), ExternalFiles::default()];
        let tokens: Vec<String> = windows
            .iter()
            .filter_map(
                |open| match open_batch(open, &root, vec![outside.clone()]).pop() {
                    Some(OpenResult::External { external, .. }) => Some(external),
                    _ => None,
                },
            )
            .collect();
        let [first, second] = &windows;
        // Neither window reads or saves through the other's token.
        assert!(first.path(&tokens[1]).is_err());
        assert!(second.path(&tokens[0]).is_err());
        first.forget(&tokens[0]);
        assert!(first.path(&tokens[0]).is_err());
        assert_eq!(
            fs::read(second.path(&tokens[1]).map_err(invalid)?)?,
            b"as opened"
        );
        Ok(())
    }

    #[test]
    fn a_save_never_replaces_an_outside_file_changed_since_it_was_read() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("Budget.xlsx");
        fs::write(&path, b"as opened")?;
        let opened = version_of(&path)?;
        assert!(opened.is_some());
        fs::write(&path, b"changed by another app")?;
        let refused = save_external(&path, opened.as_deref(), b"mine");
        assert_eq!(
            refused.err().map(|error| error.to_string()).as_deref(),
            Some(SAVE_CONFLICT)
        );
        assert_eq!(fs::read(&path)?, b"changed by another app");
        // Kept over the change on purpose: the editor then names the version it saw.
        let seen = version_of(&path)?;
        let saved = save_external(&path, seen.as_deref(), b"mine")?;
        assert_eq!(fs::read(&path)?, b"mine");
        assert_eq!(version_of(&path)?.as_deref(), Some(saved.as_str()));
        // The next save goes over its own; a file moved away is written again.
        save_external(&path, Some(&saved), b"mine too")?;
        fs::remove_file(&path)?;
        assert_eq!(version_of(&path)?, None);
        save_external(&path, Some(&saved), b"again")?;
        assert_eq!(fs::read(&path)?, b"again");
        Ok(())
    }

    #[test]
    fn the_file_as_it_was_is_kept_before_the_first_save() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("Budget.xlsx");
        fs::write(&path, b"as it came")?;
        let kept = |number: usize| -> io::Result<Vec<u8>> {
            let originals = originals::outside(data.path(), &path)?;
            let list = originals.list()?;
            assert_eq!(list.len(), number);
            let copy = folder.path().join("copy.xlsx");
            originals.copy_to(&list[number - 1].sha256, &copy)?;
            let bytes = fs::read(&copy)?;
            fs::remove_file(&copy)?;
            Ok(bytes)
        };
        let saved = save_and_keep(data.path(), &path, None, b"mine", false)?;
        save_and_keep(data.path(), &path, Some(&saved), b"mine too", false)?;
        assert_eq!(kept(1)?, b"as it came");
        // Another program's change is the person's again; one the editor did not see is not
        // replaced, so there is nothing to keep.
        fs::write(&path, b"changed by another app")?;
        assert!(save_and_keep(data.path(), &path, Some(&saved), b"mine again", false).is_err());
        assert_eq!(kept(1)?, b"as it came");
        save_and_keep(data.path(), &path, None, b"mine again", false)?;
        assert_eq!(kept(2)?, b"changed by another app");
        assert_eq!(fs::read(&path)?, b"mine again");
        Ok(())
    }

    /// Case issue-encrypted-save-keeps-a-plain-copy.
    #[test]
    fn a_save_that_gives_the_file_its_password_keeps_no_copy_of_it() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("Budget.pdf");
        fs::write(&path, b"anybody reads this")?;
        save_and_keep(data.path(), &path, None, b"encrypted", true)?;
        assert_eq!(fs::read(&path)?, b"encrypted");
        assert!(originals::outside(data.path(), &path)?.list()?.is_empty());
        Ok(())
    }

    /// A file an earlier Kition opened: named, with a token to show where it is, and not read.
    #[test]
    fn a_file_kition_no_longer_opens_is_only_named() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path().join("workspace");
        fs::create_dir_all(&root)?;
        let path = folder.path().join("Brand.ai");
        fs::write(&path, b"%PDF-1.5")?;
        let open = ExternalFiles::default();
        let results = open_batch(&open, &root, vec![path.clone()]);
        let OpenResult::Retired { retired, name } = &results[0] else {
            return Err(invalid("a retired file"));
        };
        assert_eq!(name, "Brand.ai");
        let there = open.path(retired).map_err(io::Error::other)?;
        assert_eq!(there, fs::canonicalize(&path)?);
        Ok(())
    }

    /// The first save of a new document outside the workspace: its tab saves there from then on, over the
    /// version it wrote, and what it wrote first is no file of another program's.
    #[test]
    fn a_new_document_saved_outside_the_workspace_is_that_file() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("Shop.kmockup");
        fs::write(&path, b"first")?;
        let open = ExternalFiles::default();
        let kept = keep_open(&open, data.path(), path.clone())?;
        assert_eq!(kept.version, version_of(&path)?);
        let there = open.path(&kept.external).map_err(io::Error::other)?;
        assert_eq!(there, path);
        save_and_keep(
            data.path(),
            &there,
            kept.version.as_deref(),
            b"second",
            false,
        )?;
        assert_eq!(fs::read(&path)?, b"second");
        assert!(originals::outside(data.path(), &path)?.list()?.is_empty());
        // Opened again from the system, it is the file this tab has.
        assert_eq!(open.token(path), kept.external);
        Ok(())
    }
}
