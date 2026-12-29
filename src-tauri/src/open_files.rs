//! Files handed to Kition by Finder or Explorer. Only the native shell sees the source paths.
//! Keep them until a workspace is ready, even if no window or event listener exists yet.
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
use std::sync::{Mutex, OnceLock, PoisonError};

use kition_document_store::Access;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::desktop::{Desktop, MAIN_WINDOW, blocking};
use crate::kit_files::workspace_relative;
use crate::originals;
use crate::workspace::guarded::SAVE_CONFLICT;
use crate::workspace::safety::{invalid, replace_atomically};
use crate::workspace::{earlier_design, files, formats};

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
    /// version it has before the tab reads it. `earlier` is the name of the file it was made of
    /// (`earlier_design::to_mockup`), for the person to be told.
    External {
        external: String,
        name: String,
        version: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        earlier: Option<String>,
    },
    Failed {
        name: String,
        error: String,
    },
}

/// The files outside the workspace whose tabs are open, by token.
fn external_files() -> &'static Mutex<HashMap<String, PathBuf>> {
    static FILES: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    FILES.get_or_init(Mutex::default)
}

/// The token of the external file `path`: the one it has while its tab is open, so a second
/// request shows that tab again.
fn external_token(path: PathBuf) -> String {
    let mut files = external_files()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some((token, _)) = files.iter().find(|(_, known)| **known == path) {
        return token.clone();
    }
    let token = uuid::Uuid::new_v4().to_string();
    files.insert(token.clone(), path);
    token
}

pub(crate) fn external_path(token: &str) -> Result<PathBuf, String> {
    external_files()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(token)
        .cloned()
        .ok_or_else(|| "this file is not open any more".to_owned())
}

/// The bytes of the external file `token`, as they are on disk now.
#[tauri::command]
pub async fn read_external_file(token: String) -> Result<tauri::ipc::Response, String> {
    let path = external_path(&token)?;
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
pub async fn stamp_external_file(token: String) -> Result<Option<String>, String> {
    let path = external_path(&token)?;
    blocking(move || version_of(&path)).await
}

/// Saves the external file the header `kition-external-file` names in its place: the raw body is
/// the whole file. The header `kition-external-expected` holds the version it replaces
/// (`save_and_keep`), and `kition-external-protects` says that the file gets its password. Answers the
/// version written.
#[tauri::command]
pub async fn write_external_file(
    desktop: State<'_, Desktop>,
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
    let path = external_path(header("kition-external-file").unwrap_or_default())?;
    let expected = header("kition-external-expected").map(str::to_owned);
    let protects = header("kition-external-protects").is_some();
    let bytes = bytes.clone();
    let shared = desktop.shared_data_dir.clone();
    blocking(move || save_and_keep(&shared, &path, expected.as_deref(), &bytes, protects)).await
}

/// Its tab closed: the page can no longer read or save the file.
#[tauri::command]
pub fn forget_external_file(token: String) {
    external_files()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&token);
}

fn open_file(root: &Path, source: &Path, name: &str) -> io::Result<OpenResult> {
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
    // One in the workspace is looked at when its tab opens (`files::renew_document`).
    let made = earlier_design::to_mockup(&real_source)?;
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
        external: external_token(source),
        version,
        earlier,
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

/// `result` as it is, unless it is an outside file that is a copy someone sent: that one is brought
/// into the workspace (`files::receive_copy`).
fn receive_copy(root: &Path, access: Access, result: OpenResult) -> OpenResult {
    let OpenResult::External {
        external,
        name,
        version,
        earlier,
    } = result
    else {
        return result;
    };
    let received = external_path(&external)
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
            forget_external_file(external);
            OpenResult::Received {
                received: path,
                aside,
                incomplete,
            }
        }
        Err(error) => {
            forget_external_file(external);
            OpenResult::Failed {
                name,
                error: error.to_string(),
            }
        }
    }
}

#[tauri::command]
pub async fn take_open_files(
    app: AppHandle,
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
    blocking(move || {
        let access = Access::of(&app.state::<Desktop>().store_locks.lock_for(&root));
        Ok(open_batch(&root, paths)
            .into_iter()
            .map(|result| receive_copy(&root, access, result))
            .collect())
    })
    .await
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
        assert_eq!(
            fs::read(external_path(external).map_err(invalid)?)?,
            b"outside"
        );
        // Opened again while its tab is open: the same token, so the same tab.
        let again = open_batch(&root, vec![outside.clone()]);
        assert!(
            matches!(&again[0], OpenResult::External { external: token, .. } if token == external)
        );
        forget_external_file(external.clone());
        assert!(external_path(external).is_err());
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
        let mut results = open_batch(&root, vec![sent.clone(), plain])
            .into_iter()
            .map(|result| receive_copy(&root, Access::Writer, result));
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
}
