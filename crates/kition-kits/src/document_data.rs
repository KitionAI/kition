// Copied from kition-sdk crates/kition-kits/src/document_data.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The document data a headless kit's document keeps beside its workspace file (document-data
//! standard section 5; review fix R2), for `kition mcp` and `kition serve` with a workspace: the
//! comments part (`comments.json`) in `.kition/data/<fileId>/`, as Kition Desktop and the editor
//! pages keep it.
//!
//! - **Opening** ([`bring_in`]): the comments part stored for the file is brought into the document
//!   opened from it (`model.reconcileComments`, kition-headless's `with_document_data`), so the
//!   comments of a format that has no place for them (`.md`) are the agent's to read and answer.
//!   A stored entry that does not read, or a part the kit cannot bring in, holds the file's data
//!   for the session: nothing is written over it.
//! - **Saving** ([`keep`]): the document's comments (`comment.list`) are written as its comments
//!   part, `home` for an extension the kit's `kit.json` names in `collaboration.comments.home`,
//!   `mirror` otherwise, for the file just saved. Over a stored KDM state the part replaces only
//!   the comments, the state (its history, the editor's) is kept: an editor that opens it next
//!   brings the state in line with the part. With no stored state the part goes with the headless
//!   document's own KDM state (`model.state`).
//!
//! Only the store's writer writes (`.kition/data/store.lock`): a host that holds the lock
//! (`kition serve`, [`KitManager::share_store_lock`]) writes under it; another takes it for the
//! write and lets it go. While Kition Desktop holds it the part is not kept (logged). Any other
//! reason the part is not kept comes back in the save's result (`DocumentView::warnings`).
//! A kit that serves neither method keeps none.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use kition_document_store::{Access, DocumentStore, STORE_READ_ONLY, Save, StoreLock, Write, file_stamp, is_damaged};
use kition_kdm::comments_part::{self, CommentsRole, KitionComments};
use kition_kit_host::ClientError;
use kition_kit_process_protocol::{CommandsExecuteParams, ErrorReason, Origin, RpcError, base64};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::definitions::KitDefinition;
use crate::manager::{Caller, KitManager, RunningKit};

/// The workspace paths whose stored document data did not read this session: not written over.
#[derive(Default)]
pub(crate) struct Held(Mutex<HashSet<String>>);

impl Held {
    fn hold(&self, path: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_owned());
    }

    fn holds(&self, path: &str) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).contains(path)
    }
}

/// The extensions (with their dot, lowercase) whose comments part is their home: the kit's
/// `kit.json` `collaboration.comments.home`.
fn home_extensions(kit: &KitDefinition) -> Vec<String> {
    serde_json::from_str::<Value>(kit.manifest)
        .ok()
        .and_then(|manifest| manifest.pointer("/collaboration/comments/home").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_lowercase)
        .collect()
}

fn role_of(kit: &KitDefinition, path: &str) -> CommentsRole {
    let extension = path.rsplit_once('.').map(|(_, extension)| format!(".{}", extension.to_lowercase())).unwrap_or_default();
    if home_extensions(kit).contains(&extension) { CommentsRole::Home } else { CommentsRole::Mirror }
}

fn missing_method(answer: &Result<Value, ClientError>) -> bool {
    matches!(answer, Err(ClientError::Rpc(error)) if error.code == RpcError::METHOD_NOT_FOUND)
}

/// After a headless `file.open` of the workspace file `path`: brings the stored comments part in.
/// A stored part the kit cannot bring in (it serves no `model.reconcileComments`, the part does not
/// read, the kit refuses it) holds the path for the session: [`keep`] does not write the
/// document's own comments over it.
pub(crate) async fn bring_in(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str) {
    let Some(store) = kits.document_store() else { return };
    let comments = match stored_comments(store, path) {
        Ok(Some(comments)) => comments,
        Ok(None) => return,
        Err(error) => {
            eprintln!("[kition] the document data of {path} does not read; it is not written over this session: {error}");
            kits.held_data().hold(path);
            // Its comments still read without the state (standard D5).
            match comments_alone(store, path) {
                Some(comments) => comments,
                None => return,
            }
        }
    };
    let part: Value = match serde_json::from_slice(&comments) {
        Ok(part) => part,
        Err(error) => {
            eprintln!("[kition] {}: the comments kept beside {path} do not read; they are not written over this session: {error}", kit.id);
            kits.held_data().hold(path);
            return;
        }
    };
    let answer = running.request(Caller::User, "model.reconcileComments", json!({ "documentId": document_id, "part": part })).await;
    if missing_method(&answer) {
        eprintln!("[kition] {}: the kit cannot bring in the comments kept beside {path}; they are not written over this session", kit.id);
        kits.held_data().hold(path);
        return;
    }
    if let Err(error) = answer {
        eprintln!("[kition] {}: the comments kept beside {path} could not be brought in; they are not written over this session: {error}", kit.id);
        kits.held_data().hold(path);
    }
}

