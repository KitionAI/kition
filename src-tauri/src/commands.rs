//! The commands behind `window.kitionDesktop`. Each takes the renderer's
//! request object and returns what the bridge contract promises.

use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use kition_document_store::Access;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use crate::desktop::{Desktop, MAIN_WINDOW, blocking, io_error};
use crate::external::normalize_external_url;
use crate::images::{ExportImages, image_bytes};
use crate::proxy::ProxyManager;
use crate::request::Request;
use crate::supervisor::portal_base_url;
use crate::updates::UpdateManager;
use crate::workspace::{assets, docstore, files, package, viewstate};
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

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(MAIN_WINDOW)
}

async fn save_dialog(
    app: &AppHandle,
    title: &str,
    default_path: &Path,
    pdf_filter: bool,
) -> CommandResult<Option<PathBuf>> {
    let (sender, receiver) = oneshot::channel();
    let mut builder = app.dialog().file().set_title(title);
    if let Some(parent) = default_path.parent() {
        builder = builder.set_directory(parent);
    }
    if let Some(name) = default_path.file_name() {
        builder = builder.set_file_name(name.to_string_lossy());
    }
    if pdf_filter {
        builder = builder.add_filter("PDF", &["pdf"]);
    }
    if let Some(window) = main_window(app) {
        builder = builder.set_parent(&window);
    }
    builder.save_file(move |path| {
        let _ = sender.send(file_path(path));
    });
    receive(receiver).await
}

async fn pick_folder(
    app: &AppHandle,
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
    if let Some(window) = main_window(app) {
        builder = builder.set_parent(&window);
    }
    builder.pick_folder(move |path| {
        let _ = sender.send(file_path(path));
    });
    receive(receiver).await
}

// --- Runtime, app, and window -------------------------------------------

