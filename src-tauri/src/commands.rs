//! The commands behind `window.kitionDesktop`. Each takes the renderer's
//! request object and returns what the bridge contract promises.

use std::path::{Path, PathBuf};

use kition_document_store::Access;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use crate::desktop::{Desktop, blocking, io_error};
use crate::external::normalize_external_url;
use crate::images::image_bytes;
use crate::proxy::ProxyManager;
use crate::request::Request;
use crate::supervisor::portal_base_url;
use crate::updates::UpdateManager;
use crate::windows::{Here, Windows};
use crate::workspace::{assets, docstore, files, package, renewal, viewstate};
use crate::workspace_window::Placed;
use crate::{desktop_state, feedback, pdf, window, workspace_window};

pub(crate) type CommandResult<T = Value> = Result<T, String>;

pub(crate) fn req(request: Option<Value>) -> Request {
    Request::new(request)
}

fn file_path(path: Option<FilePath>) -> Option<PathBuf> {
    path.and_then(|path| path.into_path().ok())
}

async fn receive<T>(receiver: oneshot::Receiver<T>) -> CommandResult<T> {
    receiver.await.map_err(|_| "dialog was closed".to_owned())
}

async fn save_dialog(
    app: &AppHandle,
    here: &Desktop,
    title: &str,
    default_path: &Path,
) -> CommandResult<Option<PathBuf>> {
    let (sender, receiver) = oneshot::channel();
    let mut builder = app.dialog().file().set_title(title);
    if let Some(parent) = default_path.parent() {
        builder = builder.set_directory(parent);
    }
    if let Some(name) = default_path.file_name() {
        builder = builder.set_file_name(name.to_string_lossy());
    }
    if let Some(window) = here.window(app) {
        builder = builder.set_parent(&window);
    }
    builder.save_file(move |path| {
        let _ = sender.send(file_path(path));
    });
    receive(receiver).await
}

async fn pick_folder(
    app: &AppHandle,
    here: &Desktop,
    title: &str,
    directory: Option<&Path>,
) -> CommandResult<Option<PathBuf>> {
    let (sender, receiver) = oneshot::channel();
    let mut builder = app
        .dialog()
        .file()
        .set_title(title)
        .set_can_create_directories(true);
    if let Some(directory) = directory {
        builder = builder.set_directory(directory);
    }
    if let Some(window) = here.window(app) {
        builder = builder.set_parent(&window);
    }
    builder.pick_folder(move |path| {
        let _ = sender.send(file_path(path));
    });
    receive(receiver).await
}

// --- Runtime, app, and window -------------------------------------------

#[tauri::command]
pub fn desktop_info(app: AppHandle, here: Here) -> Value {
    let env = here.env();
    json!({
        "is_desktop": true,
        "platform": env.platform,
        "backend_base_url": env.backend_base_url(),
        "data_dir": env.data_dir,
        "cache_dir": env.cache_dir,
        "logs_dir": env.logs_dir,
        "uploads_dir": env.uploads_dir,
        "exports_dir": env.exports_dir,
        "workspace_dir": env.workspace_dir,
        "app_version": app.package_info().version.to_string(),
        "supports_secure_storage": true,
    })
}

#[tauri::command]
pub fn backend_status(here: Here) -> Value {
    here.supervisor.status()
}