/// The comments part stored for `path`: the one written with its state, or one stored alone
/// before any state (standard D5); `None`: no id, no part.
fn stored_comments(store: &DocumentStore, path: &str) -> std::io::Result<Option<Vec<u8>>> {
    let Some(file_id) = store.recognize(path)? else { return Ok(None) };
    match store.read_entry(&file_id)? {
        Some(entry) => Ok(entry.comments),
        None => store.read_comments(&file_id),
    }
}

/// The comments part stored for `path`, read without its state (`None`: none reads).
fn comments_alone(store: &DocumentStore, path: &str) -> Option<Vec<u8>> {
    let file_id = store.file_id(path).ok()??;
    store.read_comments(&file_id).ok()?
}

/// Whether `answer` says the kit has no such command (it lists no comments).
fn unknown_command(answer: &Result<Value, ClientError>) -> bool {
    missing_method(answer) || matches!(answer, Err(ClientError::Rpc(error)) if error.reason() == Some(ErrorReason::CommandNotFound))
}

/// After a headless save of the workspace file `path`: keeps the document's comments part. The
/// answer is a warning for the save's result when they are not kept for a reason the person or
/// agent should know (logged too); `None` when they are kept, the kit keeps none, or Kition
/// Desktop holds the store (it keeps the data while it runs; logged).
pub(crate) async fn keep(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str) -> Option<String> {
    let (Some(store), Some(root)) = (kits.document_store(), kits.workspace_dir()) else { return None };
    let warn = |why: String| {
        eprintln!("[kition] {}: {why}", kit.id);
        Some(why)
    };
    if kits.held_data().holds(path) {
        return warn(format!(
            "the comments kept beside {path} are left as they are this session (they did not read, or this kit could not bring them in), so the document's comments were not kept with the save"
        ));
    }
    let params = CommandsExecuteParams {
        document_id: document_id.to_owned(),
        command: "comment.list".to_owned(),
        params: Map::new(),
        origin: Origin::User,
        origin_label: None,
    };
    let Ok(params) = serde_json::to_value(params) else { return None };
    let answer = running.request(Caller::User, "command.execute", params).await;
    let list = match answer {
        Ok(answer) => answer.get("result").cloned().unwrap_or(Value::Null),
        // A kit that lists no comments keeps no part (and deletes none it did not read).
        Err(_) if unknown_command(&answer) => return None,
        Err(error) => return warn(format!("the comments of {path} could not be listed, so they were not kept beside it: {error}")),
    };
    let list = if list.is_array() { json!({ "threads": list }) } else { list };
    let file = root.join(path);
    let (Some(sha256), Ok(metadata)) = (file_sha256(&file), std::fs::metadata(&file)) else {
        return warn(format!("the saved file {path} could not be read, so its comments were not kept beside it"));
    };
    let part = match KitionComments::from_list(role_of(kit, path), &sha256, &list) {
        Ok(part) => part,
        Err(why) => return warn(format!("the comments of {path} are not a comments part, so they were not kept beside it: {why}")),
    };
    let state = running.request(Caller::User, "model.state", json!({ "documentId": document_id })).await;
    let headless_state = match &state {
        Ok(answer) => decoded(answer),
        Err(_) => None,
    };
    let stamp = file_stamp(&metadata);
    let written = match kits.store_lock() {
        Some(lock) => write(store, Access::of(lock), kit, path, &part, &stamp, headless_state),
        None => {
            let lock = StoreLock::open(root);
            let written = write(store, Access::of(&lock), kit, path, &part, &stamp, headless_state);
            lock.release();
            written
        }
    };
    let error = written.err()?;
    if error.to_string().starts_with(STORE_READ_ONLY) {
        eprintln!("[kition] {}: the comments of {path} are not kept beside it while another app holds the document store: {error}", kit.id);
        return None;
    }
    if is_damaged(&error) {
        kits.held_data().hold(path);
    }
    warn(format!("the comments of {path} were not kept beside it: {error}"))
}

