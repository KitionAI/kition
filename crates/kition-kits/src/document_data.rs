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
//! write and lets it go. While another app (Kition Desktop) holds it the part is not kept. Every
//! reason the part is not kept comes back in the save's result (`DocumentView::warnings`), and is
//! logged.
//! A kit that serves neither method keeps none.
//!
//! A save commits over the data the document read when it opened, and over nothing else: opening
//! records the store's commit generation of the data it brought in, and the save's write names it,
//! so the store refuses it when another writer (an editor page, another headless document, a
//! draft's merge) committed since. The stored data is then left as it is and the save's warning
//! says so: bringing the newer part in again would let it win over the document's own comments (a
//! `home` part decides which threads exist), so the document is opened again instead. A document
//! that read nothing of the file (a save under another name) commits only where nothing is stored.
//!
//! What a document read is a record of the document's session ([`Held`]), not of its path: it is
//! made by an open that read the stored data and brought it in (a fresh open, and the open again
//! of a document the kit read again from its file), kept as it is when an open answers the document
//! already open with unsaved work (no second reconciliation over it), made again when the kit's
//! document is replaced (its process restarted or reclaimed, an explicit reload, a change on
//! disk), and dropped when the document closes. A document whose data did not read is held for its
//! session only: the next fresh open that reads it may write again. A clean document reused while
//! its stored data moved on is brought in line with it before it may write.
//!
//! The data a save has not kept yet (its comments, after the file was written) is marked pending
//! on the session until [`keep`] keeps it, apart from the file's dirtiness: a document with
//! pending data is not reconciled over, and its process is not reclaimed while it cannot be kept.
//! When the file of a clean document with pending comments changes on disk, the comments are listed
//! before the kit reads the file again and brought back into the document read again
//! ([`before_reread`], [`carry_across`]); a kit that confirms it lists no comments has none pending.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use kition_document_store::{
    Access, Data, DocumentStore, Generation, STORE_READ_ONLY, Save, StoreLock, Write, committed_of, conflict_of, file_stamp, is_damaged,
};
use kition_kdm::comments_part::{self, CommentsRole, KitionComments};
use kition_kit_host::ClientError;
use kition_kit_process_protocol::{CommandsExecuteParams, ErrorReason, Origin, RpcError, base64};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::definitions::KitDefinition;
use crate::manager::{Caller, KitManager, RunningKit};

/// The document a kit holds, as one session: the kit process (its namespace, new on every launch)
/// and the kit's id of the document in it (new on every fresh open).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Incarnation {
    pub(crate) namespace: String,
    pub(crate) wire: String,
}

/// What a headless document read of its file's document data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// Read and brought in at this generation (or committed at it since): its saves commit over it.
    /// [`Generation::NONE`]: nothing was stored.
    At(Generation),
    /// What is stored did not read, or the kit could not bring it in: nothing is written over it
    /// while this session lasts.
    Unread,
}

struct Session {
    path: String,
    incarnation: Incarnation,
    read: Read,
    /// The file's stamp when the data was read or kept: an open that finds another one finds a
    /// document the kit may have read again from its file.
    stamp: Option<String>,
    /// A save wrote the file and its data is not kept yet.
    pending: bool,
}

/// What a session holds for an open: what it read, its file's stamp then, and whether it has data
/// not kept yet.
#[derive(Clone, Debug)]
pub(crate) struct Recorded {
    pub(crate) read: Read,
    pub(crate) stamp: Option<String>,
    pub(crate) pending: bool,
}

/// Each headless document's session record (public document id -> what it read of which path).
#[derive(Default)]
pub(crate) struct Held {
    sessions: Mutex<HashMap<String, Session>>,
}

impl Held {
    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The document `document_id` (this `incarnation` of it) read the data of `path` as `read`.
    pub(crate) fn begin(&self, document_id: &str, path: &str, incarnation: Incarnation, read: Read, stamp: Option<String>) {
        let session = Session { path: path.to_owned(), incarnation, read, stamp, pending: false };
        self.sessions().insert(document_id.to_owned(), session);
    }