#[tauri::command]
pub async fn retry_backend_start(here: Here) -> CommandResult {
    // Not while the window changes its workspace, or Kition ends or installs an update.
    let _writing = here.writing().await?;
    here.supervisor.retry().await
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> CommandResult<()> {
    let url = normalize_external_url(&url)?;
    app.opener().open_url(url, None::<&str>).map_err(io_error)
}

#[tauri::command]
pub fn show_notification(app: AppHandle, title: String, message: String) -> CommandResult<()> {
    app.notification()
        .builder()
        .title(title)
        .body(message)
        .show()
        .map_err(io_error)
}

#[tauri::command]
pub async fn window_action(app: AppHandle, here: Here, action: String) -> CommandResult<()> {
    // The page holds itself until it is gone, so it could not wait: it would not answer when it is
    // asked, and one that agreed would open its documents again. The question comes to the front.
    if action == "reload"
        && let Some(asked) = crate::quit::QUIT.under_way()
    {
        if let Some(desktop) = app.state::<Windows>().of(&asked) {
            window::show(&app, &desktop)?;
        }
        return Err("Kition asks whether it may quit; the page is loaded again after that".into());
    }
    window::window_action(&app, &here, &action)
}

fn kits_folder(home: Option<PathBuf>) -> CommandResult<PathBuf> {
    let home = home.ok_or_else(|| "Cannot find the Kition home folder".to_owned())?;
    std::fs::create_dir_all(&home).map_err(io_error)?;
    Ok(home)
}

#[tauri::command]
pub fn open_runtime_path(app: AppHandle, here: Here, kind: String) -> CommandResult<()> {
    let env = here.env();
    let target = match kind.as_str() {
        "data" => env.data_dir,
        "cache" => env.cache_dir,
        "logs" => env.logs_dir,
        "exports" => env.exports_dir,
        // Where the kits' programs and shared files are, for the `kition` command line too.
        "kits" => kits_folder(kition_api::kition_home())?,
        _ => return Ok(()),
    };
    app.opener()
        .open_path(target.to_string_lossy(), None::<&str>)
        .map_err(io_error)
}

#[tauri::command]
pub async fn bootstrap_status(here: Here) -> CommandResult {
    here.shared.bootstrap.status().map_err(io_error)
}

/// `{ state, revision }`: the install-level usage state, `null` before the
/// first write, and the revision a change names.
#[tauri::command]
pub async fn read_desktop_state(here: Here) -> CommandResult {
    let data_dir = here.shared.data_dir.clone();
    blocking(move || desktop_state::read(&data_dir)).await
}

/// `{ id, startedAt }`: this run of the app, shared by all its windows.
#[tauri::command]
pub async fn desktop_session() -> CommandResult {
    Ok(desktop_state::session_json())
}

/// Stores the request's `state` object when the stored usage state is still at
/// `expected_revision`; answers `{ written, state, revision }` (on a lost
/// swap, what is stored now).
#[tauri::command]
pub async fn update_desktop_state(here: Here, request: Option<Value>) -> CommandResult {
    let data_dir = here.shared.data_dir.clone();
    let request = req(request);
    let expected_revision = request.value("expected_revision").and_then(Value::as_u64);
    let next = request.value("state").cloned();
    blocking(move || desktop_state::update(&data_dir, expected_revision, next.as_ref())).await
}

#[tauri::command]
pub async fn submit_feedback(here: Here, request: Option<Value>) -> CommandResult {
    feedback::submit(&here.shared.http(), &portal_base_url(), &req(request)).await
}

/// The name configured on this system account, for the author of a document comment.
#[tauri::command]
pub async fn local_display_name() -> CommandResult<String> {
    blocking(|| {
        let full_name = whoami::fallible::realname().unwrap_or_default();
        if !full_name.trim().is_empty() {
            return Ok(full_name);
        }
        whoami::fallible::username()
    })
    .await
}

// --- Files and clipboard ------------------------------------------------

/// Prints the PDF in the request's raw body with the system's print dialog
/// (KitFiles `files/print`); the `kition-print-title` header names the job,
/// percent-encoded. Answers whether the person printed.
#[tauri::command]
pub async fn print_pdf(
    window: tauri::WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> CommandResult<bool> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("print_pdf takes the PDF as raw bytes".into());
    };
    let title = request
        .headers()
        .get("kition-print-title")
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            percent_encoding::percent_decode_str(value)
                .decode_utf8_lossy()
                .into_owned()
        })
        .unwrap_or_default();
    pdf::print_with_dialog(&window, bytes.clone(), title).await
}

#[tauri::command]
pub async fn copy_image(app: AppHandle, here: Here, request: Option<Value>) -> CommandResult<bool> {
    let bytes = image_bytes(&here.shared.http(), &req(request).str("url")).await?;
    let decoded = image::load_from_memory(&bytes).map_err(|_| "image data is empty".to_owned())?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("image data is empty".into());
    }
    let image = tauri::image::Image::new_owned(rgba.into_raw(), width, height);
    app.clipboard().write_image(&image).map_err(io_error)?;
    Ok(true)
}

/// The image files the person copied in the file manager (`crate::copied_files`).
#[tauri::command]
pub async fn copied_image_files() -> CommandResult {
    blocking(|| Ok(crate::copied_files::read())).await
}

/// The pictures of the text copied in another application (`crate::clipboard_pictures`).
#[tauri::command]
pub async fn clipboard_pictures() -> CommandResult {
    blocking(|| Ok(crate::clipboard_pictures::read())).await
}