/// `model.state`'s snapshot, blobs and version.
fn decoded(answer: &Value) -> Option<(Vec<u8>, Vec<u8>, String)> {
    let snapshot = base64::decode(answer.get("snapshot")?.as_str()?)?;
    let blobs = base64::decode(answer.get("blobs")?.as_str()?)?;
    Some((snapshot, blobs, answer.get("version")?.as_str()?.to_owned()))
}

/// Writes `part` for `path`: over the stored state (kept as it is, with its `fileStamp`: the file
/// changed since, so an editor that opens it takes the file), or with the headless state when none
/// is stored (its `fileStamp` the saved file's `stamp`: the state is the file's), or alone when
/// neither is there (standard D5). Nothing when the stored part is this one and the entry is bound
/// to the file as it is;
/// a part that is the stored one still rewrites the entry when the file changed, so the store
/// recognises the file by its content now.
fn write(
    store: &DocumentStore,
    access: Access,
    kit: &KitDefinition,
    path: &str,
    part: &KitionComments,
    stamp: &str,
    headless_state: Option<(Vec<u8>, Vec<u8>, String)>,
) -> std::io::Result<()> {
    let bytes = part.to_json();
    comments_part::parse(&bytes).map_err(|why| std::io::Error::new(std::io::ErrorKind::InvalidInput, why))?;
    let file_id = store.assign_file_id(path)?;
    let (meta, snapshot, blobs, version) = match store.read_entry(&file_id)? {
        Some(entry) => {
            let bound = entry.file.as_ref().is_some_and(|file| file.sha256 == part.file.sha256) && entry.meta["path"].as_str() == Some(path);
            if bound && entry.comments.as_deref() == Some(bytes.as_slice()) {
                return Ok(());
            }
            let mut meta = entry.meta;
            if let Some(meta) = meta.as_object_mut() {
                meta.insert("path".to_owned(), json!(path));
            }
            (meta, entry.snapshot, entry.blobs, entry.version)
        }
        None => match headless_state {
            Some((snapshot, blobs, version)) => {
                (json!({ "fileId": file_id, "kit": kit.id, "path": path, "fileStamp": stamp }), snapshot, Some(blobs), version)
            }
            None => {
                let meta = json!({ "fileId": file_id, "kit": kit.id, "path": path, "fileStamp": stamp });
                return store.write_comments(access, &file_id, &meta, &bytes);
            }
        },
    };
    let write = Write { meta: &meta, snapshot: &snapshot, version: &version, blobs: blobs.as_deref(), comments: Some(&bytes) };
    store.write_entry(access, &file_id, Save { write, checkpoint: None }).map(|_| ())
}

