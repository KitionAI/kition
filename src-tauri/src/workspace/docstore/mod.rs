//! The workspace's document data for the renderer (Kit UI protocol capability `kdm-state`): each
//! document's last written state and its checkpoints, under the file id the index gives the file.
//!
//! The store itself is kition-sdk's `kition-document-store` (its crate documentation has the layout
//! of `.kition/data/`), the same one the headless kits and `kition gateway` use. This module turns
//! the renderer's requests into its calls:
//!
//! - `lock` keeps the writer lock of the active workspace;
//! - `checkpoints` serves the history to kits (Kit UI protocol section 7m);
//! - `compare` compares two of a document's states for the version history;
//! - `recognize` answers which document a file is and which paths exist.
//!
//! Where the person was in a document (its view state, section 7n) is not
//! kept here but in the app's own data: see `super::viewstate`.
//!
//! The store is local to this machine and holds user data: deleting it never
//! loses document text (the workspace file is the document), but it loses the
//! version history, the object ids that links and checkpoints name, and the
//! comment threads of files whose format has no place for comments (`.md`,
//! `.html`, `.dxf`, ...) and of people who may only comment, which live here
//! alone. It is not a cache.
//!
//! An editor's write names the generation of the data it read (`expected_generation`), so it never
//! goes over data another editor, an agent or another process committed since: it is refused with
//! `DATA_CONFLICT` and the editor reads the data again.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use kition_document_store::{
    Access, Checkpoint, CheckpointInput, DocumentStore, ENTRY_OTHER_FORMAT, Generation,
    STORE_DAMAGED, STORE_READ_ONLY, Save, Write, committed_of, kit_checkpoint_json,
};
use serde_json::{Value, json};

pub mod checkpoints;
pub mod compare;
pub mod lock;
pub mod recognize;

use super::files::{check_expected_root, ensure_initialized};
use super::safety::invalid;
use crate::request::Request;

/// The document's checkpoints, newest first. A history of another format reads as none: it is left
/// as it is until the next save sets it aside.
pub fn read_history(root: &Path, file_id: &str) -> io::Result<Vec<Checkpoint>> {
    no_other_format(DocumentStore::new(root).history(file_id))
}

/// `T`'s empty value for data of another format, which the store never reads nor writes over.
pub(super) fn no_other_format<T: Default>(read: io::Result<T>) -> io::Result<T> {
    match read {
        Err(error) if error.to_string().starts_with(ENTRY_OTHER_FORMAT) => Ok(T::default()),
        read => read,
    }
}

/// `file_id`'s comments part and the generation of the data it is of, read without its state
/// (document-data standard D5); a part that is there and does not read is an error, never "no
/// comments": it may be the only copy.
pub fn read_comments(root: &Path, file_id: &str) -> io::Result<Option<(Vec<u8>, Generation)>> {
    let store = DocumentStore::new(root);
    let comments = store.read_comments_at(file_id)?;
    if comments.is_none() && store.comments_lost(file_id)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{STORE_DAMAGED}: the stored comments of {file_id} do not read"),
        ));
    }
    Ok(comments)
}

/// Replaces the index when it is still at `expected_version` (`None`: no index
/// yet) and returns the new version. The renderer changes the whole index (it moves, removes and
/// prunes paths), so only the store's writer does.
pub fn write_index(
    root: &Path,
    access: Access,
    entries: &BTreeMap<String, String>,
    expected_version: Option<&str>,
) -> io::Result<String> {
    if access != Access::Writer {
        return Err(io::Error::other(STORE_READ_ONLY));
    }
    DocumentStore::new(root).write_index(entries, expected_version)
}

// --- Renderer requests --------------------------------------------------

fn prepare(root: &Path, request: &Request) -> io::Result<()> {
    ensure_initialized(root)?;
    check_expected_root(root, request)
}

fn decode(request: &Request, key: &str, what: &str) -> io::Result<Option<Vec<u8>>> {
    match request.value(key).filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => BASE64
            .decode(value.as_str().unwrap_or_default().trim())
            .map(Some)
            .map_err(|_| invalid(format!("document store {what} is not base64"))),
    }
}

fn checkpoint_input(value: &Value) -> io::Result<CheckpointInput> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let Some(origin) = text("origin") else {
        return Err(invalid("a checkpoint needs an origin"));
    };
    Ok(CheckpointInput {
        origin,
        author: text("author"),
        label: text("label"),
        description: text("description"),
        time: value.get("time").and_then(Value::as_u64),
    })
}

fn comments_text(comments: Vec<u8>) -> io::Result<Value> {
    String::from_utf8(comments)
        .map(Value::String)
        .map_err(|_| io::Error::other(format!("{STORE_DAMAGED}: the comments part is not UTF-8")))
}

/// `{ file_id, expected_root? }` to `null`, or `{ meta, snapshot_base64,
/// version, generation, blobs_base64?, comments_json? }`, `comments_json` the comments
/// part stored with the state (UI-R8), as written, and `generation` what a write over this data
/// names (`expected_generation`).
pub fn read_entry_request(root: &Path, _access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    Ok(
        match DocumentStore::new(root).read_entry(&request.str("file_id"))? {
            None => Value::Null,
            Some(entry) => {
                let mut payload = json!({
                    "meta": entry.meta,
                    "snapshot_base64": BASE64.encode(&entry.snapshot),
                    "version": entry.version,
                    "generation": entry.generation,
                });
                if let Some(blobs) = entry.blobs {
                    payload["blobs_base64"] = Value::String(BASE64.encode(blobs));
                }
                if let Some(comments) = entry.comments {
                    payload["comments_json"] = comments_text(comments)?;
                }
                payload
            }
        },
    )
}

