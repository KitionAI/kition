//! A person's file as it was before Kition wrote over it (kition-sdk's document-data standard, D20):
//! what of it is kept, and a copy of it beside the file.
//!
//! The runtime keeps the originals of a workspace's files as it saves them (`kition-kits`), in the
//! file's document data. A file outside the workspace has none: its originals are kept here, in the
//! app's own data, when `open_files` saves it.

use std::io;
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use kition_document_store::{DocumentStore, ORIGINAL_NOT_FOUND, Original, Originals};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use crate::commands::{CommandResult, req};
use crate::desktop::{Desktop, blocking};
use crate::kit_files::remember_written;
use crate::open_files::external_path;
use crate::request::Request;
use crate::workspace::files;

/// Where the originals of files outside the workspace are, in the app's own data.
const OUTSIDE_DIR: &str = "originals";

/// The originals of the file `path`, one outside the workspace.
pub fn outside(shared_data_dir: &Path, path: &Path) -> io::Result<Originals> {
    Originals::outside(&shared_data_dir.join(OUTSIDE_DIR), path)
}

/// The file a request names, `path` of the workspace or `external`, an open file's token
/// (`crate::open_files`), and what is kept of it.
fn named(state: &Desktop, request: &Request) -> io::Result<(PathBuf, Originals)> {
    let token = request.str("external");
    if !token.is_empty() {
        let path = external_path(&token).map_err(io::Error::other)?;
        let originals = outside(&state.shared_data_dir, &path)?;
        return Ok((path, originals));
    }
    let root = state.workspace_root();
    files::ensure_initialized(&root)?;
    files::check_expected_root(&root, request)?;
    let resolved = files::resolve_safe(&root, &request.str("path"), false, false)?;
    let store = DocumentStore::new(&root);
    // A file without document data gets none for being asked about.
    if !store.read_index()?.entries.contains_key(&resolved.relative) {
        return Err(io::Error::other(ORIGINAL_NOT_FOUND));
    }
    let originals = store.originals(&resolved.relative)?;
    Ok((resolved.absolute, originals))
}

/// Writes `original` beside `file` under its name then and the day it was kept
/// (`Report (2026-12-25).docx`), a number after it when that is taken, and answers the copy.
fn copy_beside(originals: &Originals, original: &Original, file: &Path) -> io::Result<PathBuf> {
    let folder = file
        .parent()
        .ok_or_else(|| io::Error::other("the file is in no folder"))?;
    let name = Path::new(&original.name);
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let extension = name
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    let day = i64::try_from(original.at)
        .ok()
        .and_then(|at| Local.timestamp_millis_opt(at).single())
        .unwrap_or_else(Local::now)
        .format("%Y-%m-%d");
    for number in 1..1000 {
        let count = if number == 1 {
            String::new()
        } else {
            format!(" {number}")
        };
        let target = folder.join(format!("{stem} ({day}){count}{extension}"));
        match originals.copy_to(&original.sha256, &target) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
            Ok(()) => return Ok(target),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// `{ path, expected_root? }` or `{ external }` to `{ originals }`, each `{ sha256, size, name, at }`,
/// the first one first.
#[tauri::command]
pub async fn list_file_originals(app: AppHandle, request: Option<Value>) -> CommandResult {
    blocking(move || {
        let kept = match named(&app.state::<Desktop>(), &req(request)) {
            Ok((_, originals)) => originals.list()?,
            Err(error) if error.to_string() == ORIGINAL_NOT_FOUND => Vec::new(),
            Err(error) => return Err(error),
        };
        Ok(json!({ "originals": kept }))
    })
    .await
}

/// `{ path, expected_root? }` or `{ external }`, and `sha256`, to `{ name, reveal }`: the original
/// written as a new file beside the one it is of; `reveal` is what `reveal_chosen_file` shows it by.
#[tauri::command]
pub async fn copy_file_original(app: AppHandle, request: Option<Value>) -> CommandResult {
    blocking(move || {
        let request = req(request);
        let (file, originals) = named(&app.state::<Desktop>(), &request)?;
        let sha256 = request.str("sha256");
        let original = originals
            .list()?
            .into_iter()
            .find(|original| original.sha256 == sha256)
            .ok_or_else(|| io::Error::other(ORIGINAL_NOT_FOUND))?;
        let copy = copy_beside(&originals, &original, &file)?;
        let name = copy
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(json!({ "name": name, "reveal": remember_written(copy) }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::workspace::safety::write_atomically;

    fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn a_copy_of_the_original_goes_beside_the_file_and_replaces_nothing() {
        let data = ok(tempfile::tempdir());
        let folder = ok(tempfile::tempdir());
        let file = folder.path().join("Report.docx");
        ok(fs::write(&file, "as it came"));
        let originals = ok(outside(data.path(), &file));
        ok(originals.keep(&file));
        ok(write_atomically(&file, b"as Kition wrote it"));

        let original = ok(originals.list()).remove(0);
        let first = ok(copy_beside(&originals, &original, &file));
        let second = ok(copy_beside(&originals, &original, &file));
        assert_eq!(ok(fs::read_to_string(&first)), "as it came");
        assert_eq!(ok(fs::read_to_string(&second)), "as it came");
        assert_eq!(ok(fs::read_to_string(&file)), "as Kition wrote it");
        let name = |path: &Path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        assert!(
            name(&first).starts_with("Report (2") && name(&first).ends_with(").docx"),
            "{}",
            name(&first)
        );
        assert!(name(&second).ends_with(") 2.docx"), "{}", name(&second));
    }
}