    /// What this session of `document_id` read of `path`; `None` when it read nothing of it, or the
    /// record is of a document the kit replaced since (another process or another document).
    pub(crate) fn recorded(&self, document_id: &str, path: &str, incarnation: &Incarnation) -> Option<Recorded> {
        let sessions = self.sessions();
        let session = sessions.get(document_id).filter(|session| session.path == path && session.incarnation == *incarnation)?;
        Some(Recorded { read: session.read, stamp: session.stamp.clone(), pending: session.pending })
    }

    /// A save of `document_id` to `path` wrote, or is about to write, the file: its data is pending
    /// until kept. A session with no record of `path` (a save under another name) gets one that read
    /// nothing there.
    pub(crate) fn mark_pending(&self, document_id: &str, path: &str, incarnation: &Incarnation) {
        let mut sessions = self.sessions();
        match sessions.get_mut(document_id).filter(|session| session.path == path && session.incarnation == *incarnation) {
            Some(session) => session.pending = true,
            None => {
                let session =
                    Session { path: path.to_owned(), incarnation: incarnation.clone(), read: Read::At(Generation::NONE), stamp: None, pending: true };
                sessions.insert(document_id.to_owned(), session);
            }
        }
    }

    /// The session's data is kept (committed at `generation`, the file at `stamp`), or there was
    /// none to keep (`generation` `None`).
    fn kept(&self, document_id: &str, path: &str, incarnation: &Incarnation, generation: Option<Generation>, stamp: Option<String>) {
        let mut sessions = self.sessions();
        if let Some(session) = sessions.get_mut(document_id).filter(|session| session.path == path && session.incarnation == *incarnation) {
            session.pending = false;
            if let Some(generation) = generation {
                session.read = Read::At(generation);
                session.stamp = stamp;
            }
        } else if let Some(generation) = generation {
            sessions.insert(
                document_id.to_owned(),
                Session { path: path.to_owned(), incarnation: incarnation.clone(), read: Read::At(generation), stamp, pending: false },
            );
        }
    }

    /// What is stored did not read: the session writes nothing over it from now on.
    fn unread(&self, document_id: &str, path: &str, incarnation: &Incarnation) {
        let mut sessions = self.sessions();
        if let Some(session) = sessions.get_mut(document_id).filter(|session| session.path == path && session.incarnation == *incarnation) {
            session.read = Read::Unread;
        }
    }

    /// Whether the session of `document_id` has data a save did not keep.
    pub(crate) fn pending(&self, document_id: &str) -> bool {
        self.sessions().get(document_id).is_some_and(|session| session.pending)
    }