fn file_sha256(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(hex::encode(Sha256::digest(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kition_document_store::Entry;

    fn ok<T>(result: std::io::Result<T>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    fn kit() -> &'static KitDefinition {
        KitDefinition::from_manifest(&json!({
            "id": "kit.memo", "name": "Memo", "version": "1.0.0",
            "formats": [{ "id": "memo", "extensions": ["memo"], "role": "edit" }, { "id": "text", "extensions": ["txt"], "role": "edit" }],
            "agent": { "prefix": "memo" },
            "collaboration": { "comments": { "home": [".MEMO"] } }
        }))
        .unwrap_or_else(|why| panic!("{why}"))
    }

    fn part(role: CommentsRole, body: &str) -> KitionComments {
        let list = json!({ "threads": [{ "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false,
            "comments": [{ "id": "comment:c1", "author": "u_1", "body": body }] }] });
        KitionComments::from_list(role, &"a".repeat(64), &list).unwrap_or_else(|why| panic!("{why}"))
    }

    fn entry(store: &DocumentStore, path: &str) -> Entry {
        let file_id = ok(store.file_id(path)).unwrap_or_else(|| panic!("no id"));
        ok(store.read_entry(&file_id)).unwrap_or_else(|| panic!("no entry"))
    }

    #[test]
    fn the_part_is_home_for_the_extensions_the_kit_names() {
        assert_eq!(role_of(kit(), "notes/a.memo"), CommentsRole::Home);
        assert_eq!(role_of(kit(), "a.txt"), CommentsRole::Mirror);
        assert_eq!(role_of(kit(), "README"), CommentsRole::Mirror);
    }

    /// With no stored state, the part goes with the headless document's KDM state; over a stored
    /// state, only the comments change and the state is kept; without either, the part is stored
    /// alone (standard D5) and no state is made up.
    #[test]
    fn keeps_the_part_with_the_state_stored_or_the_headless_one() {
        let temp = ok(tempfile::tempdir());
        let root = temp.path().join("workspace");
        ok(std::fs::create_dir_all(&root));
        ok(std::fs::write(root.join("a.memo"), b"text"));
        let store = DocumentStore::new(&root);
        let first = part(CommentsRole::Home, "First");
        ok(write(&store, Access::Writer, kit(), "b.memo", &first, "\"4-1\"", None));
        assert_eq!(ok(store.file_id("b.memo")).and_then(|file_id| ok(store.read_entry(&file_id))), None, "no state: none made up");
        assert_eq!(ok(store.file_id("b.memo")).and_then(|file_id| ok(store.read_comments(&file_id))), Some(first.to_json()), "the part alone");
        ok(write(&store, Access::Writer, kit(), "a.memo", &first, "\"4-1\"", Some((b"headless".to_vec(), Vec::new(), "AQ==".to_owned()))));
        let written = entry(&store, "a.memo");
        assert_eq!((written.snapshot.as_slice(), written.comments), (b"headless".as_slice(), Some(first.to_json())));
        assert_eq!(written.meta["kit"], "kit.memo");
        assert_eq!(written.meta["fileStamp"], "\"4-1\"", "the headless state is the saved file's: its stamp");
        // An editor's state is kept as it is; only the part changes.
        let file_id = ok(store.file_id("a.memo")).unwrap_or_default();
        let meta = json!({ "fileId": file_id, "kit": "kit.memo", "path": "a.memo", "fileStamp": "s1" });
        let save = Save { write: Write { meta: &meta, snapshot: b"editor", version: "Ag==", blobs: None, comments: None }, checkpoint: None };
        ok(store.write_entry(Access::Writer, &file_id, save));
        let second = part(CommentsRole::Home, "Second");
        ok(write(&store, Access::Writer, kit(), "a.memo", &second, "\"4-2\"", Some((b"headless".to_vec(), Vec::new(), "AQ==".to_owned()))));
        let written = entry(&store, "a.memo");
        assert_eq!((written.snapshot.as_slice(), written.version.as_str(), written.comments), (b"editor".as_slice(), "Ag==", Some(second.to_json())));
        assert_eq!(written.meta["fileStamp"], "s1", "the editor's state keeps the stamp of the file it was read from");
        // Not the store's writer: nothing is written.
        let refused = write(&store, Access::ReadOnly, kit(), "a.memo", &first, "\"4-2\"", None);
        assert!(refused.is_err());
        assert_eq!(entry(&store, "a.memo").comments, Some(second.to_json()));
    }

    /// A part that is the stored one still rewrites the entry when the file changed since the entry
    /// was bound to it, and the store records the file as it is now (hashed again, though the
    /// editor's stamp is the same), so the file is recognised by its new content.
    #[test]
    fn a_changed_file_is_bound_again_though_its_comments_are_the_same() {
        let temp = ok(tempfile::tempdir());
        let root = temp.path().join("workspace");
        ok(std::fs::create_dir_all(&root));
        ok(std::fs::write(root.join("a.memo"), b"text"));
        let store = DocumentStore::new(&root);
        let saved = b"text, saved headless";
        let sha256 = hex::encode(Sha256::digest(saved));
        let list = json!({ "threads": [{ "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false,
            "comments": [{ "id": "comment:c1", "author": "u_1", "body": "Same" }] }] });
        let same = KitionComments::from_list(CommentsRole::Home, &sha256, &list).unwrap_or_else(|why| panic!("{why}"));
        let file_id = ok(store.assign_file_id("a.memo"));
        let meta = json!({ "fileId": file_id, "kit": "kit.memo", "path": "a.memo", "fileStamp": "s1" });
        let bytes = same.to_json();
        let save = Save { write: Write { meta: &meta, snapshot: b"editor", version: "Ag==", blobs: None, comments: Some(&bytes) }, checkpoint: None };
        ok(store.write_entry(Access::Writer, &file_id, save));
        assert_eq!(entry(&store, "a.memo").file.map(|file| file.sha256), Some(hex::encode(Sha256::digest(b"text"))));
        ok(std::fs::write(root.join("a.memo"), saved));
        ok(write(&store, Access::Writer, kit(), "a.memo", &same, "\"14-1\"", None));
        let written = entry(&store, "a.memo");
        assert_eq!(written.file.map(|file| file.sha256), Some(sha256));
        assert_eq!((written.snapshot.as_slice(), written.meta["fileStamp"].as_str()), (b"editor".as_slice(), Some("s1")));
        assert_eq!(written.comments, Some(bytes));
    }
}