#[tauri::command]
pub fn desktop_info(app: AppHandle, state: State<'_, Desktop>) -> Value {
    let env = state.env();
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
pub fn backend_status(state: State<'_, Desktop>) -> Value {
    state.supervisor.status()
}

#[tauri::command]
pub async fn retry_backend_start(state: State<'_, Desktop>) -> CommandResult {
    state.supervisor.retry().await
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
pub fn window_action(app: AppHandle, action: String) -> CommandResult<()> {
    window::window_action(&app, &action)
}

#[tauri::command]
pub fn open_runtime_path(
    app: AppHandle,
    state: State<'_, Desktop>,
    kind: String,
) -> CommandResult<()> {
    let env = state.env();
    let target = match kind.as_str() {
        "data" => env.data_dir,
        "cache" => env.cache_dir,
        "logs" => env.logs_dir,
        "exports" => env.exports_dir,
        // Where the kits' programs and shared files are, for the `kition` command line too.
        "kits" => match kition_api::kition_home() {
            Some(home) => home,
            None => return Ok(()),
        },
        _ => return Ok(()),
    };
    app.opener()
        .open_path(target.to_string_lossy(), None::<&str>)
        .map_err(io_error)
}

#[tauri::command]
pub async fn bootstrap_initialize(state: State<'_, Desktop>) -> CommandResult {
    state.bootstrap.initialize().map_err(io_error)
}

#[tauri::command]
pub async fn bootstrap_create_attestation(state: State<'_, Desktop>) -> CommandResult {
    state.bootstrap.create_attestation().map_err(io_error)
}

#[tauri::command]
pub async fn bootstrap_status(state: State<'_, Desktop>) -> CommandResult {
    state.bootstrap.status().map_err(io_error)
}

/// `{ state, revision }`: the install-level usage state, `null` before the
/// first write, and the revision a change names.
#[tauri::command]
pub async fn read_desktop_state(state: State<'_, Desktop>) -> CommandResult {
    let data_dir = state.shared_data_dir.clone();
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
pub async fn update_desktop_state(
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult {
    let data_dir = state.shared_data_dir.clone();
    let request = req(request);
    let expected_revision = request.value("expected_revision").and_then(Value::as_u64);
    let next = request.value("state").cloned();
    blocking(move || desktop_state::update(&data_dir, expected_revision, next.as_ref())).await
}

#[tauri::command]
pub async fn submit_feedback(state: State<'_, Desktop>, request: Option<Value>) -> CommandResult {
    feedback::submit(&state.http(), &portal_base_url(), &req(request)).await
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

fn backend_public_base_url(state: &Desktop) -> String {
    let base = state.env().backend_base_url();
    base.strip_suffix("/api").unwrap_or(&base).to_owned()
}

async fn inline_images(state: &Desktop, html: &str, document_path: &str) -> String {
    let client = state.http();
    let root = state.workspace_root();
    let base = backend_public_base_url(state);
    ExportImages {
        backend_public_base_url: &base,
        workspace_root: &root,
        client: &client,
    }
    .inline(html, document_path)
    .await
}

#[tauri::command]
pub async fn save_pdf_file(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult<String> {
    let request = req(request);
    let filename = pdf::pdf_filename(&request.str("default_filename"));
    let title = match request.str("dialog_title") {
        value if value.is_empty() => "Export PDF".to_owned(),
        value => value,
    };
    let default_path = state.env().exports_dir.join(filename);
    let Some(path) = save_dialog(&app, &title, &default_path, true).await? else {
        return Ok(String::new());
    };
    let html = inline_images(&state, &request.str("html"), &request.str("document_path")).await;
    let temporary = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        uuid::Uuid::new_v4().simple()
    ));
    let rendered = pdf::render(&app, html, pdf::options(&request), &temporary).await;
    let result = rendered.and_then(|()| std::fs::rename(&temporary, &path).map_err(io_error));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result?;
    let _ = app.opener().open_path(path.to_string_lossy(), None::<&str>);
    Ok(path.to_string_lossy().into_owned())
}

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
pub async fn copy_image(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult<bool> {
    let bytes = image_bytes(&state.http(), &req(request).str("url")).await?;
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

// --- Workspace documents ------------------------------------------------

macro_rules! workspace_command {
    ($name:ident, $op:path) => {
        #[tauri::command]
        pub async fn $name(state: State<'_, Desktop>, request: Option<Value>) -> CommandResult {
            let root = state.workspace_root();
            let request = req(request);
            blocking(move || {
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

/// `files::import_file`, with the document store a package's comments part goes to.
#[tauri::command]
pub async fn import_workspace_file(app: AppHandle, request: Option<Value>) -> CommandResult {
    blocking(move || {
        let state = app.state::<Desktop>();
        let root = state.workspace_root();
        let access = Access::of(&state.store_locks.lock_for(&root));
        files::import_file(&root, &req(request), access)
    })
    .await
}

#[tauri::command]
pub async fn list_workspace_documents(state: State<'_, Desktop>) -> CommandResult {
    state.document_list().await
}

#[tauri::command]
pub async fn write_workspace_document(app: AppHandle, request: Option<Value>) -> CommandResult {
    blocking(move || {
        let state = app.state::<Desktop>();
        let root = state.workspace_root();
        let request = req(request);
        let resolved = files::writable_document(&root, &request)?;
        state.mark_self_write(&resolved.absolute);
        let expected = request.exact_string("expected_content");
        let content = request.str("content");
        let response = if request.bool("expected_missing") {
            state.guarded.write_missing(&resolved.absolute, || {
                files::write_missing_document(&resolved, &content)
            })?
        } else {
            state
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
        pub async fn $name(app: AppHandle, request: Option<Value>) -> CommandResult {
            blocking(move || {
                let state = app.state::<Desktop>();
                let root = state.workspace_root();
                // Only the Kition holding the store lock writes (one writer per store).
                let access = Access::of(&state.store_locks.lock_for(&root));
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
pub async fn send_workspace_copy(app: AppHandle, request: Option<Value>) -> CommandResult {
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
    let handle = app.clone();
    let packed = blocking(move || {
        let state = handle.state::<Desktop>();
        let root = state.workspace_root();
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
    let default_path = app.state::<Desktop>().env().exports_dir.join(&packed.name);
    let Some(path) = save_dialog(&app, &title, &default_path, false).await? else {
        return Ok(
            json!({ "path": null, "name": packed.name, "assets": packed.assets.len(), "missing": packed.missing, "linked": linked, "unlinked": unlinked }),
        );
    };
    let target = path.clone();
    let bytes = packed.bytes;
    blocking(move || crate::workspace::safety::write_atomically(&target, &bytes)).await?;
    // The toast's Show in Finder reveals the copy by this token (`reveal_chosen_file`).
    let reveal = crate::kit_files::remember_written(path.clone());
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
pub async fn unpack_workspace_package(app: AppHandle, request: Option<Value>) -> CommandResult {
    blocking(move || {
        let state = app.state::<Desktop>();
        let root = state.workspace_root();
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
        state.guarded.exclusive(&resolved.absolute, || {
            let bytes = std::fs::read(&resolved.absolute)?;
            let Some(unpacked) = package::unpack(&root, &bytes)? else {
                return not_a_package();
            };
            // The document's data before the document: when the store is another Kition's, nothing changes.
            if unpacked.comments.is_some() || unpacked.history.is_some() {
                let access = Access::of(&state.store_locks.lock_for(&root));
                package::receive_data(&root, access, &resolved.relative, &unpacked.kit, unpacked.comments.as_deref(), unpacked.history.as_ref())?;
            }
            // The files the document links, where its links name them (existing ones kept), or in a folder
            // beside it: before the document replaces the package, which may be the only copy of them.
            let linked = package::write_linked(&root, &resolved.relative, &unpacked.linked)?;
            let mut aside = package::write_aside(&root, &resolved.relative, &unpacked.linked)?;
            if package::holds_more(&unpacked.linked) {
                aside.push(package::keep_package(&root, &resolved.relative, &bytes)?);
            }
            state.mark_self_write(&resolved.absolute);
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
        pub async fn $name(app: AppHandle, request: Option<Value>) -> CommandResult {
            blocking(move || {
                let state = app.state::<Desktop>();
                let root = state.workspace_root();
                $op(&state.shared_data_dir, &root, &state.guarded, &req(request))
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
pub async fn document_store_status(app: AppHandle) -> CommandResult {
    blocking(move || {
        let state = app.state::<Desktop>();
        let root = state.workspace_root();
        Ok(state.store_locks.lock_for(&root).status())
    })
    .await
}

#[tauri::command]
pub async fn open_workspace_file(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult<String> {
    let root = state.workspace_root();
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
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult<String> {
    let root = state.workspace_root();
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
pub async fn choose_files_to_import(app: AppHandle) -> CommandResult {
    let (sender, receiver) = oneshot::channel();
    let mut builder = app.dialog().file().set_title("Select files to import");
    if let Some(window) = main_window(&app) {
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
pub async fn choose_workspace_folder(app: AppHandle, state: State<'_, Desktop>) -> CommandResult {
    let Some(path) = pick_folder(&app, "Open documents folder", None).await? else {
        return Ok(Value::Null);
    };
    state
        .apply_active_vault(&app, &path.to_string_lossy())
        .await?;
    state.document_list().await
}

#[tauri::command]
pub async fn set_workspace_folder(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult {
    let path = req(request).trimmed("path");
    if path.is_empty() || path.contains('\0') {
        return Err("workspace path is required".into());
    }
    state.apply_active_vault(&app, &path).await?;
    state.document_list().await
}

#[tauri::command]
pub async fn choose_directory(app: AppHandle, request: Option<Value>) -> CommandResult {
    let title = match req(request).str("title") {
        value if value.is_empty() => "Choose folder".to_owned(),
        value => value,
    };
    Ok(match pick_folder(&app, &title, None).await? {
        Some(path) => json!({ "canceled": false, "path": path }),
        None => json!({ "canceled": true, "path": "" }),
    })
}

#[tauri::command]
pub async fn open_workspace_window(
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult {
    let path = req(request).trimmed("path");
    if path.is_empty() || path.contains('\0') {
        return Err("workspace path is required".into());
    }
    if !std::fs::metadata(&path).map_err(io_error)?.is_dir() {
        return Err("workspace path must be a directory".into());
    }
    state
        .registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .add(&path, "", "")
        .map_err(io_error)?;
    workspace_window::open(&path, &state.shared_data_dir).map_err(io_error)?;
    Ok(json!({ "opened": true }))
}

#[tauri::command]
pub async fn choose_agent_analysis_directory(
    app: AppHandle,
    state: State<'_, Desktop>,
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
                state.workspace_root().join(candidate)
            };
            crate::workspace::safety::lexical_resolve(&candidate)
        })
        .filter(|candidate| candidate.is_dir());
    let (sender, receiver) = oneshot::channel();
    let mut builder = app.dialog().file().set_title(title);
    if let Some(directory) = &default_path {
        builder = builder.set_directory(directory);
    }
    if let Some(window) = main_window(&app) {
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
pub async fn list_vaults(state: State<'_, Desktop>) -> CommandResult {
    state
        .registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .reload();
    Ok(state.registry_snapshot())
}

#[tauri::command]
pub async fn add_vault(state: State<'_, Desktop>, request: Option<Value>) -> CommandResult {
    let request = req(request);
    let vault = state
        .registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .add(
            &request.str("path"),
            &request.str("parent_path"),
            &request.str("name"),
        )
        .map_err(io_error)?;
    Ok(json!({ "vault": vault, "registry": state.registry_snapshot() }))
}

/// Adds the sample workspace, `Kition Samples` in the home folder, making the folder when it is not
/// there; the renderer then opens it, and an empty one gets the sample files as any new workspace.
#[tauri::command]
pub async fn add_sample_workspace(state: State<'_, Desktop>) -> CommandResult {
    let vault = state
        .registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .add_sample(&crate::env::home_dir())
        .map_err(io_error)?;
    Ok(json!({ "vault": vault, "registry": state.registry_snapshot() }))
}

#[tauri::command]
pub async fn remove_vault(state: State<'_, Desktop>, request: Option<Value>) -> CommandResult {
    state
        .registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&req(request).trimmed("path"))
        .map_err(io_error)?;
    Ok(state.registry_snapshot())
}

#[tauri::command]
pub async fn rename_vault(state: State<'_, Desktop>, request: Option<Value>) -> CommandResult {
    let request = req(request);
    let path = request.trimmed("path");
    if path.is_empty() {
        return Err("vault path is required".into());
    }
    let vault = state
        .registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .rename(&path, &request.trimmed("name"))
        .map_err(io_error)?;
    Ok(json!({ "vault": vault, "registry": state.registry_snapshot() }))
}

#[tauri::command]
pub async fn set_active_vault(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult {
    let path = req(request).trimmed("path");
    if path.is_empty() {
        return Err("vault path is required".into());
    }
    state.apply_active_vault(&app, &path).await?;
    Ok(json!({ "list": state.document_list().await?, "registry": state.registry_snapshot() }))
}

// --- Secure store -------------------------------------------------------

#[tauri::command]
pub async fn store_secure_value(
    state: State<'_, Desktop>,
    key: String,
    value: String,
) -> CommandResult<()> {
    state.secure.set(&key, &value).map_err(io_error)
}

#[tauri::command]
pub async fn read_secure_value(state: State<'_, Desktop>, key: String) -> CommandResult<String> {
    state.secure.get(&key).map_err(io_error)
}

#[tauri::command]
pub async fn delete_secure_value(state: State<'_, Desktop>, key: String) -> CommandResult<()> {
    state.secure.delete(&key).map_err(io_error)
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

#[tauri::command]
pub async fn updates_install(
    app: AppHandle,
    state: State<'_, Desktop>,
    updates: State<'_, UpdateManager>,
) -> CommandResult<()> {
    state.supervisor.stop().await;
    if let Err(error) = updates.install().await {
        // The app stays: bring its runtime back, so the window keeps working and Retry can install.
        if let Err(restart) = state.supervisor.start().await {
            tracing::error!(error = %restart, "runtime failed to restart after a failed update install");
        }
        return Err(error);
    }
    app.restart();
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
pub async fn proxy_get(state: State<'_, Desktop>) -> CommandResult {
    let mut proxy = state.proxy.lock().unwrap_or_else(PoisonError::into_inner);
    proxy.load(&state.secure);
    Ok(proxy.state())
}

#[tauri::command]
pub async fn proxy_save(
    state: State<'_, Desktop>,
    updates: State<'_, UpdateManager>,
    payload: Option<Value>,
) -> CommandResult {
    let payload = payload.unwrap_or(Value::Null);
    let (next, requires_restart, active) = {
        let mut proxy = state.proxy.lock().unwrap_or_else(PoisonError::into_inner);
        proxy.load(&state.secure);
        let previous = proxy.state();
        let next = proxy.save(&payload, &state.secure).map_err(io_error)?;
        let password_changed = payload.get("password").is_some();
        let requires_restart = ProxyManager::requires_restart(&previous, &next, password_changed);
        (next, requires_restart, proxy.active_url())
    };
    updates.set_proxy(active);
    Ok(json!({ "state": next, "requiresRestart": requires_restart }))
}

#[tauri::command]
pub async fn proxy_test(state: State<'_, Desktop>, payload: Option<Value>) -> CommandResult {
    let config = {
        let mut proxy = state.proxy.lock().unwrap_or_else(PoisonError::into_inner);
        proxy.load(&state.secure);
        proxy.config().clone()
    };
    let target = match payload {
        Some(value) if value.is_object() => crate::proxy::sanitize(&value),
        _ => config,
    };
    Ok(crate::proxy::test_connection(&target).await)
}

#[tauri::command]
pub async fn proxy_restart_backend(app: AppHandle) -> CommandResult {
    // Proxy variables are read once at launch, so the whole app restarts.
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        app.state::<Desktop>().supervisor.stop().await;
        app.restart();
    });
    Ok(json!({ "ok": true }))
}