// --- Workspace documents ------------------------------------------------

macro_rules! workspace_command {
    ($name:ident, $op:path) => {
        #[tauri::command]
        pub async fn $name(here: Here, request: Option<Value>) -> CommandResult {
            let writing = here.writing().await?;
            let root = here.workspace_root();
            let request = req(request);
            blocking(move || {
                let _writing = writing;
                $op(&root, &request).map(|value| serde_json::to_value(value).unwrap_or_default())
            })
            .await
        }
    };
}

workspace_command!(read_workspace_document, files::read_document);
workspace_command!(create_workspace_document, files::create_document);
workspace_command!(create_workspace_folder, files::create_folder);
workspace_command!(move_workspace_document, files::move_document);
workspace_command!(move_workspace_folder, files::move_folder);
workspace_command!(delete_workspace_document, files::delete_document);
workspace_command!(count_workspace_folder_files, files::count_folder_files);
workspace_command!(delete_workspace_folder, files::delete_folder);

/// `renewal::renew_document`, with the document store a copy's versions go to.
#[tauri::command]
pub async fn renew_workspace_document(here: Here, request: Option<Value>) -> CommandResult {
    let writing = here.writing().await?;
    blocking(move || {
        let _writing = writing;
        let root = here.workspace_root();
        let access = Access::of(&here.store_locks.lock_for(&root));
        renewal::renew_document(&root, &req(request), access)
            .map(|renewed| serde_json::to_value(renewed).unwrap_or_default())
    })
    .await
}

