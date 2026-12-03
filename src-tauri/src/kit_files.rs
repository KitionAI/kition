//! The system's own file dialogs for kits' `files/pick` (Kition platform `KitFiles 1.2`, FA6) and
//! the writes to a place outside the workspace the person chose in one. A kit never sees a path
//! (FA-P2): a choice inside the workspace answers its workspace path, which the renderer grants as
//! a handle; a file chosen to open outside it answers its path to the renderer only, which copies
//! it into the workspace first (as "Import from this computer" always did); a place chosen to save
//! outside it stays here, behind a token the renderer writes to once (`write_chosen_file`), so
//! no path of the person's machine reaches the page. A folder outside the workspace is refused:
//! a kit lists and reads only the workspace's files (FA8, H3).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use crate::desktop::{Desktop, MAIN_WINDOW, blocking};
use crate::request::Request;
use crate::workspace::safety::{lexical_resolve, write_atomically};

type CommandResult<T = Value> = Result<T, String>;

/// Places outside the workspace the person chose to save to, by token; each is written once.
fn chosen_places() -> &'static Mutex<HashMap<String, PathBuf>> {
    static PLACES: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    PLACES.get_or_init(Mutex::default)
}

/// Read-only receipts for exports, released when their editor closes.
fn written_places() -> &'static Mutex<HashMap<String, PathBuf>> {
    static PLACES: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    PLACES.get_or_init(Mutex::default)
}

/// Keeps `path`, a file Kition just wrote outside the workspace, for `reveal_chosen_file`: the page
/// gets the token, never the path.
pub(crate) fn remember_written(path: PathBuf) -> String {
    let token = uuid::Uuid::new_v4().to_string();
    written_places()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(token.clone(), path);
    token
}

#[tauri::command]
pub fn reveal_chosen_file(app: AppHandle, token: String) -> CommandResult<bool> {
    let path = written_places()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&token)
        .cloned();
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(false);
    };
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|error| error.to_string())?;
    Ok(true)
}

#[tauri::command]
pub fn forget_chosen_files(tokens: Vec<String>) {
    let mut places = written_places()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for token in tokens {
        places.remove(&token);
    }
}