    /// The document closed, or the kit dropped it: its record goes.
    pub(crate) fn forget(&self, document_id: &str) {
        self.sessions().remove(document_id);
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

pub(crate) fn role_of(kit: &KitDefinition, path: &str) -> CommentsRole {
    let extension = path.rsplit_once('.').map(|(_, extension)| format!(".{}", extension.to_lowercase())).unwrap_or_default();
    if home_extensions(kit).contains(&extension) { CommentsRole::Home } else { CommentsRole::Mirror }
}

fn missing_method(answer: &Result<Value, ClientError>) -> bool {
    matches!(answer, Err(ClientError::Rpc(error)) if error.code == RpcError::METHOD_NOT_FOUND)
}

/// The stamp of the workspace file `path` now (`None`: it does not read).
pub(crate) fn stamp_of(kits: &KitManager, path: &str) -> Option<String> {
    let root = kits.workspace_dir()?;
    std::fs::metadata(root.join(path)).ok().map(|metadata| file_stamp(&metadata))
}

/// After a fresh headless open of the workspace file `path` (or one that replaced the kit's
/// document): reads what is stored for the file, as one with its generation
/// ([`DocumentStore::read_data`]), brings its comments part in (`model.reconcileComments`), and
/// records the session ([`Held::begin`]). Permission to write over the stored data is the end of a
/// read that read it and a reconciliation that took it in; anything else (data that does not read,
/// a part that does not parse, a kit that serves no `model.reconcileComments` or refuses the
/// part) records the session as [`Read::Unread`], so [`keep`] writes nothing over it while the
/// session lasts. With `refresh`, the document is one reused clean while its stored data moved on:
/// with no part stored now, a `home` part with no threads is brought in, so threads the store no
/// longer holds go from it too.
pub(crate) async fn bring_in(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str, refresh: bool) -> Read {
    let incarnation = running.incarnation(document_id);
    let stamp = stamp_of(kits, path);
    let read = reconciled(kits, kit, running, path, document_id, refresh).await;
    kits.held_data().begin(document_id, path, incarnation, read, stamp);
    read
}

async fn reconciled(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str, refresh: bool) -> Read {
    let Some(store) = kits.document_store() else { return Read::At(Generation::NONE) };
    let unread = |why: String| {
        eprintln!("[kition] {}: {why}; they are not written over while this document is open", kit.id);
        Read::Unread
    };
    let file_id = match store.recognize(path) {
        Ok(Some(file_id)) => file_id,
        Ok(None) => return Read::At(Generation::NONE),
        Err(error) => return unread(format!("the document data of {path} does not read: {error}")),
    };
    let data = match store.read_data(&file_id) {
        Ok(data) => data,
        Err(error) => return unread(format!("the document data of {path} does not read: {error}")),
    };
    let generation = data.generation();
    let part = match (data.comments(), refresh) {
        (Some(bytes), _) => match serde_json::from_slice::<Value>(bytes) {
            Ok(part) => Some(part),
            Err(error) => return unread(format!("the comments kept beside {path} do not read: {error}")),
        },
        (None, true) if generation.is_some() && role_of(kit, path) == CommentsRole::Home => {
            let Some(sha256) = kits.workspace_dir().and_then(|root| file_sha256(&root.join(path))) else {
                return unread(format!("{path} does not read"));
            };
            match KitionComments::from_list(CommentsRole::Home, &sha256, &json!({ "threads": [] })) {
                Ok(part) => serde_json::from_slice(&part.to_json()).ok(),
                Err(why) => return unread(format!("the comments of {path} could not be made: {why}")),
            }
        }
        (None, _) => None,
    };
    if let Some(part) = part {
        let answer = running.request(Caller::User, "model.reconcileComments", json!({ "documentId": document_id, "part": part })).await;
        if missing_method(&answer) {
            return unread(format!("the kit cannot bring in the comments kept beside {path}"));
        }
        if let Err(error) = answer {
            return unread(format!("the comments kept beside {path} could not be brought in: {error}"));
        }
    }
    match (generation, data) {
        (Some(generation), _) => Read::At(generation),
        (None, Data::Unreadable { error, .. }) => unread(format!("the document data of {path} does not read: {error}")),
        (None, _) => Read::Unread,
    }
}

/// The generation the manifest of `path` names now, read without the state
/// ([`DocumentStore::named_generation`]; `None`: it does not read).
pub(crate) fn stored_generation(kits: &KitManager, path: &str) -> Option<Generation> {
    let store = kits.document_store()?;
    match store.file_id(path).ok()? {
        None => Some(Generation::NONE),
        Some(file_id) => store.named_generation(&file_id).ok(),
    }
}

/// Whether the kit lists the comments of the open document `document_id` (`comment.list` is one of
/// its commands): `false` only when it answers it has no such command.
pub(crate) async fn lists_comments(running: &RunningKit, document_id: &str) -> bool {
    let params = json!({ "documentId": document_id, "command": "comment.list", "params": {}, "origin": "user" });
    !unknown_command(&running.request(Caller::User, "command.execute", params).await)
}

/// Whether `answer` says the kit has no such command (it lists no comments).
fn unknown_command(answer: &Result<Value, ClientError>) -> bool {
    missing_method(answer) || matches!(answer, Err(ClientError::Rpc(error)) if error.reason() == Some(ErrorReason::CommandNotFound))
}

/// What a clean document whose data a save did not keep holds before the kit reads its changed file
/// again ([`before_reread`]).
pub(crate) enum Unkept {
    /// Nothing the reread drops: the kit lists no comments, or the file holds them (a `mirror`).
    Nothing,
    /// Its comments, as the `home` part of the file as it is now, to bring into the document read again.
    Part(Value),
    /// Its comments could not be listed: the reread would drop them unkept, so the kit is not told.
    Unlisted(String),
}

/// Before the kit reads the file `path` again for a clean document with data a save did not keep
/// (a change on disk): the comments the reread would drop, which only the document data holds (a
/// `home` part), listed now so they are carried across it ([`carry_across`]). A draft that is a copy
/// of its file keeps the same beside the copy (`drafts.rs`).
pub(crate) async fn before_reread(kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str, root: &Path) -> Unkept {
    if role_of(kit, path) != CommentsRole::Home {
        return Unkept::Nothing;
    }
    let params = json!({ "documentId": document_id, "command": "comment.list", "params": {}, "origin": "user" });
    let answer = running.request(Caller::User, "command.execute", params).await;
    let list = match answer {
        Ok(answer) => answer.get("result").cloned().unwrap_or(Value::Null),
        Err(_) if unknown_command(&answer) => return Unkept::Nothing,
        Err(error) => return Unkept::Unlisted(format!("the comments of {path} could not be listed: {error}")),
    };
    if list.is_null() {
        return Unkept::Nothing;
    }
    let list = if list.is_array() { json!({ "threads": list }) } else { list };
    let Some(sha256) = file_sha256(&root.join(path)) else { return Unkept::Unlisted(format!("{path} does not read")) };
    match KitionComments::from_list(CommentsRole::Home, &sha256, &list).ok().and_then(|part| serde_json::from_slice(&part.to_json()).ok()) {
        Some(part) => Unkept::Part(part),
        None => Unkept::Unlisted(format!("the comments of {path} are not a comments part")),
    }
}

/// After the kit read the file `path` again for a document whose comments were listed before it
/// ([`before_reread`]): brings them into the document read again, so its record (what it read, and
/// that its data is pending) stays true and a later keep writes them. When they cannot be brought in,
/// the document no longer holds them: nothing is pending, and nothing is written over the stored
/// data while this session lasts (its comments are not the ones it read).
pub(crate) async fn carry_across(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str, part: Value) {
    let answer = running.request(Caller::User, "model.reconcileComments", json!({ "documentId": document_id, "part": part })).await;
    if let Err(error) = answer {
        eprintln!(
            "[kition] {}: {path} changed on disk and was read again; the comments a save had not kept beside it could not be brought back in ({error}), so they are lost from the document, and the stored ones are left as they are",
            kit.id
        );
        let incarnation = running.incarnation(document_id);
        let held = kits.held_data();
        held.kept(document_id, path, &incarnation, None, None);
        held.unread(document_id, path, &incarnation);
    }
}

/// What [`keep_outcome`] did with a document's comments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Keeping {
    /// Kept beside the file (or what is stored is already them).
    Kept,
    /// The kit lists no comments (`comment.list` is none of its commands): it keeps none.
    Unlisted,
    /// Not kept, and why (a warning for the save's result).
    NotKept(String),
}

/// After a headless save of the workspace file `path`: keeps the document's comments part. The
/// answer is a warning for the save's result when they are not kept (logged too), another app
/// holding the store included (standard D18); `None` when they are kept or the kit keeps none.
pub(crate) async fn keep(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str) -> Option<String> {
    match keep_outcome(kits, kit, running, path, document_id).await {
        Keeping::Kept | Keeping::Unlisted => None,
        Keeping::NotKept(why) => Some(why),
    }
}

/// [`keep`], saying whether the comments were kept, the kit keeps none, or they were not kept.
pub(crate) async fn keep_outcome(kits: &KitManager, kit: &KitDefinition, running: &RunningKit, path: &str, document_id: &str) -> Keeping {
    let (Some(store), Some(root)) = (kits.document_store(), kits.workspace_dir()) else { return Keeping::Unlisted };
    let incarnation = running.incarnation(document_id);
    let warn = |why: String| {
        eprintln!("[kition] {}: {why}", kit.id);
        Keeping::NotKept(why)
    };
    // Listed first, also for a session that did not read the stored data: a kit that confirms it
    // lists no comments has none to keep (the stored data stays as it is), so nothing stays pending.
    let unread = kits.held_data().recorded(document_id, path, &incarnation).is_some_and(|recorded| recorded.read == Read::Unread);
    let params = CommandsExecuteParams {
        document_id: document_id.to_owned(),
        command: "comment.list".to_owned(),
        params: Map::new(),
        origin: Origin::User,
        origin_label: None,
    };
    let Ok(params) = serde_json::to_value(params) else { return warn(format!("the comments of {path} could not be listed")) };
    let answer = running.request(Caller::User, "command.execute", params).await;
    let list = match answer {
        Ok(answer) => answer.get("result").cloned().unwrap_or(Value::Null),
        // A kit that lists no comments keeps no part (and deletes none it did not read).
        Err(_) if unknown_command(&answer) => {
            kits.held_data().kept(document_id, path, &incarnation, None, None);
            return Keeping::Unlisted;
        }
        Err(_) if unread => return warn(unread_warning(path)),
        Err(error) => return warn(format!("the comments of {path} could not be listed, so they were not kept beside it: {error}")),
    };
    if unread {
        return warn(unread_warning(path));
    }
    // No list at all (a command that answers nothing): the kit lists no comments.
    if list.is_null() {
        kits.held_data().kept(document_id, path, &incarnation, None, None);
        return Keeping::Unlisted;
    }
    let list = if list.is_array() { json!({ "threads": list }) } else { list };
    let state = running.request(Caller::User, "model.state", json!({ "documentId": document_id })).await;
    let headless_state = match &state {
        Ok(answer) => decoded(answer),
        Err(_) => None,
    };
    let lock = kits.store_lock().map(|lock| &**lock);
    match keep_listed(store, root, lock, kits.held_data(), kit, path, (document_id, &incarnation), &list, headless_state) {
        None => Keeping::Kept,
        Some(why) => warn(why),
    }
}

fn unread_warning(path: &str) -> String {
    format!(
        "the comments kept beside {path} are left as they are while this document is open (they did not read, or this kit could not bring them in), so the document's comments were not kept with the save; open {path} again to read them"
    )
}

/// [`keep`] once the document's comments are listed (`list`, `comment.list`'s answer) and its
/// headless KDM state read: writes them as the part of `path` under `lock` (the host's hold on the
/// store), else under a hold taken for the write, over the generation the document (its id and
/// incarnation) read ([`Held::recorded`]; nothing stored when it read none). The answer is why they
/// were not kept.
#[allow(clippy::too_many_arguments)]
fn keep_listed(
    store: &DocumentStore,
    root: &Path,
    lock: Option<&StoreLock>,
    held: &Held,
    kit: &KitDefinition,
    path: &str,
    (document_id, incarnation): (&str, &Incarnation),
    list: &Value,
    headless_state: Option<(Vec<u8>, Vec<u8>, String)>,
) -> Option<String> {
    let expected = match held.recorded(document_id, path, incarnation).map(|recorded| recorded.read) {
        Some(Read::Unread) => return Some(unread_warning(path)),
        Some(Read::At(generation)) => generation,
        None => Generation::NONE,
    };
    let file = root.join(path);
    let (Some(sha256), Ok(metadata)) = (file_sha256(&file), std::fs::metadata(&file)) else {
        return Some(format!("the saved file {path} could not be read, so its comments were not kept beside it"));
    };
    let part = match KitionComments::from_list(role_of(kit, path), &sha256, list) {
        Ok(part) => part,
        Err(why) => return Some(format!("the comments of {path} are not a comments part, so they were not kept beside it: {why}")),
    };
    let stamp = file_stamp(&metadata);
    let written = match lock {
        Some(lock) => write(store, Access::of(lock), kit, path, &part, &stamp, headless_state, expected),
        None => {
            let lock = StoreLock::open(root);
            let written = write(store, Access::of(&lock), kit, path, &part, &stamp, headless_state, expected);
            lock.release();
            written
        }
    };
    let error = match written {
        Ok(generation) => {
            // The next save of this document commits over what this one committed.
            held.kept(document_id, path, incarnation, Some(generation), Some(stamp));
            return None;
        }
        Err(error) => error,
    };
    if let Some(generation) = committed_of(&error) {
        // Committed, then a later step failed: the session holds what it committed.
        held.kept(document_id, path, incarnation, Some(generation), Some(stamp));
        return Some(format!("the comments of {path} were kept beside it, then a later step failed: {error}"));
    }
    if conflict_of(&error).is_some() {
        return Some(format!(
            "the comments of {path} were not kept beside it: its document data changed since this document read it (another editor, save or merge committed it), so it is left as it is; open {path} again to see both"
        ));
    }
    if error.to_string().starts_with(STORE_READ_ONLY) {
        return Some(format!(
            "the comments of {path} were not kept beside it: another app (such as Kition Desktop) holds the workspace's document data, so this save wrote the file only"
        ));
    }
    if is_damaged(&error) {
        held.unread(document_id, path, incarnation);
    }
    Some(format!("the comments of {path} were not kept beside it: {error}"))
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
/// recognises the file by its content now. Only over the generation `expected` (the store refuses
/// it otherwise, `DATA_CONFLICT`); answers the generation stored after it.
#[allow(clippy::too_many_arguments)]
fn write(
    store: &DocumentStore,
    access: Access,
    kit: &KitDefinition,
    path: &str,
    part: &KitionComments,
    stamp: &str,
    headless_state: Option<(Vec<u8>, Vec<u8>, String)>,
    expected: Generation,
) -> std::io::Result<Generation> {
    let bytes = part.to_json();
    comments_part::parse(&bytes).map_err(|why| std::io::Error::new(std::io::ErrorKind::InvalidInput, why))?;
    let file_id = store.assign_file_id(path)?;
    let (meta, snapshot, blobs, version) = match store.read_entry(&file_id)? {
        Some(entry) => {
            let bound = entry.file.as_ref().is_some_and(|file| file.sha256 == part.file.sha256) && entry.meta["path"].as_str() == Some(path);
            if bound && entry.comments.as_deref() == Some(bytes.as_slice()) && entry.generation == expected {
                return Ok(entry.generation);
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
                return store.write_comments(access, &file_id, &meta, &bytes, Some(expected));
            }
        },
    };
    let write = Write { meta: &meta, snapshot: &snapshot, version: &version, blobs: blobs.as_deref(), comments: Some(&bytes) };
    store.write_entry(access, &file_id, Save { write, checkpoint: None, expected: Some(expected) }).map(|saved| saved.written.generation)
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

    /// The generation stored for `path` now: what a document that read it commits over.
    fn now(store: &DocumentStore, path: &str) -> Generation {
        ok(store.file_id(path)).map_or(Generation::NONE, |file_id| ok(store.generation(&file_id)))
    }

    fn session(wire: &str) -> Incarnation {
        Incarnation { namespace: "process-1".to_owned(), wire: wire.to_owned() }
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
        ok(write(&store, Access::Writer, kit(), "b.memo", &first, "\"4-1\"", None, now(&store, "b.memo")));
        assert_eq!(ok(store.file_id("b.memo")).and_then(|file_id| ok(store.read_entry(&file_id))), None, "no state: none made up");
        assert_eq!(ok(store.file_id("b.memo")).and_then(|file_id| ok(store.read_comments(&file_id))), Some(first.to_json()), "the part alone");
        ok(write(
            &store,
            Access::Writer,
            kit(),
            "a.memo",
            &first,
            "\"4-1\"",
            Some((b"headless".to_vec(), Vec::new(), "AQ==".to_owned())),
            now(&store, "a.memo"),
        ));
        let written = entry(&store, "a.memo");
        assert_eq!((written.snapshot.as_slice(), written.comments), (b"headless".as_slice(), Some(first.to_json())));
        assert_eq!(written.meta["kit"], "kit.memo");
        assert_eq!(written.meta["fileStamp"], "\"4-1\"", "the headless state is the saved file's: its stamp");
        // An editor's state is kept as it is; only the part changes.
        let file_id = ok(store.file_id("a.memo")).unwrap_or_default();
        let meta = json!({ "fileId": file_id, "kit": "kit.memo", "path": "a.memo", "fileStamp": "s1" });
        let save = Save {
            write: Write { meta: &meta, snapshot: b"editor", version: "Ag==", blobs: None, comments: None },
            checkpoint: None,
            expected: None,
        };
        ok(store.write_entry(Access::Writer, &file_id, save));
        let second = part(CommentsRole::Home, "Second");
        ok(write(
            &store,
            Access::Writer,
            kit(),
            "a.memo",
            &second,
            "\"4-2\"",
            Some((b"headless".to_vec(), Vec::new(), "AQ==".to_owned())),
            now(&store, "a.memo"),
        ));
        let written = entry(&store, "a.memo");
        assert_eq!((written.snapshot.as_slice(), written.version.as_str(), written.comments), (b"editor".as_slice(), "Ag==", Some(second.to_json())));
        assert_eq!(written.meta["fileStamp"], "s1", "the editor's state keeps the stamp of the file it was read from");
        // Not the store's writer: nothing is written.
        let refused = write(&store, Access::ReadOnly, kit(), "a.memo", &first, "\"4-2\"", None, now(&store, "a.memo"));
        assert!(refused.is_err());
        assert_eq!(entry(&store, "a.memo").comments, Some(second.to_json()));
    }

    /// While another app holds the workspace's document store, a save keeps no comments part and
    /// its answer says so (standard D18), as for every other reason they are not kept.
    #[test]
    fn a_held_store_is_a_warning_of_the_save() {
        let temp = ok(tempfile::tempdir());
        let root = temp.path().join("workspace");
        ok(std::fs::create_dir_all(&root));
        ok(std::fs::write(root.join("a.memo"), b"text"));
        let store = DocumentStore::new(&root);
        let list = json!({ "threads": [{ "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false,
            "comments": [{ "id": "comment:c1", "author": "u_1", "body": "Kept?" }] }] });
        let holder = StoreLock::open(&root);
        assert!(holder.is_writer());
        let held = Held::default();
        let warning = keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("1")), &list, None);
        assert!(warning.as_deref().is_some_and(|why| why.contains("another app") && why.contains("a.memo")), "{warning:?}");
        assert_eq!(ok(store.file_id("a.memo")).and_then(|file_id| ok(store.read_comments(&file_id))), None, "nothing written");
        holder.release();
        assert_eq!(
            keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("1")), &list, None),
            None,
            "kept once the store is free"
        );
        assert!(ok(store.file_id("a.memo")).and_then(|file_id| ok(store.read_comments(&file_id))).is_some());
    }

    /// A headless save commits over the data its document read when it opened, and over nothing
    /// else: when another writer committed since (here an editor that kept only the comments, over
    /// the same KDM state and version), the save keeps nothing, says why, and the newer comments
    /// stay; a document that read nothing of the file does not write over what is stored either.
    #[test]
    fn a_save_does_not_write_over_data_committed_since_its_document_read_it() {
        let temp = ok(tempfile::tempdir());
        let root = temp.path().join("workspace");
        ok(std::fs::create_dir_all(&root));
        ok(std::fs::write(root.join("a.memo"), b"text"));
        let store = DocumentStore::new(&root);
        let held = Held::default();
        let list = |body: &str| {
            json!({ "threads": [{ "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false,
                "comments": [{ "id": "comment:c1", "author": "u_1", "body": body }] }] })
        };
        // The document opened with an editor's state and its comments, generation `read`.
        let file_id = ok(store.assign_file_id("a.memo"));
        let meta = json!({ "fileId": file_id, "kit": "kit.memo", "path": "a.memo", "fileStamp": "s1" });
        let first = part(CommentsRole::Home, "First").to_json();
        let write_editor = |comments: &[u8], expected| {
            let write = Write { meta: &meta, snapshot: b"editor", version: "Ag==", blobs: None, comments: Some(comments) };
            ok(store.write_entry(Access::Writer, &file_id, Save { write, checkpoint: None, expected })).written.generation
        };
        let read = write_editor(&first, None);
        held.begin("doc-1", "a.memo", session("1"), Read::At(read), None);
        // An editor commits newer comments over the same state and KDM version.
        let newer = part(CommentsRole::Home, "Newer").to_json();
        let committed = write_editor(&newer, Some(read));
        let warning = keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("1")), &list("Headless"), None);
        assert!(warning.as_deref().is_some_and(|why| why.contains("changed since") && why.contains("a.memo")), "{warning:?}");
        assert_eq!(entry(&store, "a.memo").comments, Some(newer.clone()), "the newer comments stay");
        assert_eq!(entry(&store, "a.memo").generation, committed);
        // A document that read nothing of the file (saved under its name) writes over nothing.
        let blind = keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-2", &session("2")), &list("Blind"), None);
        assert!(blind.is_some(), "{blind:?}");
        assert_eq!(entry(&store, "a.memo").comments, Some(newer));
        // Read again, it commits, and its next save commits over its own commit.
        held.begin("doc-1", "a.memo", session("1"), Read::At(committed), None);
        assert_eq!(keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("1")), &list("Headless"), None), None);
        assert_eq!(keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("1")), &list("Headless again"), None), None);
        assert!(entry(&store, "a.memo").comments.is_some_and(|bytes| String::from_utf8_lossy(&bytes).contains("Headless again")));
    }

    /// The record of what a document read belongs to its session: a replaced document (another
    /// process, or another document under the same public id) has none and writes only where
    /// nothing is stored; a session that did not read the data writes nothing over it, and a new
    /// session of the same path, which read it, writes again; a closed document's record goes.
    #[test]
    fn what_a_document_read_is_its_sessions_record() {
        let temp = ok(tempfile::tempdir());
        let root = temp.path().join("workspace");
        ok(std::fs::create_dir_all(&root));
        ok(std::fs::write(root.join("a.memo"), b"text"));
        let store = DocumentStore::new(&root);
        let held = Held::default();
        let list = json!({ "threads": [{ "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false,
            "comments": [{ "id": "comment:c1", "author": "u_1", "body": "Kept" }] }] });
        let stored = ok(write(&store, Access::Writer, kit(), "a.memo", &part(CommentsRole::Home, "Stored"), "s", None, Generation::NONE));
        // The session that read it writes over it; the same public id in a restarted process does not.
        held.begin("doc-1", "a.memo", session("1"), Read::At(stored), None);
        let restarted = Incarnation { namespace: "process-2".to_owned(), wire: "1".to_owned() };
        assert!(held.recorded("doc-1", "a.memo", &restarted).is_none());
        let replaced = keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &restarted), &list, None);
        assert!(replaced.is_some(), "a replaced document writes over nothing it did not read");
        let stored_part = ok(store.read_comments(&ok(store.file_id("a.memo")).unwrap_or_default()));
        assert!(stored_part.is_some_and(|bytes| String::from_utf8_lossy(&bytes).contains("Stored")));
        // A session that did not read it writes nothing; a new session that read it writes.
        held.begin("doc-1", "a.memo", session("2"), Read::Unread, None);
        let warning = keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("2")), &list, None);
        assert!(warning.is_some_and(|why| why.contains("left as they are")));
        held.begin("doc-1", "a.memo", session("3"), Read::At(stored), None);
        assert_eq!(keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("3")), &list, None), None);
        // Pending data is the session's, apart from the file, until it is kept.
        held.mark_pending("doc-1", "a.memo", &session("3"));
        assert!(held.pending("doc-1"));
        assert_eq!(keep_listed(&store, &root, None, &held, kit(), "a.memo", ("doc-1", &session("3")), &list, None), None);
        assert!(!held.pending("doc-1"), "kept: nothing pending");
        held.forget("doc-1");
        assert!(held.recorded("doc-1", "a.memo", &session("3")).is_none());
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
        let save = Save {
            write: Write { meta: &meta, snapshot: b"editor", version: "Ag==", blobs: None, comments: Some(&bytes) },
            checkpoint: None,
            expected: None,
        };
        ok(store.write_entry(Access::Writer, &file_id, save));
        assert_eq!(entry(&store, "a.memo").file.map(|file| file.sha256), Some(hex::encode(Sha256::digest(b"text"))));
        ok(std::fs::write(root.join("a.memo"), saved));
        ok(write(&store, Access::Writer, kit(), "a.memo", &same, "\"14-1\"", None, now(&store, "a.memo")));
        let written = entry(&store, "a.memo");
        assert_eq!(written.file.map(|file| file.sha256), Some(sha256));
        assert_eq!((written.snapshot.as_slice(), written.meta["fileStamp"].as_str()), (b"editor".as_slice(), Some("s1")));
        assert_eq!(written.comments, Some(bytes));
    }
}