/// `renewal::renewed_bytes` of the workspace file `path`, or of the file outside the workspace
/// `external` names.
#[tauri::command]
pub async fn read_renewed_document(
    here: Here,
    request: Option<Value>,
) -> CommandResult<tauri::ipc::Response> {
    let root = here.workspace_root();
    let request = req(request);
    let external = request
        .string("external")
        .map(|token| here.external.path(&token))
        .transpose()?;
    let bytes = blocking(move || match external {
        Some(path) => renewal::renewed_bytes(&path, None),
        None => {
            let source = files::resolve_safe(&root, &request.str("path"), false, false)?;
            renewal::renewed_bytes(&source.absolute, Some(&root))
        }
    })
    .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// `files::import_file`, with the document store a package's comments part goes to.
#[tauri::command]
pub async fn import_workspace_file(here: Here, request: Option<Value>) -> CommandResult {
    let writing = here.writing().await?;
    blocking(move || {
        let _writing = writing;
        let root = here.workspace_root();
        let access = Access::of(&here.store_locks.lock_for(&root));
        files::import_file(&root, &req(request), access)
    })
    .await
}

#[tauri::command]
pub async fn list_workspace_documents(here: Here) -> CommandResult {
    here.document_list().await
}

#[tauri::command]
pub async fn write_workspace_document(here: Here, request: Option<Value>) -> CommandResult {
    let writing = here.writing().await?;
    blocking(move || {
        let _writing = writing;
        let root = here.workspace_root();
        let request = req(request);
        let resolved = files::writable_document(&root, &request)?;
        here.mark_self_write(&resolved.absolute);
        let expected = request.exact_string("expected_content");
        let content = request.str("content");
        let response = if request.bool("expected_missing") {
            here.shared.guarded.write_missing(&resolved.absolute, || {
                files::write_missing_document(&resolved, &content)
            })?
        } else {
            here.shared
                .guarded
                .write(&resolved.absolute, expected.as_deref(), || {
                    files::write_document(&resolved, &content)
                })?
        };
        Ok(serde_json::to_value(response).unwrap_or_default())
    })
    .await
}

// --- Document KDM state store (`.kition/data`) -----------------------------

macro_rules! document_store_command {
    ($name:ident, $op:path) => {
        #[tauri::command]
        pub async fn $name(here: Here, request: Option<Value>) -> CommandResult {
            let writing = here.writing().await?;
            blocking(move || {
                let _writing = writing;
                let root = here.workspace_root();
                // Only the Kition holding the store lock writes (one writer per store).
                let access = Access::of(&here.store_locks.lock_for(&root));
                $op(&root, access, &req(request))
            })
            .await
        }
    };
}

document_store_command!(read_document_store, docstore::read_entry_request);
document_store_command!(read_document_comments, docstore::read_comments_request);
document_store_command!(write_document_store, docstore::write_entry_request);
document_store_command!(delete_document_store, docstore::delete_entry_request);
document_store_command!(read_document_index, docstore::read_index_request);
document_store_command!(write_document_index, docstore::write_index_request);
// The id of a file the index does not name yet, recognised by its content.
document_store_command!(recognize_document, docstore::recognize::recognize_request);
// Which index paths name something in the workspace, before a prune takes their files for gone.
document_store_command!(document_paths_exist, docstore::recognize::existing_request);
document_store_command!(read_document_history, docstore::read_history_request);
// A document's checkpoints as kits see them (Kit UI protocol section 7m).
document_store_command!(list_kit_checkpoints, docstore::checkpoints::list_request);
document_store_command!(find_kit_checkpoint, docstore::checkpoints::find_request);
document_store_command!(update_kit_checkpoint, docstore::checkpoints::update_request);
document_store_command!(delete_kit_checkpoint, docstore::checkpoints::delete_request);
document_store_command!(read_kit_checkpoint, docstore::checkpoints::read_request);
// Two of a document's states compared, for the version history.
document_store_command!(compare_document_states, docstore::compare::request);
// The workspace's asset store (`.kition/objects/sha256`, host services `asset.put` and `asset.get`).
document_store_command!(put_asset, assets::put_request);
document_store_command!(get_asset, assets::get_request);

/// The workspace file `path` and its bytes, for a package.
fn workspace_file(root: &Path, request: &Request) -> std::io::Result<(files::Resolved, Vec<u8>)> {
    files::ensure_initialized(root)?;
    files::check_expected_root(root, request)?;
    let resolved = files::resolve_safe(root, &request.str("path"), false, false)?;
    let bytes = std::fs::read(&resolved.absolute)?;
    Ok((resolved, bytes))
}

/// File ▸ Send a Copy… (host service `file.sendCopy`): `{ path, kit, text?, links?, dialog_title,
/// expected_root? }` packs the workspace file with every asset it refers to and every workspace
/// file it links (`links`, document-relative, as its kit reported them; `package`; a file of
/// another application's format, such as `.docx`, is copied as it is), asks where to save the
/// copy, and writes it there. Answers `{ path, name, assets, missing, linked, unlinked }`;
/// `path` is null when the person cancelled.
#[tauri::command]
pub async fn send_workspace_copy(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult {
    let request = req(request);
    let kit = request.trimmed("kit");
    if kit.is_empty() || kit.len() > 64 || !kit.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("a package names the kit of its document".into());
    }
    let title = match request.str("dialog_title") {
        value if value.is_empty() => "Send a Copy".to_owned(),
        value => value,
    };
    let text = request.bool("text");
    // The workspace files the document links (its kit's `links/changed`): carried with it.
    let links: Vec<String> = request
        .value("links")
        .and_then(Value::as_array)
        .map(|links| {
            links
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let packing = request.clone();
    let root = here.workspace_root();
    let packed = blocking(move || {
        let (resolved, bytes) = workspace_file(&root, &packing)?;
        // The assets it refers to and, when they live only in Kition, its comments.
        let carried = package::carried(&root, &resolved.relative, &bytes)?;
        let file_name = resolved
            .relative
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        let (linked, unlinked) = if text {
            (Vec::new(), Vec::new())
        } else {
            package::linked_files(&root, &resolved.relative, &links)?
        };
        package::send_copy(
            &root,
            &package::PackRequest {
                file_name: &file_name,
                kit: &kit,
                document: &bytes,
                references: &carried.assets,
                text,
                linked: &linked,
                comments: carried.comments.as_deref(),
            },
        )
        .map(|packed| (packed, linked.len(), unlinked))
    })
    .await?;
    let (packed, linked, unlinked) = packed;
    let default_path = here.env().exports_dir.join(&packed.name);
    let Some(path) = save_dialog(&app, &here, &title, &default_path).await? else {
        return Ok(
            json!({ "path": null, "name": packed.name, "assets": packed.assets.len(), "missing": packed.missing, "linked": linked, "unlinked": unlinked }),
        );
    };
    let target = path.clone();
    let bytes = packed.bytes;
    // The person may have chosen a place in the workspace.
    let writing = here.writing().await?;
    blocking(move || {
        let _writing = writing;
        crate::workspace::safety::write_atomically(&target, &bytes)
    })
    .await?;
    // The toast's Show in Finder reveals the copy by this token (`reveal_chosen_file`).
    let reveal = here.places.remember_written(path.clone());
    Ok(json!({
        "path": path.to_string_lossy(),
        "reveal": reveal,
        "name": packed.name,
        "assets": packed.assets.len(),
        "missing": packed.missing,
        "linked": linked,
        "unlinked": unlinked,
    }))
}

/// `{ path, expected_root? }`: when the workspace file is a Kition package (`package`), puts its
/// assets into the asset store, gives the document a data entry holding the comments part and
/// the version history the package carried (`package::receive_data`), and replaces the file with
/// the package's document, then answers `{ unpacked: true, kit, assets, added, linked, aside, comments }`
/// (`aside`: the linked files whose place was taken, in a folder beside the document, and the package
/// itself when it holds a file that is not written);
/// any other file is left as it is (`{ unpacked: false }`).
#[tauri::command]
pub async fn unpack_workspace_package(here: Here, request: Option<Value>) -> CommandResult {
    let writing = here.writing().await?;
    blocking(move || {
        let _writing = writing;
                let root = here.workspace_root();
        let request = req(request);
        files::ensure_initialized(&root)?;
        files::check_expected_root(&root, &request)?;
        let resolved = files::resolve_safe(&root, &request.str("path"), false, false)?;
        let not_a_package = || Ok(json!({ "unpacked": false }));
        // Most files are no ZIP: four bytes tell, without reading the file.
        let mut signature = [0u8; 4];
        let read = std::fs::File::open(&resolved.absolute)
            .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut signature));
        if read.is_err() || !package::looks_like_zip(&signature) {
            return not_a_package();
        }
        // Read, unpack and replace as one step, so that two opens of the file unpack it once.
        here.shared.guarded.exclusive(&resolved.absolute, || {
            let bytes = std::fs::read(&resolved.absolute)?;
            let Some(unpacked) = package::unpack(&root, &bytes)? else {
                return not_a_package();
            };
            // The document's data before the document: when the store is another Kition's, nothing changes.
            if unpacked.comments.is_some() || unpacked.history.is_some() {
                let access = Access::of(&here.store_locks.lock_for(&root));
                package::receive_data(&root, access, &resolved.relative, &unpacked.kit, unpacked.comments.as_deref(), unpacked.history.as_ref())?;
            }
            // The files the document links, where its links name them (existing ones kept), or in a folder
            // beside it: before the document replaces the package, which may be the only copy of them.
            let linked = package::write_linked(&root, &resolved.relative, &unpacked.linked)?;
            let mut aside = package::write_aside(&root, &resolved.relative, &unpacked.linked)?;
            if package::holds_more(&unpacked.linked) {
                aside.push(package::keep_package(&root, &resolved.relative, &bytes)?);
            }
            here.mark_self_write(&resolved.absolute);
            crate::workspace::safety::write_atomically(&resolved.absolute, &unpacked.document)?;
            Ok(json!({ "unpacked": true, "kit": unpacked.kit, "assets": unpacked.assets, "added": unpacked.added, "linked": linked, "aside": aside, "comments": unpacked.comments.is_some() }))
        })
    })
    .await
}

macro_rules! view_state_command {
    ($name:ident, $op:path) => {
        /// A document's view state, in the app's own data (Kit UI protocol section 7n).
        #[tauri::command]
        pub async fn $name(here: Here, request: Option<Value>) -> CommandResult {
            let writing = here.writing().await?;
            blocking(move || {
                let _writing = writing;
                let root = here.workspace_root();
                $op(
                    &here.shared.data_dir,
                    &root,
                    &here.shared.guarded,
                    &req(request),
                )
            })
            .await
        }
    };
}

view_state_command!(read_view_state, viewstate::read_request);
view_state_command!(write_view_state, viewstate::write_request);

/// `{ writable, holder }`: whether this Kition writes the workspace's document
/// store, or which Kition does.
#[tauri::command]
pub async fn document_store_status(here: Here) -> CommandResult {
    let writing = here.writing().await?;
    blocking(move || {
        let _writing = writing;
        let root = here.workspace_root();
        Ok(here.store_locks.lock_for(&root).status())
    })
    .await
}

#[tauri::command]
pub async fn open_workspace_file(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult<String> {
    let root = here.workspace_root();
    let request = req(request);
    let resolved = blocking(move || {
        files::ensure_initialized(&root)?;
        files::resolve_safe(&root, &request.str("path"), false, false)
    })
    .await?;
    if !crate::workspace::formats::is_supported(&resolved.relative) {
        return Err("unsupported workspace file".into());
    }
    app.opener()
        .open_path(resolved.absolute.to_string_lossy(), None::<&str>)
        .map(|()| String::new())
        .map_err(io_error)
}

#[tauri::command]
pub async fn reveal_workspace_folder(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult<String> {
    let root = here.workspace_root();
    let request = req(request);
    let target = blocking(move || {
        files::ensure_initialized(&root)?;
        let path = request.str("path");
        if path.is_empty() {
            return Ok((root, true));
        }
        let resolved = files::resolve_safe(&root, &path, true, false)?;
        let is_dir = std::fs::metadata(&resolved.absolute)?.is_dir();
        Ok((resolved.absolute, is_dir))
    })
    .await?;
    let opener = app.opener();
    match target {
        (path, true) => opener.open_path(path.to_string_lossy(), None::<&str>),
        (path, false) => opener.reveal_item_in_dir(path),
    }
    .map(|()| String::new())
    .map_err(io_error)
}

#[tauri::command]
pub async fn choose_files_to_import(app: AppHandle, here: Here) -> CommandResult {
    let (sender, receiver) = oneshot::channel();
    let mut builder = app.dialog().file().set_title("Select files to import");
    if let Some(window) = here.window(&app) {
        builder = builder.set_parent(&window);
    }
    builder.pick_files(move |paths| {
        let _ = sender.send(paths);
    });
    let paths: Option<Vec<FilePath>> = receive(receiver).await?;
    Ok(match paths {
        None => json!({ "canceled": true, "paths": [] }),
        Some(paths) => json!({
            "canceled": false,
            "paths": paths
                .into_iter()
                .filter_map(|path| path.into_path().ok())
                .collect::<Vec<_>>(),
        }),
    })
}

// --- Workspaces ---------------------------------------------------------

#[tauri::command]
pub async fn choose_workspace_folder(app: AppHandle, here: Here) -> CommandResult {
    let Some(path) = pick_folder(&app, &here, "Open documents folder", None).await? else {
        return Ok(Value::Null);
    };
    show_workspace(&app, &here, &path.to_string_lossy()).await?;
    here.document_list().await
}

#[tauri::command]
pub async fn set_workspace_folder(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult {
    let path = req(request).trimmed("path");
    if path.is_empty() || path.contains('\0') {
        return Err("workspace path is required".into());
    }
    show_workspace(&app, &here, &path).await?;
    here.document_list().await
}

#[tauri::command]
pub async fn choose_directory(app: AppHandle, here: Here, request: Option<Value>) -> CommandResult {
    let title = match req(request).str("title") {
        value if value.is_empty() => "Choose folder".to_owned(),
        value => value,
    };
    Ok(match pick_folder(&app, &here, &title, None).await? {
        Some(path) => json!({ "canceled": false, "path": path }),
        None => json!({ "canceled": true, "path": "" }),
    })
}

/// The page's window shows `path`, unless another window has it, which is in front then.
async fn show_workspace(app: &AppHandle, here: &Here, path: &str) -> CommandResult<Placed> {
    crate::quit::QUIT.idle().await;
    workspace_window::switch(&app.state::<Windows>(), app, here, path).await
}

#[tauri::command]
pub async fn open_workspace_window(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult {
    let path = req(request).trimmed("path");
    crate::quit::QUIT.idle().await;
    let windows = app.state::<Windows>();
    workspace_window::open(&windows, &app, &path, Some(&here), None).await?;
    Ok(json!({ "opened": true }))
}

/// Brings the window to the front that has the workspace `path`, when another one than the page's
/// has it; answers whether one has. The page asks before it lets its own workspace go.
#[tauri::command]
pub async fn show_open_workspace(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult<bool> {
    let path = PathBuf::from(req(request).trimmed("path"));
    let Some(desktop) = app.state::<Windows>().showing(&path) else {
        return Ok(false);
    };
    if desktop.label == here.label {
        return Ok(false);
    }
    window::show(&app, &desktop)?;
    Ok(true)
}

/// The file of the tab in front, for the window's title; none without a tab.
#[tauri::command]
pub fn set_window_document(app: AppHandle, here: Here, name: Option<String>) {
    here.show_document(name.unwrap_or_default().trim());
    window::name_all(&app);
}

#[tauri::command]
pub async fn choose_agent_analysis_directory(
    app: AppHandle,
    here: Here,
    request: Option<Value>,
) -> CommandResult {
    let request = req(request);
    let suggested = request.trimmed("suggested_path");
    // The renderer's words for the dialog's title, in the interface language.
    let title = match request.trimmed("title") {
        title if title.is_empty() => "Choose a read-only analysis folder".to_owned(),
        title => title,
    };
    let default_path = (!suggested.is_empty() && !suggested.contains('\0'))
        .then(|| {
            let candidate = Path::new(&suggested);
            let candidate = if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                here.workspace_root().join(candidate)
            };
            crate::workspace::safety::lexical_resolve(&candidate)
        })
        .filter(|candidate| candidate.is_dir());
    let (sender, receiver) = oneshot::channel();
    let mut builder = app.dialog().file().set_title(title);
    if let Some(directory) = &default_path {
        builder = builder.set_directory(directory);
    }
    if let Some(window) = here.window(&app) {
        builder = builder.set_parent(&window);
    }
    builder.pick_folder(move |path| {
        let _ = sender.send(file_path(path));
    });
    let Some(selected) = receive(receiver).await? else {
        return Ok(Value::Null);
    };
    let root = std::fs::canonicalize(&selected).map_err(io_error)?;
    if !root.is_dir() {
        return Err("the selected analysis source must be a directory".into());
    }
    let label = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Local folder".to_owned());
    Ok(json!({
        "id": format!("source-{}", uuid::Uuid::new_v4().simple()),
        "label": label,
        "root_path": root,
        "access": "read",
    }))
}

#[tauri::command]
pub async fn list_vaults(here: Here) -> CommandResult {
    here.shared.registry().reload();
    Ok(here.registry_snapshot())
}

#[tauri::command]
pub async fn add_vault(here: Here, request: Option<Value>) -> CommandResult {
    let request = req(request);
    let vault = here
        .shared
        .registry()
        .add(
            &request.str("path"),
            &request.str("parent_path"),
            &request.str("name"),
        )
        .map_err(io_error)?;
    Ok(json!({ "vault": vault, "registry": here.registry_snapshot() }))
}

/// Adds the sample workspace, `Kition Samples` in the home folder, making the folder when it is not
/// there; the renderer then opens it, and an empty one gets the sample files as any new workspace.
#[tauri::command]
pub async fn add_sample_workspace(here: Here) -> CommandResult {
    let vault = here
        .shared
        .registry()
        .add_sample(&crate::env::home_dir())
        .map_err(io_error)?;
    Ok(json!({ "vault": vault, "registry": here.registry_snapshot() }))
}

#[tauri::command]
pub async fn remove_vault(here: Here, request: Option<Value>) -> CommandResult {
    here.shared
        .registry()
        .remove(&req(request).trimmed("path"))
        .map_err(io_error)?;
    Ok(here.registry_snapshot())
}

#[tauri::command]
pub async fn rename_vault(here: Here, request: Option<Value>) -> CommandResult {
    let request = req(request);
    let path = request.trimmed("path");
    if path.is_empty() {
        return Err("vault path is required".into());
    }
    let vault = here
        .shared
        .registry()
        .rename(&path, &request.trimmed("name"))
        .map_err(io_error)?;
    Ok(json!({ "vault": vault, "registry": here.registry_snapshot() }))
}

#[tauri::command]
pub async fn set_active_vault(app: AppHandle, here: Here, request: Option<Value>) -> CommandResult {
    let path = req(request).trimmed("path");
    if path.is_empty() {
        return Err("vault path is required".into());
    }
    show_workspace(&app, &here, &path).await?;
    Ok(json!({ "list": here.document_list().await?, "registry": here.registry_snapshot() }))
}

// --- Secure store -------------------------------------------------------

#[tauri::command]
pub async fn store_secure_value(here: Here, key: String, value: String) -> CommandResult<()> {
    here.shared.secure.set(&key, &value).map_err(io_error)
}

#[tauri::command]
pub async fn read_secure_value(here: Here, key: String) -> CommandResult<String> {
    here.shared.secure.get(&key).map_err(io_error)
}

#[tauri::command]
pub async fn delete_secure_value(here: Here, key: String) -> CommandResult<()> {
    here.shared.secure.delete(&key).map_err(io_error)
}

// --- Updates ------------------------------------------------------------

#[tauri::command]
pub fn updates_get_state(updates: State<'_, UpdateManager>) -> Value {
    updates.state()
}

#[tauri::command]
pub async fn updates_check(app: AppHandle, updates: State<'_, UpdateManager>) -> CommandResult {
    Ok(updates.check(&app).await)
}

#[tauri::command]
pub async fn updates_download(
    app: AppHandle,
    updates: State<'_, UpdateManager>,
) -> CommandResult<()> {
    updates.download(&app).await
}

/// Installs the downloaded update and starts Kition anew (`installed`, which the page may not live to
/// hear), once every window may go; `stayed` when one stays, and nothing is installed. The page that
/// asks for it has asked its own person already.
#[tauri::command]
pub async fn updates_install(app: AppHandle, here: Here) -> CommandResult<&'static str> {
    crate::install_folder::takes_update()?;
    let updates = app.state::<UpdateManager>();
    crate::reopen::restart(&app, &here.label, updates.install()).await
}

#[tauri::command]
pub async fn updates_set_beta_channel(
    app: AppHandle,
    updates: State<'_, UpdateManager>,
    enabled: bool,
) -> CommandResult<()> {
    updates.set_beta_channel(&app, enabled);
    Ok(())
}

#[tauri::command]
pub fn updates_set_auto_check(updates: State<'_, UpdateManager>, enabled: bool) {
    updates.set_auto_check(enabled);
}

/// Whether update checks and sign-in may carry the anonymous install id.
#[tauri::command]
pub fn instance_set_sharing(enabled: bool) {
    kition_desktop::instance::set_sharing(enabled);
}

// --- Proxy --------------------------------------------------------------

#[tauri::command]
pub async fn proxy_get(here: Here) -> CommandResult {
    let mut proxy = here.shared.proxy();
    proxy.load(&here.shared.secure);
    Ok(proxy.state())
}

#[tauri::command]
pub async fn proxy_save(
    here: Here,
    updates: State<'_, UpdateManager>,
    payload: Option<Value>,
) -> CommandResult {
    let payload = payload.unwrap_or(Value::Null);
    let (next, requires_restart, active) = {
        let mut proxy = here.shared.proxy();
        proxy.load(&here.shared.secure);
        let previous = proxy.state();
        let next = proxy
            .save(&payload, &here.shared.secure)
            .map_err(io_error)?;
        let password_changed = payload.get("password").is_some();
        let requires_restart = ProxyManager::requires_restart(&previous, &next, password_changed);
        (next, requires_restart, proxy.active_url())
    };
    updates.set_proxy(active);
    Ok(json!({ "state": next, "requiresRestart": requires_restart }))
}

#[tauri::command]
pub async fn proxy_test(here: Here, payload: Option<Value>) -> CommandResult {
    let config = {
        let mut proxy = here.shared.proxy();
        proxy.load(&here.shared.secure);
        proxy.config().clone()
    };
    let target = match payload {
        Some(value) if value.is_object() => crate::proxy::sanitize(&value),
        _ => config,
    };
    Ok(crate::proxy::test_connection(&target).await)
}

/// Starts Kition anew, once every window may go: proxy variables are read once at launch.
#[tauri::command]
pub async fn proxy_restart_backend(app: AppHandle, here: Here) -> CommandResult {
    let restarted = crate::reopen::restart(&app, &here.label, async { Ok(()) }).await?;
    Ok(json!({ "ok": restarted == "installed", "stayed": restarted == "stayed" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kits_folder_is_made_when_opened() -> CommandResult<()> {
        let disk = tempfile::tempdir().map_err(io_error)?;
        let home = disk.path().join(".kition");
        assert_eq!(kits_folder(Some(home.clone()))?, home);
        assert!(home.is_dir());
        let file = home.join("kept");
        std::fs::write(&file, "mine").map_err(io_error)?;
        assert_eq!(kits_folder(Some(home.clone()))?, home);
        assert!(kits_folder(Some(file.clone())).is_err());
        assert_eq!(std::fs::read_to_string(file).map_err(io_error)?, "mine");
        assert!(kits_folder(None).is_err());
        Ok(())
    }
}