/// `{ file_id, expected_root? }` to `{ comments_json, generation }`, the comments part
/// stored for `file_id` read without its state (standard D5: a kit whose
/// stored state does not read opens from the file and these comments), or
/// `{ comments_json: null }` for none.
pub fn read_comments_request(root: &Path, _access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    Ok(match read_comments(root, &request.str("file_id"))? {
        None => json!({ "comments_json": null }),
        Some((comments, generation)) => {
            json!({ "comments_json": comments_text(comments)?, "generation": generation })
        }
    })
}

/// `{ file_id, meta, snapshot_base64, version, blobs_base64?, comments_json?,
/// checkpoint?: { origin, author?, label?, description? }, expected_generation?, expected_root? }`
/// to `{ version, checkpoint?, generation?, warning? }`, the checkpoint as a kit sees it (Kit UI
/// protocol `host/kdmStateWrite`). With `expected_generation`, the generation the writer read (0:
/// nothing was stored), the write is refused with `DATA_CONFLICT` when other data is stored now, and
/// the answer's `generation` is what the next write names. A step that failed after the state was
/// committed (the checkpoint, a cleanup) is a `warning`: the write stands. `version` is the version the snapshot
/// holds, as the writer names it (base64 of the kit's bytes); the store keeps
/// it as it is. `comments_json` is the comments part (`kition-comments/1`),
/// committed with the state; absent or `null` deletes the stored one (UI-R8).
pub fn write_entry_request(root: &Path, access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    let meta = request.value("meta").cloned().unwrap_or(Value::Null);
    let Some(snapshot) = decode(request, "snapshot_base64", "snapshot")? else {
        return Err(invalid("a document store write carries a snapshot"));
    };
    let blobs = decode(request, "blobs_base64", "blobs")?;
    let comments = match request.value("comments_json") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.as_bytes()),
        Some(_) => return Err(invalid("a document store comments part is JSON text")),
    };
    let Some(version) = request
        .value("version")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Err(invalid(
            "a document store write names the version its snapshot holds",
        ));
    };
    let checkpoint = match request.value("checkpoint").filter(|value| !value.is_null()) {
        Some(value) => Some(checkpoint_input(value)?),
        None => None,
    };
    let expected = match request
        .value("expected_generation")
        .filter(|value| !value.is_null())
    {
        Some(value) => Some(
            serde_json::from_value::<Generation>(value.clone())
                .map_err(|_| invalid("a document store generation is a whole number"))?,
        ),
        None => None,
    };
    let guarded = expected.is_some();
    let saved = DocumentStore::new(root).write_entry(
        access,
        &request.str("file_id"),
        Save {
            write: Write {
                meta: &meta,
                snapshot: &snapshot,
                version: &version,
                blobs: blobs.as_deref(),
                comments,
            },
            checkpoint,
            expected,
        },
    );
    let (mut answer, generation) = match saved {
        Ok(saved) => {
            let mut answer = json!({ "version": saved.written.version });
            if let Some(checkpoint) = &saved.checkpoint {
                answer["checkpoint"] = kit_checkpoint_json(checkpoint);
            }
            (answer, saved.written.generation)
        }
        Err(error) => match committed_of(&error) {
            Some(generation) => (
                json!({ "version": version, "warning": error.to_string() }),
                generation,
            ),
            None => return Err(error),
        },
    };
    if guarded {
        answer["generation"] = json!(generation);
    }
    Ok(answer)
}

/// `{ file_id, expected_root? }`.
pub fn delete_entry_request(root: &Path, access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    // The renderer deletes the data of files that are gone, whatever is stored now.
    DocumentStore::new(root).delete_entry(access, &request.str("file_id"), None)?;
    Ok(Value::Null)
}

/// `{ file_id, expected_root? }` to `{ checkpoints }`, newest first, each as a
/// kit sees it.
pub fn read_history_request(root: &Path, _access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    let checkpoints = read_history(root, &request.str("file_id"))?;
    Ok(json!({ "checkpoints": checkpoints.iter().map(kit_checkpoint_json).collect::<Vec<_>>() }))
}

/// `{ expected_root? }` to `{ entries, version }`.
pub fn read_index_request(root: &Path, _access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    let index = DocumentStore::new(root).read_index()?;
    Ok(json!({ "entries": index.entries, "version": index.version }))
}

/// `{ entries, expected_version, expected_root? }` to `{ version }`.
pub fn write_index_request(root: &Path, access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    let Some(raw) = request.value("entries").and_then(Value::as_object) else {
        return Err(invalid("document index entries must be an object"));
    };
    let entries = raw
        .iter()
        .map(|(path, file_id)| match file_id.as_str() {
            Some(file_id) => Ok((path.clone(), file_id.to_owned())),
            None => Err(invalid("document index entries map paths to file ids")),
        })
        .collect::<io::Result<BTreeMap<_, _>>>()?;
    let expected = request.exact_string("expected_version");
    let version = write_index(root, access, &entries, expected.as_deref())?;
    Ok(json!({ "version": version }))
}

#[cfg(test)]
mod tests;