/// `path` as a workspace path (`/`-separated, relative to `root`), or `None` when it is outside the
/// workspace, is the workspace itself, or passes through a hidden segment (`.kition/`, LR2).
pub fn workspace_relative(root: &Path, path: &Path) -> Option<String> {
    let root = lexical_resolve(root);
    let path = lexical_resolve(path);
    let relative = path.strip_prefix(&root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        let part = part.to_str()?;
        if part.starts_with('.') {
            return None;
        }
        parts.push(part.to_owned());
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The extensions a request accepts: lowercase, without the dot, letters and digits only.
fn accepted(request: &Request) -> Vec<String> {
    request
        .value("accept")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|extension| extension.trim_start_matches('.').to_ascii_lowercase())
        .filter(|extension| {
            !extension.is_empty() && extension.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .collect()
}

/// The last segment of a suggested name, so a kit's name never picks the folder.
fn last_segment(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn into_path(path: FilePath) -> Option<PathBuf> {
    path.into_path().ok()
}

/// What the person chose, as the renderer may see it.
fn answer(root: &Path, mode: &str, paths: Vec<PathBuf>) -> Value {
    let chosen: Vec<Value> = paths
        .into_iter()
        .map(|path| match (workspace_relative(root, &path), mode) {
            (Some(relative), _) => json!({ "workspace": relative }),
            (None, "open") => json!({ "outside": path.to_string_lossy() }),
            (None, "save") => {
                let token = uuid::Uuid::new_v4().to_string();
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                chosen_places()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(token.clone(), path);
                json!({ "token": token, "name": name })
            }
            (None, _) => json!({ "refused": true }),
        })
        .collect();
    json!({ "canceled": chosen.is_empty(), "chosen": chosen })
}

/// `ChooseKitFiles`: the system's dialog for a kit's pick, starting in the workspace. `mode` is
/// `open` (`multiple` files), `folder`, or `save` (`suggested_name`); `accept` filters by extension.
#[tauri::command]
pub async fn choose_kit_files(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult {
    let request = Request::new(request);
    let root = state.workspace_root();
    let mode = request.str("mode");
    let accept = accepted(&request);
    let title = match request.trimmed("title") {
        title if title.is_empty() => "Choose".to_owned(),
        title => title,
    };
    let mut builder = app.dialog().file().set_title(title).set_directory(&root);
    if !accept.is_empty() && mode != "folder" {
        let extensions: Vec<&str> = accept.iter().map(String::as_str).collect();
        builder = builder.add_filter("Files", &extensions);
    }
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        builder = builder.set_parent(&window);
    }
    let (sender, receiver) = oneshot::channel::<Vec<PathBuf>>();
    match mode.as_str() {
        "open" if request.bool("multiple") => builder.pick_files(move |paths| {
            let _ = sender.send(
                paths
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(into_path)
                    .collect(),
            );
        }),
        "open" => builder.pick_file(move |path| {
            let _ = sender.send(path.and_then(into_path).into_iter().collect());
        }),
        "folder" => builder
            .set_can_create_directories(true)
            .pick_folder(move |path| {
                let _ = sender.send(path.and_then(into_path).into_iter().collect());
            }),
        "save" => {
            let name = last_segment(&request.str("suggested_name"));
            let builder = if name.is_empty() {
                builder
            } else {
                builder.set_file_name(name)
            };
            builder.save_file(move |path| {
                let _ = sender.send(path.and_then(into_path).into_iter().collect());
            })
        }
        other => {
            return Err(format!(
                "a pick's mode is open, folder, or save, not {other:?}"
            ));
        }
    }
    let paths = receiver.await.map_err(|_| "dialog was closed".to_owned())?;
    Ok(answer(&root, &mode, paths))
}

/// `WriteChosenFile`: writes the bytes (the raw body) to the place outside the workspace the person
/// chose to save to (`kition-chosen-file`, the token `choose_kit_files` answered), once, atomically.
#[tauri::command]
pub async fn write_chosen_file(request: tauri::ipc::Request<'_>) -> CommandResult<bool> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("write_chosen_file takes the file as raw bytes".into());
    };
    let token = request
        .headers()
        .get("kition-chosen-file")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let place = chosen_places()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(token)
        .ok_or_else(|| "this place was not chosen, or was written already".to_owned())?;
    let bytes = bytes.clone();
    let receipt = request
        .headers()
        .contains_key("kition-reveal-receipt")
        .then(|| token.to_owned());
    blocking(move || {
        write_atomically(&place, &bytes)?;
        if let Some(token) = receipt {
            written_places()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(token, place);
        }
        Ok(())
    })
    .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_relative_keeps_visible_paths_inside_the_root() {
        let root = Path::new("/home/test-user/Workspace");
        assert_eq!(
            workspace_relative(root, &root.join("a/b.pdf")).as_deref(),
            Some("a/b.pdf")
        );
        assert_eq!(
            workspace_relative(root, &root.join("a/../c.pdf")).as_deref(),
            Some("c.pdf")
        );
        assert_eq!(workspace_relative(root, root), None);
        assert_eq!(workspace_relative(root, &root.join(".kition/docs/x")), None);
        assert_eq!(
            workspace_relative(root, Path::new("/home/test-user/Other/b.pdf")),
            None
        );
        assert_eq!(
            workspace_relative(root, &root.join("../Workspace2/b.pdf")),
            None
        );
    }

    #[test]
    fn a_place_outside_the_workspace_is_a_token_written_once() {
        let root = Path::new("/home/test-user/Workspace");
        let saved = answer(
            root,
            "save",
            vec![PathBuf::from("/home/test-user/Desktop/Out.pdf")],
        );
        let token = saved["chosen"][0]["token"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert_eq!(saved["chosen"][0]["name"], "Out.pdf");
        assert!(!saved.to_string().contains("Desktop"));
        assert!(
            chosen_places()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&token)
                .is_some()
        );
        assert_eq!(
            answer(root, "folder", vec![PathBuf::from("/tmp/x")])["chosen"][0]["refused"],
            true
        );
        assert_eq!(answer(root, "open", vec![])["canceled"], true);
    }

    #[test]
    fn accept_and_names_are_cleaned() {
        let request = Request::new(Some(json!({ "accept": [".PDF", "png", "../x", ""] })));
        assert_eq!(accepted(&request), ["pdf", "png"]);
        assert_eq!(last_segment("../../etc/Report.pdf"), "Report.pdf");
        assert_eq!(last_segment("a\\b.pdf"), "b.pdf");
    }
}
