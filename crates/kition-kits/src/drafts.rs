// Copied from kition-sdk crates/kition-kits/src/drafts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Headless drafts (KHP A12 to A15 without an open editor): when `kition-kits-mcp` runs
//! with no Kition, an agent's `draft: true` edits go to a draft the headless kit holds, and the
//! person reviews it later through the server's `drafts` command (`list`, `compare`, `merge`,
//! `discard`), never through a tool.
//!
//! A draft of `<path>` is a part of the file's document data: `.kition/data/<fileId>/drafts/`,
//! `fileId` the id the workspace's index gives the file (`kition_document_store`; the first draft
//! of a file gives it one). Any process keeps drafts, Kition Desktop's store writer or not: each
//! change of a draft's folder holds the document's drafts lock (`<fileId>.drafts.lock`) for the few
//! milliseconds its files take. A draft is in one of two modes:
//!
//! - `kdmState`, when the kit's headless executable opens KDM states (`model.open`): the draft is
//!   a fork of the file's KDM state. `base.kdm` is the file's KDM state when the draft forked,
//!   `draft.kdm` and `blobs.bin` the draft's KDM state after its last edit and the media it
//!   references (`model.export`'s encoding). Its comparison has the object-level difference.
//! - `file`, when the kit's KDM state does not fork (a kit that cannot open KDM states yet, or one
//!   whose `model.export` or `model.open` fails): the draft is a copy of the file,
//!   `draft.<ext>`, beside `base.<ext>`, the file when the draft forked. Its comparison has both
//!   sides rendered and summarized, with the same object difference when the kit declares an
//!   object model and can export the two opened states. Comments its format has no place for (a
//!   `home` part) are kept beside the copy in `comments.json` (`kition-comments/1`; no file: none)
//!   each time the draft is stored, and brought back in when a kit opens the copy again.
//!
//! `draft.json` is `{ "version": 1, "path", "kit", "mode": "kdmState" | "file", "kdmStateError"?,
//! "dataRead": "read" | "none" | "unknown", "dataGeneration"?, "listsComments", "state": "open" |
//! "ready", "baseSha256", "created", "updated" }` (times in Unix milliseconds); `baseSha256` is the
//! file's SHA-256 when the draft forked, `kdmStateError`, in `file` mode, the kit's error that kept
//! the draft from being a KDM state. `dataRead` says what the fork read of the file's document data:
//! `read` (it read and brought it in, at the store's commit generation `dataGeneration`), `none`
//! (it confirmed nothing was stored), or `unknown` (what is stored did not read, the kit could not
//! bring it in, or the draft is a copy of the file, which never reads it). `listsComments` is
//! whether the kit listed the draft's comments when it forked.
//!
//! A file's KDM state is built afresh each time a kit opens the file, so a draft can only be
//! merged onto the state it forked from: merging writes the draft as the file when the file is
//! unchanged since the fork (A14), as nothing else changed. When the file changed since, the merge is refused as `stale` unless the person asks
//! to overwrite the file's newer edits. The same holds for the file's document data: a `kdmState`
//! draft carries the comments part it forked with, and merging keeps the draft's comments as a save
//! does, over the generation the fork read. When another writer committed the file's comments
//! since (a commenter in an editor), the merge is `stale` too: the draft's older comments would
//! replace the newer ones, and bringing the newer part into the draft would let it win over the
//! draft's own comments. When the comments could not be kept (or the fork never read them, so they
//! are left as they are), the file is merged and the draft is kept, as it may hold the only copy of
//! its comments; the answer says so (`draftKept`, `warnings`). A draft whose fork did not read the
//! stored data never writes comments over it, with or without overwrite.
//!
//! The comparison and the list say what changed since the fork, the file and the data apart
//! (`changed: ["file", "data"]`, `stale` when either did), and the versions they were made against
//! (`versions: { file, data }`: the file's SHA-256, and the data's version, `none` for nothing
//! stored, `null` when its manifest does not read; read from the manifest alone, as a list polls it).
//! A merge that is `stale` says the same in its refusal; one with overwrite names the versions the
//! person reviewed and is refused as `stale` again when either moved since. Comments committed while
//! the merge runs are looked for once more just before the file is written. The kit has the last word on
//! the file: each KDM state of a draft opens with a handle on the file as it is then (`model.open`
//! `file`), so a kit that does not write over what another program made refuses an agent's edits in the
//! draft as in the file, and the merge of a draft made before it could. A merge answers the
//! versions it left (`versions`: the merged file's SHA-256, and the data's version after it, its own
//! commit or what it found), so a comparison of a draft it kept whose versions are those shows only
//! the merge's own changes. A merge refuses while the file's headless document holds work not kept yet
//! (`unsaved`), replaces the file only when it is still the one the staleness check read, and
//! removes the draft only when it is still the draft it merged; a removal that fails keeps the
//! draft and says so. What it checks and what it writes is one reading of the draft, made as it starts.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use kition_document_store::{DocumentStore, FileLock, Generation};

use crate::document_data::{Incarnation, Keeping, Read, Unkept};
use kition_kdm::tool_ids::ToolIds;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::manager::{Caller, KitDefinition, KitError, KitManager};
use crate::tools::{ErrorCode, KitToolError};

const META: &str = "draft.json";
const BASE: &str = "base.kdm";
const DRAFT: &str = "draft.kdm";
const BLOBS: &str = "blobs.bin";
const COMMENTS: &str = "comments.json";
const PREVIEW_SIZE: u32 = 1024;
/// Objects across the four receipt lists; nested fields and texts have the same entry limit.
pub const DIFF_ENTRIES: usize = crate::tools::receipts::DEFAULT_CAP;
/// A final ceiling per entry, including ids, field paths and object keys (never shorten ids).
const DIFF_ENTRY_BYTES: usize = 65_536;

/// A draft's state (A12): the agent is working on it, or asks for review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftState {
    Open,
    Ready,
}

impl DraftState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Ready => "ready",
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)).unwrap_or_default()
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn io(path: &str, error: &std::io::Error) -> KitToolError {
    KitToolError::new(ErrorCode::Failed, format!("the draft of `{path}` could not be stored: {}", error.kind()))
}

fn decode(value: &Value, what: &str) -> Result<Vec<u8>, KitToolError> {
    let text = value.as_str().ok_or_else(|| KitToolError::new(ErrorCode::Failed, format!("the kit sent no {what}")))?;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|error| KitToolError::new(ErrorCode::Failed, format!("the kit sent unreadable {what}: {error}")))
}

fn encode(bytes: &[u8]) -> Value {
    Value::String(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// The drafts folder of the workspace file `path` in `workspace`'s document data, giving the file
/// its id when it has none.
pub fn folder(workspace: &Path, path: &str) -> std::io::Result<PathBuf> {
    kition_document_store::move_older_store(workspace);
    let store = DocumentStore::new(workspace);
    store.drafts_dir(&store.assign_file_id(path)?)
}

/// Where the draft of one file is: its file's id and its drafts folder.
struct Folder {
    file_id: String,
    dir: PathBuf,
}

fn store(kits: &KitManager) -> Result<&DocumentStore, KitToolError> {
    kits.document_store().ok_or_else(|| KitToolError::new(ErrorCode::Failed, "drafts need a workspace folder"))
}

fn unreadable(path: &str, error: &std::io::Error) -> KitToolError {
    KitToolError::new(ErrorCode::Failed, format!("the document data of `{path}` does not read: {error}"))
}

/// The drafts folder of `path`, when the file has an id (it has none before its first draft).
fn existing(kits: &KitManager, path: &str) -> Result<Option<Folder>, KitToolError> {
    let store = store(kits)?;
    let Some(file_id) = store.file_id(path).map_err(|error| unreadable(path, &error))? else {
        return Ok(None);
    };
    let dir = store.drafts_dir(&file_id).map_err(|error| unreadable(path, &error))?;
    Ok(Some(Folder { file_id, dir }))
}

/// The drafts folder of `path`, giving the file its id when it has none.
fn assigned(kits: &KitManager, path: &str) -> Result<Folder, KitToolError> {
    let store = store(kits)?;
    let file_id = store.assign_file_id(path).map_err(|error| unreadable(path, &error))?;
    let dir = store.drafts_dir(&file_id).map_err(|error| unreadable(path, &error))?;
    Ok(Folder { file_id, dir })
}

/// Holds the drafts lock of `folder`'s document while its files change.
fn lock(kits: &KitManager, path: &str, folder: &Folder) -> Result<FileLock, KitToolError> {
    store(kits)?.lock_drafts(&folder.file_id).map_err(|error| io(path, &error))
}

/// The workspace path of a `file` draft's copy (`side` is `draft` or `base`).
fn copy_path(kits: &KitManager, path: &str, folder: &Folder, side: &str) -> Result<String, KitToolError> {
    let workspace = kits.workspace_dir().ok_or_else(|| KitToolError::new(ErrorCode::Failed, "drafts need a workspace folder"))?;
    let relative =
        folder.dir.strip_prefix(workspace).map_err(|_| KitToolError::new(ErrorCode::Failed, "the drafts folder is outside the workspace"))?;
    let parts: Vec<String> = relative.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
    Ok(format!("{}/{}", parts.join("/"), copy_name(path, side)))
}

/// The file name of a `file` draft's copy of `path`.
fn copy_name(path: &str, side: &str) -> String {
    let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
    format!("{side}.{extension}")
}

/// The bytes of a file a drafts folder holds. Kition makes no link there, so one is somebody else's and
/// may lead out of the workspace: it is not read.
fn read_part(file: &Path) -> std::io::Result<Vec<u8>> {
    kition_resources::read_regular(file)
}

fn read_meta(dir: &Path) -> Option<Value> {
    serde_json::from_slice(&read_part(&dir.join(META)).ok()?).ok()
}

/// [`read_meta`] where a draft is made when there is none (`None`): one whose `draft.json` is there and
/// does not read is an error, never none, or the new draft would replace its content.
fn meta_if_any(path: &str, dir: &Path) -> Result<Option<Value>, KitToolError> {
    let unread = |why: String| {
        KitToolError::new(
            ErrorCode::Failed,
            format!("the draft of `{path}` does not read, so it is left as it is and no other is made: {why}. The person can discard it."),
        )
    };
    match read_part(&dir.join(META)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| unread(error.to_string())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unread(error.to_string())),
    }
}

// Shutdown and idle reclaim can flush an already reviewed draft. Keep the previous
// file readable if the process exits in the middle of that write, and to who is reading it:
// Windows refuses `NamedTempFile::persist` over a file that is open, `std::fs::rename` does it.
fn replace_part(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged.write_all(bytes)?;
    let staged = staged.into_temp_path().keep().map_err(|error| error.error)?;
    std::fs::rename(&staged, dir.join(name)).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })
}

fn write_meta(dir: &Path, path: &str, meta: &Value) -> Result<(), KitToolError> {
    let text = serde_json::to_string_pretty(meta).unwrap_or_default();
    replace_part(dir, META, text.as_bytes()).map_err(|error| io(path, &error))
}

fn is_file_mode(meta: &Value) -> bool {
    meta["mode"] == "file"
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn draft_required(path: &str) -> KitToolError {
    KitToolError::new(ErrorCode::DraftRequired, format!("`{path}` has no draft yet: edit it with `draft: true` first."))
}

/// The draft document a headless kit holds for one path.
pub(crate) struct HeldDraft {
    pub(crate) id: String,
    /// The document as the kit held it when it was opened from the draft's folder. A kit that
    /// stopped since (reclaimed as idle, or ended) opens a copy again without the comments kept
    /// beside it, so a document held otherwise is not the draft any more.
    incarnation: Option<Incarnation>,
    /// The version of the content it was opened from or last stored ([`content_version`]).
    version: Option<String>,
    /// The kit holds comments of a copy that are not stored beside it yet ([`persist`]).
    unkept: bool,
}

/// The version of the draft's content, as the tools answer it (KHP A12): a hash of what an edit
/// stores, the state or the copy, and the comments beside a copy, in this draft ([`of_draft`]).
/// `None`: they do not read.
fn content_version(kits: &KitManager, path: &str, folder: &Folder, meta: &Value) -> Option<String> {
    Some(of_draft(meta, &version_of(&content_file(kits, path, folder, meta).ok()?, &folder.dir)?))
}

/// The version of the content `content` ([`version_of`]) in the draft of this `draft.json`: with when the draft
/// was made (to the millisecond), and the file and the comments it forked from. A draft of the same content
/// that was made at another time or from another file or comments is of another version, and a version put
/// together of two drafts, as `draft.json` was read before another took its place and the content after, is
/// neither's.
fn of_draft(meta: &Value, content: &str) -> String {
    sha256(json!([meta["created"], meta["baseSha256"], meta["dataRead"], meta["dataGeneration"], content]).to_string().as_bytes())
}

/// The file that holds the draft's content: its state, or its copy of the file.
fn content_file(kits: &KitManager, path: &str, folder: &Folder, meta: &Value) -> Result<PathBuf, KitToolError> {
    Ok(if is_file_mode(meta) { kits.resolve_own(&copy_path(kits, path, folder, "draft")?)? } else { folder.dir.join(DRAFT) })
}

/// The content of a draft as it was stored at one moment. A merge checks this one, writes this one, and
/// removes the draft only while it is still this one, whatever another process stores meanwhile.
struct Reading {
    /// The state, or the copy of the file.
    content: Vec<u8>,
    /// The media that a state refers to.
    blobs: Option<Vec<u8>>,
    /// [`content_version`].
    version: String,
    /// [`revision`].
    revision: String,
}

/// Reads `draft.json` and the content of the draft of `path` together, under its lock; no content: a part of
/// it does not read. A lock that stays taken refuses it: an edit may be between two of its parts. Where the
/// system gives no lock (a folder that is only read), they are read all the same. Refused when `path` is
/// another file by then, which has a draft of its own.
fn read_draft(kits: &KitManager, path: &str, folder: &Folder) -> Result<(Value, Option<Reading>), DraftError> {
    let _lock = match store(kits)?.lock_drafts(&folder.file_id) {
        Err(error) if error.to_string().contains(kition_document_store::STORE_BUSY) => return Err(io(path, &error).into()),
        lock => lock.ok(),
    };
    let (now, meta) = stored(kits, path)?;
    if now.file_id != folder.file_id {
        return Err(changed_since_compared(path));
    }
    let read = || {
        let content = read_part(&content_file(kits, path, folder, &meta).ok()?).ok()?;
        // A state has its media beside it from the start, none too: without them it is not the draft.
        let blobs = if is_file_mode(&meta) { None } else { Some(read_part(&folder.dir.join(BLOBS)).ok()?) };
        let version = of_draft(&meta, &version_of_bytes(&content, &folder.dir)?);
        let revision = revision_of(folder, &version)?;
        Some(Reading { content, blobs, version, revision })
    };
    let reading = read();
    Ok((meta, reading))
}

/// What names the stored state or copy `content` in the drafts folder `dir`, whichever draft it is of
/// ([`content_version`]).
fn version_of(content: &Path, dir: &Path) -> Option<String> {
    version_of_bytes(&read_part(content).ok()?, dir)
}

/// [`version_of`] the state or copy that was read as `bytes`.
fn version_of_bytes(bytes: &[u8], dir: &Path) -> Option<String> {
    let mut digest = Sha256::new();
    for part in without_state_version(bytes) {
        digest.update(part);
    }
    match read_part(&dir.join(COMMENTS)) {
        Ok(comments) => digest.update(&comments),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    Some(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// A KDM snapshot without the version its header names (`"version":{…},`, data model 7.4), which
/// also counts changes that were taken back: what is left moves with the content alone. Other bytes
/// are left whole.
fn without_state_version(bytes: &[u8]) -> [&[u8]; 2] {
    const VERSION: &[u8] = br#","version":{"#;
    let header = bytes.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let found = header
        .starts_with(br#"{"kdm":"#)
        .then(|| header.windows(VERSION.len()).position(|window| window == VERSION))
        .flatten()
        .and_then(|start| header[start..].iter().position(|byte| *byte == b'}').map(|end| (start, start + end + 1)));
    match found {
        Some((start, end)) => [&bytes[..start], &bytes[end..]],
        None => [bytes, &[]],
    }
}

/// A draft's state and the version of its content, `{ state, version }` (KHP A12): what every tool
/// that works on a draft answers under `draft`, and `<prefix>_draft_ready` and
/// `<prefix>_draft_reopen` beside the `path`.
fn state_and_version(meta: &Value, version: &str) -> Value {
    json!({ "state": meta["state"], "version": version })
}

fn unread_content(path: &str) -> KitToolError {
    KitToolError::new(ErrorCode::Failed, format!("the stored draft of `{path}` does not read"))
}

/// `{ state, version }` of the draft of `path` as the document `id` holds it ([`document`]).
/// Nothing is changed.
pub(crate) async fn held_state(kits: &KitManager, path: &str, id: &str) -> Result<Value, KitToolError> {
    let held = kits.inner.draft_documents.lock().await.get(path).filter(|held| held.id == id).and_then(|held| held.version.clone());
    let (_, meta) = found(kits, path)?;
    Ok(state_and_version(&meta, &held.ok_or_else(|| unread_content(path))?))
}

/// `{ state, version }` of the stored draft of `path`. Nothing is changed.
pub(crate) fn stored_state(kits: &KitManager, path: &str) -> Result<Value, KitToolError> {
    let (folder, meta) = found(kits, path)?;
    let version = content_version(kits, path, &folder, &meta).ok_or_else(|| unread_content(path))?;
    Ok(state_and_version(&meta, &version))
}

/// The drafts folder and `draft.json` of the draft of `path`; `draft-required` without one.
fn found(kits: &KitManager, path: &str) -> Result<(Folder, Value), KitToolError> {
    let folder = existing(kits, path)?.ok_or_else(|| draft_required(path))?;
    let meta = read_meta(&folder.dir).ok_or_else(|| draft_required(path))?;
    Ok((folder, meta))
}

/// Whether the kit still holds the draft document it opened for `path`, and the stored parts are
/// the ones it read or stored last: another process stored neither.
async fn is_current(kits: &KitManager, path: &str, folder: &Folder, meta: &Value, id: &str) -> bool {
    let opened = kits.current_incarnation(id).await;
    let stored = content_version(kits, path, folder, meta);
    let held = kits.inner.draft_documents.lock().await;
    held.get(path).is_some_and(|held| held.id == id && opened.is_some() && held.incarnation == opened && stored.is_some() && held.version == stored)
}

/// The draft document the headless kit holds for `path`, opening it from its folder when the
/// kit does not hold it yet, or holds one another process stored a newer draft over. With `create`, a
/// file without a draft forks one; without, it is `draft-required`.
pub(crate) async fn document(kits: &KitManager, kit: &'static KitDefinition, path: &str, create: bool) -> Result<String, KitToolError> {
    let folder = existing(kits, path)?;
    let meta = match &folder {
        Some(folder) => meta_if_any(path, &folder.dir)?,
        None => None,
    };
    let held = kits.inner.draft_documents.lock().await.get(path).map(|held| (held.id.clone(), held.unkept));
    if let Some((id, unkept)) = held {
        if let (Some(folder), Some(meta)) = (&folder, &meta)
            && is_current(kits, path, folder, meta, &id).await
            && kits.document(Caller::Agent, kit.id, &id).await.is_ok()
        {
            if unkept {
                // Tried again before each call: kept now, a call that fails can be taken back whole.
                let _ = flush(kits, kit, path, &id).await;
            }
            return Ok(id);
        }
        // A draft merged or discarded by another process (the person's `drafts` command) leaves
        // the document held here and no folder; one another process stored since, or whose kit
        // stopped, leaves an older document here: neither is the draft any more.
        kits.inner.draft_documents.lock().await.remove(path);
        if kits.current_incarnation(&id).await.is_some() {
            let _ = kits.close(kit.id, &id, true).await;
        } else {
            kits.forget_document(&id);
        }
    }
    // What is stored now is what the document is opened from: read before it, so that a draft
    // another process stores meanwhile is seen as newer.
    let mut version = folder.as_ref().zip(meta.as_ref()).and_then(|(folder, meta)| content_version(kits, path, folder, meta));
    let id = match (meta, folder) {
        (Some(meta), Some(folder)) if is_file_mode(&meta) => {
            // Read before the copy opens: comments that do not read are never opened without, as
            // the next edit would write over them.
            let part = stored_comments(path, &folder)?;
            let id = kits.open_own(Caller::Agent, &copy_path(kits, path, &folder, "draft")?).await?.document_id;
            if let Some(part) = part
                && let Err(error) =
                    kits.headless_request(Caller::User, kit, "model.reconcileComments", json!({ "documentId": id, "part": part })).await
            {
                let _ = kits.close(kit.id, &id, true).await;
                return Err(KitToolError::new(
                    ErrorCode::Failed,
                    format!("the comments kept with the draft of `{path}` could not be brought in, so it is left as it is: {error}"),
                ));
            }
            id
        }
        (Some(_), Some(folder)) => {
            let snapshot = read_part(&folder.dir.join(DRAFT)).map_err(|error| io(path, &error))?;
            let blobs = read_part(&folder.dir.join(BLOBS)).ok();
            open_kdm_state(kits, kit, path, &snapshot, blobs.as_deref(), Over::Nothing).await?
        }
        _ if create => {
            let folder = assigned(kits, path)?;
            let forked = fork(kits, kit, path, &folder).await;
            match forked {
                Ok(Forked::Made(id, made)) => {
                    version = made;
                    id
                }
                // Another process made the draft meanwhile: it is the draft.
                Ok(Forked::Exists) => return Box::pin(document(kits, kit, path, create)).await,
                Err(error) => {
                    // What this fork left, not a draft another process made since.
                    let _ = store(kits)?.remove_drafts_when(&folder.file_id, |dir| !dir.join(META).exists());
                    return Err(error);
                }
            }
        }
        _ => return Err(draft_required(path)),
    };
    let incarnation = kits.current_incarnation(&id).await;
    kits.inner.draft_documents.lock().await.insert(path.to_owned(), HeldDraft { id: id.clone(), incarnation, version, unkept: false });
    Ok(id)
}

/// The comments part kept beside a `file` draft's copy (`None`: it has none); an error when it does
/// not read.
fn stored_comments(path: &str, folder: &Folder) -> Result<Option<Value>, KitToolError> {
    let bytes = match read_part(&folder.dir.join(COMMENTS)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io(path, &error)),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        KitToolError::new(ErrorCode::Failed, format!("the comments kept with the draft of `{path}` do not read, so it is left as it is: {error}"))
    })
}

/// Keeps the comments of a `file` draft's document `id` beside its copy, when its format has no
/// place for them: the next kit that opens the copy has them again. The caller holds the drafts lock.
async fn keep_copy_comments(kits: &KitManager, kit: &'static KitDefinition, path: &str, folder: &Folder, id: &str) -> Result<(), KitToolError> {
    let part = match kits.listed_comments(kit, id, &copy_path(kits, path, folder, "draft")?).await? {
        Unkept::Nothing => return Ok(()),
        Unkept::Part(part) => part,
        Unkept::Unlisted(why) => return Err(KitToolError::new(ErrorCode::Failed, format!("the draft's comments were not kept: {why}"))),
    };
    if part["threads"].as_array().is_none_or(Vec::is_empty) {
        return match std::fs::remove_file(folder.dir.join(COMMENTS)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(io(path, &error)),
            _ => Ok(()),
        };
    }
    replace_part(&folder.dir, COMMENTS, part.to_string().as_bytes()).map_err(|error| io(path, &error))
}

/// What a KDM state of a draft is opened for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Over {
    /// To be written over its file, or made from it: the file has to be there.
    File,
    /// To be read or edited, which goes on while its file is gone.
    Nothing,
}

/// Opens a KDM state of the draft of `path` as a document of its own. The kit is given the file as it
/// is now, so that what it refuses in the file it refuses here.
async fn open_kdm_state(
    kits: &KitManager,
    kit: &'static KitDefinition,
    path: &str,
    snapshot: &[u8],
    blobs: Option<&[u8]>,
    over: Over,
) -> Result<String, KitError> {
    let mut params = json!({ "name": file_name(path), "snapshot": encode(snapshot) });
    if let Some(blobs) = blobs.filter(|blobs| !blobs.is_empty()) {
        params["blobs"] = encode(blobs);
    }
    let opened = kits.open_draft_state(Caller::Agent, kit, path, over == Over::File, params).await?;
    opened["documentId"].as_str().map(str::to_owned).ok_or_else(|| KitError::Unavailable("the kit opened no draft".into()))
}

/// What [`fork`] did.
enum Forked {
    /// Made the draft, open as this document; the version of the content it wrote ([`content_version`]).
    Made(String, Option<String>),
    /// Nothing: the file has a draft, which another process made since it was looked for.
    Exists,
}

/// Forks a draft from the file as it is now: a KDM state fork when the kit opens KDM states, else a
/// copy of the file. A kit that opens them and refuses this one refuses the draft: a copy would not
/// say so before the person has work in it. The drafts lock is held from the check that there is no draft yet to its
/// `draft.json`, so of two processes one makes the draft and the other finds it.
async fn fork(kits: &KitManager, kit: &'static KitDefinition, path: &str, folder: &Folder) -> Result<Forked, KitToolError> {
    let bytes = kition_resources::read_regular(&kits.resolve(path)?).map_err(|error| io(path, &error))?;
    // The draft's base is the file. A document with unsaved edits was not read again when its file
    // changed: a draft of it would say it was made of the newer file, and its merge would replace that
    // file with the older content. The kit is told to look, and says whether the file is another one:
    // asked as the host, on the connection the notice went over, so it is answered after the notice.
    let opened = kits.open(Caller::Agent, path).await?;
    if opened.encrypted {
        return Err(KitToolError::new(
            ErrorCode::Unsupported,
            format!(
                "`{path}` opens with a password, and its draft would be kept beside it where anybody could read it: edit the file itself, without `draft`"
            ),
        ));
    }
    if opened.dirty {
        kits.changed_on_disk(path).await;
        if kits.open(Caller::User, path).await?.conflict {
            return Err(KitToolError::new(
                ErrorCode::Conflict,
                format!(
                    "`{path}` changed on disk and its open document has edits that are not saved: reload it, or save it elsewhere, before a draft of it is made"
                ),
            ));
        }
    }
    let kdm_state = match fork_kdm_state(kits, kit, path).await? {
        Ok(fork) => {
            let lists_comments = kits.lists_comments(kit, &fork.id).await;
            Ok((fork, lists_comments))
        }
        Err(why) => Err(why),
    };
    let made: Result<Option<(String, Option<String>)>, KitToolError> = async {
        let _lock = lock(kits, path, folder)?;
        if meta_if_any(path, &folder.dir)?.is_some() {
            return Ok(None);
        }
        // The state forked is the open document's: only while the file is still the one it was read from
        // is that the draft's base.
        if kition_resources::read_regular(&kits.resolve(path)?).map_err(|error| io(path, &error))? != bytes {
            return Err(KitToolError::new(ErrorCode::Conflict, format!("`{path}` changed while its draft was made: make it again")));
        }
        std::fs::create_dir_all(&folder.dir).map_err(|error| io(path, &error))?;
        let (mode, id, kdm_state_error, data_read, lists_comments) = match &kdm_state {
            Ok((fork, lists_comments)) => {
                for (name, content) in [(BASE, &fork.base), (DRAFT, &fork.base), (BLOBS, &fork.blobs)] {
                    replace_part(&folder.dir, name, content).map_err(|error| io(path, &error))?;
                }
                ("kdmState", fork.id.clone(), None, fork.read, *lists_comments)
            }
            Err(why) => {
                tracing::warn!(kit = kit.id, %path, error = %why, "the draft is a copy of the file: the kit has no KDM drafts");
                for side in ["base", "draft"] {
                    std::fs::write(kits.resolve_own(&copy_path(kits, path, folder, side)?)?, &bytes).map_err(|error| io(path, &error))?;
                }
                let view = kits.open_own(Caller::Agent, &copy_path(kits, path, folder, "draft")?).await?;
                let lists_comments = kits.lists_comments(kit, &view.document_id).await;
                // A copy of the file never reads the file's document data.
                ("file", view.document_id, Some(why.clone()), None, lists_comments)
            }
        };
        let time = now();
        let mut meta = json!({
            "version": 1,
            "path": path,
            "kit": kit.id,
            "mode": mode,
            "state": DraftState::Open.as_str(),
            "baseSha256": sha256(&bytes),
            "created": time,
            "updated": time,
        });
        if let Some(reason) = kdm_state_error {
            meta["kdmStateError"] = Value::String(reason);
        }
        meta["dataRead"] = json!(match data_read {
            Some(Read::At(generation)) if generation.is_none() => "none",
            Some(Read::At(_)) => "read",
            _ => "unknown",
        });
        if let Some(Read::At(generation)) = data_read.filter(|read| !matches!(read, Read::At(generation) if generation.is_none())) {
            meta["dataGeneration"] = Value::String(generation.to_string());
        }
        meta["listsComments"] = json!(lists_comments);
        write_meta(&folder.dir, path, &meta)?;
        Ok(Some((id, content_version(kits, path, folder, &meta))))
    }
    .await;
    if !matches!(made, Ok(Some(_)))
        && let Ok((fork, _)) = &kdm_state
    {
        let _ = kits.close(kit.id, &fork.id, true).await;
    }
    Ok(match made? {
        Some((id, version)) => {
            changed(kits, path);
            Forked::Made(id, version)
        }
        None => Forked::Exists,
    })
}

/// Tells every editor window on the bridge that the draft of `path` changed (it was forked,
/// edited, made ready or taken back, merged or discarded): `kit/draftsChanged {path}`, so an open
/// editor's draft banner follows at once.
fn changed(kits: &KitManager, path: &str) {
    kits.bridge().broadcast("kit/draftsChanged", json!({ "path": path }));
}

/// A fork of a file's KDM state, open as the document `id` and not stored yet.
struct KdmFork {
    id: String,
    base: Vec<u8>,
    blobs: Vec<u8>,
    /// What the opening read of the file's document data (`None`: no record of it).
    read: Option<Read>,
}

/// The file's KDM state now, opened as a document of its own; the inner error is why the kit has none
/// (it serves no `model.export` or no `model.open`), any other is its refusal of this file.
async fn fork_kdm_state(kits: &KitManager, kit: &'static KitDefinition, path: &str) -> Result<Result<KdmFork, String>, KitToolError> {
    let view = kits.open(Caller::Agent, path).await?;
    let read = kits.data_read(kit, &view.document_id, path).await;
    let exported = match kits.model(Caller::Agent, kit.id, &view.document_id, "model.export", serde_json::Map::new()).await {
        Err(error) if error.is_missing_method() => return Ok(Err(KitToolError::from(error).message)),
        exported => exported?,
    };
    let base = decode(&exported["changes"], "KDM state")?;
    let blobs = match exported.get("blobs") {
        Some(blobs) if blobs.is_string() => decode(blobs, "blobs")?,
        _ => Vec::new(),
    };
    Ok(match open_kdm_state(kits, kit, path, &base, Some(&blobs), Over::File).await {
        Ok(id) => Ok(KdmFork { id, base, blobs, read }),
        Err(error) if error.is_missing_method() => Err(KitToolError::from(error).message),
        Err(error) => return Err(error.into()),
    })
}

/// Drops what the headless draft `id` of `path` holds beyond what was last stored (a failed
/// `<prefix>_run`, KHP A53) and opens it again from its folder; answers the draft document's id.
/// Refused while the kit holds comments an earlier edit could not store, which only it has.
pub(crate) async fn reload(kits: &KitManager, kit: &'static KitDefinition, path: &str, id: &str) -> Result<String, KitToolError> {
    if kits.inner.draft_documents.lock().await.get(path).is_some_and(|held| held.id == id && held.unkept) {
        return Err(KitToolError::new(ErrorCode::Failed, "comments of an earlier edit are only held by the open kit, and would be lost"));
    }
    kits.close(kit.id, id, true).await?;
    kits.inner.draft_documents.lock().await.remove(path);
    document(kits, kit, path, false).await
}

/// Stores the draft after an edit, and makes it `open` again (A12). A copy's comments that could not
/// be kept do not fail the edit, which is stored: the kit still holds them, and is not stopped as
/// idle until [`flush`] keeps them; the answer is the warning that says so.
pub(crate) async fn persist(kits: &KitManager, kit: &'static KitDefinition, path: &str, id: &str) -> Result<Option<String>, KitToolError> {
    let comments = match store_draft(kits, kit, path, id, true).await? {
        Stored::Kept(comments) => comments,
        Stored::Protected => {
            // The draft goes back to what is stored of it, which has no password.
            let _ = reload(kits, kit, path, id).await;
            return Err(protected(path));
        }
        Stored::Newer => {
            return Err(KitToolError::new(
                ErrorCode::Conflict,
                format!(
                    "the draft of `{path}` was changed by another session, or its kit stopped, since this call read it: nothing of this call was stored. Read the draft again, then make the edit again."
                ),
            ));
        }
    };
    changed(kits, path);
    Ok(comments.err().map(|error| {
        tracing::warn!(kit = kit.id, %path, error = %error.message, "the comments of the draft's copy are held by the kit only");
        format!("the comments of your draft of {path} are not stored yet, only held by the open kit: {}", error.message)
    }))
}

/// Saves bytes for idle reclaim/shutdown without changing a ready draft back to open. A draft another
/// process stored since is newer than what is held here, which every edit already stored: left as it
/// is.
pub(crate) async fn flush(kits: &KitManager, kit: &'static KitDefinition, path: &str, id: &str) -> Result<(), KitToolError> {
    match store_draft(kits, kit, path, id, false).await? {
        Stored::Kept(comments) => comments,
        Stored::Newer => Ok(()),
        Stored::Protected => Err(protected(path)),
    }
}

/// What [`store_draft`] did.
enum Stored {
    /// Stored; whether a copy's comments were kept beside it.
    Kept(Result<(), KitToolError>),
    /// Nothing: the stored draft is not the one the document `id` was opened from or last stored.
    Newer,
    /// Nothing: a command gave the draft a password, and what is stored of it anybody can read.
    Protected,
}

fn protected(path: &str) -> KitToolError {
    KitToolError::new(
        ErrorCode::Unsupported,
        format!(
            "the draft of `{path}` takes no password, as it is kept where anybody could read it: nothing of this call was stored. Set the password in the file itself, without `draft`."
        ),
    )
}

/// Stores the draft's state, or its copy of the file and the comments beside it, over the draft the
/// document `id` was opened from or last stored, and only over that one. `edited`: an edit is stored,
/// which makes the draft `open` in the same step, so no reader finds the new content `ready`.
async fn store_draft(kits: &KitManager, kit: &'static KitDefinition, path: &str, id: &str, edited: bool) -> Result<Stored, KitToolError> {
    let (folder, meta) = found(kits, path)?;
    let file_mode = is_file_mode(&meta);
    let document = kits.document(Caller::Agent, kit.id, id).await?;
    if document.encrypted {
        return Ok(Stored::Protected);
    }
    let exported = if file_mode { None } else { Some(kits.model(Caller::Agent, kit.id, id, "model.export", serde_json::Map::new()).await?) };
    // Held from the comparison to the last part written: no other process stores between them.
    let _lock = lock(kits, path, &folder)?;
    if !is_current(kits, path, &folder, &meta, id).await {
        return Ok(Stored::Newer);
    }
    if edited {
        write_state(&folder.dir, path, DraftState::Open)?;
    }
    let comments = if let Some(exported) = exported {
        let draft = decode(&exported["changes"], "KDM state")?;
        let blobs = match exported.get("blobs").filter(|blobs| blobs.is_string()) {
            Some(blobs) => Some(decode(blobs, "blobs")?),
            None => None,
        };
        if let Some(blobs) = blobs {
            replace_part(&folder.dir, BLOBS, &blobs).map_err(|error| io(path, &error))?;
        }
        replace_part(&folder.dir, DRAFT, &draft).map_err(|error| io(path, &error))?;
        Ok(())
    } else {
        // A copy with nothing to save is left as it is: writing it again could change its bytes, and
        // with them the draft's version, with no edit made.
        if document.dirty {
            kits.save(Caller::Agent, kit.id, id).await?;
        }
        keep_copy_comments(kits, kit, path, &folder, id).await
    };
    let version = content_version(kits, path, &folder, &meta);
    if let Some(held) = kits.inner.draft_documents.lock().await.get_mut(path).filter(|held| held.id == id) {
        held.version = version;
        held.unkept = comments.is_err();
    }
    Ok(Stored::Kept(comments))
}

/// Marks the draft of `path` `ready` (the agent asks for review) or `open` (takes it back), and
/// answers its state and version ([`state_and_version`]); its content, so its version, stays.
pub(crate) fn set_state(kits: &KitManager, path: &str, state: DraftState) -> Result<Value, KitToolError> {
    let folder = existing(kits, path)?.ok_or_else(|| draft_required(path))?;
    let answer = {
        let _lock = lock(kits, path, &folder)?;
        write_state(&folder.dir, path, state)?;
        stored_state(kits, path)?
    };
    changed(kits, path);
    Ok(answer)
}

/// Writes `state` to the `draft.json` in `dir`. The caller holds the drafts lock.
fn write_state(dir: &Path, path: &str, state: DraftState) -> Result<(), KitToolError> {
    let mut meta = read_meta(dir).ok_or_else(|| draft_required(path))?;
    meta["state"] = Value::String(state.as_str().to_owned());
    meta["updated"] = json!(now());
    write_meta(dir, path, &meta)
}

/// Whether `path` has a stored draft.
pub(crate) fn exists(kits: &KitManager, path: &str) -> bool {
    existing(kits, path).ok().flatten().is_some_and(|folder| folder.dir.join(META).is_file())
}

/// Whether the draft of `path` is known to be gone: another process merged or discarded it.
pub(crate) fn is_gone(kits: &KitManager, path: &str) -> bool {
    match existing(kits, path) {
        Ok(Some(folder)) => matches!(folder.dir.join(META).try_exists(), Ok(false)),
        Ok(None) => true,
        Err(_) => false,
    }
}

// The person's side: what `kition-kits-mcp drafts` runs. None of it is a tool (A14).

/// A refused `drafts` command: `code` is `not-found` (no draft), `stale` (the file or its
/// document data changed since the draft forked, or since the versions an overwrite names),
/// `unsaved` (the file's headless document holds work not kept yet), `invalid`, or a kit tool's
/// error code. `data`: what a `stale` refusal was made against (`changed`, `versions`).
#[derive(Clone, Debug)]
pub struct DraftError {
    pub code: &'static str,
    pub message: String,
    pub data: Option<Value>,
}

impl DraftError {
    fn new(code: &'static str, message: String) -> Self {
        Self { code, message, data: None }
    }

    /// `{ "error": { code, message, data? } }`, as the command prints it.
    pub fn to_json(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(data) = &self.data {
            error["data"] = data.clone();
        }
        json!({ "error": error })
    }
}

/// The versions a person reviewed a draft against (a comparison's `versions`), which a merge with
/// overwrite names: the file's SHA-256, and the document data's version (`none`: nothing stored;
/// `None`: it did not read).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    pub file: Option<String>,
    pub data: Option<String>,
}

impl Versions {
    /// `{ file, data }` as a comparison answers it and a merge names it.
    pub fn to_json(&self) -> Value {
        json!({ "file": self.file, "data": self.data })
    }

    /// The versions `value` names (`{ file, data }`); `None` when it is not that shape.
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let text = |key: &str| match object.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(text)) => Some(Some(text.clone())),
            Some(_) => None,
        };
        Some(Self { file: text("file")?, data: text("data")? })
    }
}

/// What the fork read of the file's document data (`draft.json` `dataRead`, `dataGeneration`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForkData {
    /// Read and brought in at this generation.
    Read(Generation),
    /// Nothing was stored.
    Nothing,
    /// Not read: it did not read, the kit could not bring it in, or the draft is a copy of the file.
    Unknown,
}

fn fork_data(meta: &Value) -> ForkData {
    match meta["dataRead"].as_str() {
        Some("read") => meta["dataGeneration"].as_str().and_then(|text| text.parse().ok()).map_or(ForkData::Unknown, ForkData::Read),
        Some("none") => ForkData::Nothing,
        _ => ForkData::Unknown,
    }
}

/// A data version as the comparison and the merge carry it: `none` for nothing stored.
fn data_version(generation: Generation) -> String {
    if generation.is_none() { "none".to_owned() } else { generation.to_string() }
}

/// What changed since a draft forked, and the versions that was decided against.
struct Staleness {
    file: bool,
    data: bool,
    versions: Versions,
    /// The data's generation now (`None`: it does not read).
    stored: Option<Generation>,
}

impl Staleness {
    fn stale(&self) -> bool {
        self.file || self.data
    }

    fn changed(&self) -> Value {
        json!([self.file.then_some("file"), self.data.then_some("data")].into_iter().flatten().collect::<Vec<_>>())
    }

    /// `changed` and `versions` added to `answer`, and `stale` set from both.
    fn describe(&self, answer: &mut Value) {
        answer["stale"] = json!(self.stale());
        answer["changed"] = self.changed();
        answer["versions"] = self.versions.to_json();
    }
}

/// The bytes of the file `path` of `workspace`; `None` when there is none, or the path or a link leads
/// out of the workspace.
fn file_in(workspace: &Path, path: &str) -> Option<Vec<u8>> {
    let real = std::fs::canonicalize(workspace.join(path)).ok()?;
    real.starts_with(std::fs::canonicalize(workspace).ok()?).then(|| kition_resources::read_regular(&real).ok())?
}

/// What changed since the draft of `path` (its `draft.json` `meta`) forked: the file (read from
/// `workspace`) and the document data stored for `file_id`.
fn staleness(store: &DocumentStore, workspace: &Path, path: &str, file_id: &str, meta: &Value) -> Staleness {
    let file = file_in(workspace, path).map(|bytes| sha256(&bytes));
    // The generation the manifest names, read without the state: a list polls this for every draft.
    let stored = store.named_generation(file_id).ok();
    let data = match fork_data(meta) {
        ForkData::Read(generation) => stored != Some(generation),
        ForkData::Nothing => stored != Some(Generation::NONE),
        // A fork that read nothing of it never writes over it: what is stored is not its concern.
        ForkData::Unknown => false,
    };
    Staleness { file: file.as_deref() != meta["baseSha256"].as_str(), data, versions: Versions { file, data: stored.map(data_version) }, stored }
}

impl From<KitToolError> for DraftError {
    fn from(error: KitToolError) -> Self {
        Self::new(error.code.as_str(), error.message)
    }
}

impl From<KitError> for DraftError {
    /// A kit without its program has a code of its own: the person can get the program, and try again.
    fn from(error: KitError) -> Self {
        let missing = matches!(error, KitError::NotInstalled { .. });
        let mut error = Self::from(KitToolError::from(error));
        if missing {
            error.code = "not_installed";
        }
        error
    }
}

/// The workspace's drafts, oldest first, each `draft.json` plus what changed since the draft forked
/// (`stale`, `changed`, `versions`, as [`compare`] answers them) and, as `version`, the version of
/// the draft's content the agent's tools answer (`null`: it does not read), not `draft.json`'s
/// format version. A draft's `path` is the one its
/// file is bound to now (the file renamed since the fork is found by its id), so the merge and
/// discard it names find it.
pub fn list(workspace: &Path) -> Vec<Value> {
    kition_document_store::move_older_store(workspace);
    let store = DocumentStore::new(workspace);
    let Ok(folders) = store.draft_folders() else {
        return Vec::new();
    };
    let bound: std::collections::HashMap<String, String> =
        store.read_index().map(|index| index.entries.into_iter().map(|(path, file_id)| (file_id, path)).collect()).unwrap_or_default();
    let mut drafts: Vec<Value> = folders
        .into_iter()
        .filter_map(|(file_id, dir)| read_meta(&dir).map(|meta| (file_id, dir, meta)))
        .map(|(file_id, dir, mut meta)| {
            if let Some(path) = bound.get(&file_id) {
                meta["path"] = Value::String(path.clone());
            }
            let path = meta["path"].as_str().unwrap_or_default().to_owned();
            let content = if is_file_mode(&meta) { dir.join(copy_name(&path, "draft")) } else { dir.join(DRAFT) };
            meta["version"] = json!(version_of(&content, &dir).map(|content| of_draft(&meta, &content)));
            staleness(&store, workspace, &path, &file_id, &meta).describe(&mut meta);
            meta
        })
        .collect();
    drafts.sort_by_key(|meta| meta["created"].as_u64().unwrap_or_default());
    drafts
}

fn stored(kits: &KitManager, path: &str) -> Result<(Folder, Value), DraftError> {
    let not_found = || DraftError::new("not-found", format!("`{path}` has no draft"));
    let folder = existing(kits, path)?.ok_or_else(not_found)?;
    let meta = meta_if_any(path, &folder.dir)?.ok_or_else(not_found)?;
    Ok((folder, meta))
}

fn kit_of(kits: &KitManager, path: &str) -> Result<&'static KitDefinition, KitToolError> {
    kits.kit_for_path(path).ok_or_else(|| KitToolError::invalid(format!("no kit opens `{path}`")))
}

/// [`staleness`] of the draft of `path`, through the kits' workspace and store.
fn stale_of(kits: &KitManager, path: &str, folder: &Folder, meta: &Value) -> Result<Staleness, KitToolError> {
    let workspace = kits.workspace_dir().ok_or_else(|| KitToolError::new(ErrorCode::Failed, "drafts need a workspace folder"))?;
    kits.resolve(path)?;
    Ok(staleness(store(kits)?, workspace, path, &folder.file_id, meta))
}

/// What identifies the draft's content now: its `draft.json`, the state or copy it holds, and the
/// comments beside a copy. A
/// merge removes the draft only while this is what it merged.
fn revision(kits: &KitManager, path: &str, folder: &Folder, meta: &Value) -> Option<String> {
    revision_of(folder, &content_version(kits, path, folder, meta)?)
}

/// [`revision`] of a draft whose content is of `version`.
fn revision_of(folder: &Folder, version: &str) -> Option<String> {
    let mut bytes = read_part(&folder.dir.join(META)).ok()?;
    bytes.extend_from_slice(version.as_bytes());
    Some(sha256(&bytes))
}

/// The canonical state of a stored KDM state, read with the kit's schema.
fn state_of(schema: &kition_kdm::Schema, bytes: &[u8]) -> Result<Value, String> {
    let kdm_state = kition_kdm::KdmState::load(std::sync::Arc::new(schema.clone()), bytes, kition_kdm::ActorId::random())
        .map_err(|error| format!("the KDM state does not read: {error}"))?;
    kdm_state.state_json().map_err(|error| format!("the KDM state's state does not read: {error}"))
}

/// `{ created, changed, moved, deleted, texts }` between two stored KDM states, objects named as the tool
/// interface names them (KitObjectModel OM9: by their tool ids where the kit declares them).
fn diff_of(schema: &kition_kdm::Schema, base: &[u8], draft: &[u8]) -> Result<Value, String> {
    let (before, after) = (state_of(schema, base)?, state_of(schema, draft)?);
    let (was, now) = (ToolIds::of_state(schema, &before), ToolIds::of_state(schema, &after));
    Ok(kition_kdm::diff::diff_states(&before, &after).without_bookkeeping(schema).with_leaf_edits(schema).with_tool_ids(schema, &was, &now).to_json())
}

/// Reads an opened file's canonical state through the same KDM state export as draft creation.
async fn exported_state(kits: &KitManager, kit: &'static KitDefinition, id: &str, schema: &kition_kdm::Schema) -> Result<Value, String> {
    let exported = kits.model(Caller::User, kit.id, id, "model.export", serde_json::Map::new()).await.map_err(|error| error.to_string())?;
    let bytes = decode(&exported["changes"], "KDM state").map_err(|error| error.message)?;
    state_of(schema, &bytes)
}

/// Bounds the generic diff without renaming its objects or inventing a second change format.
/// `truncated` uses the receipt's omitted counts, plus nested fields, edits, members, texts,
/// renumbered ids and excerpted values. A value uses the receipt's `{ excerpt, length }` form;
/// for a compound value the excerpt and length describe its JSON spelling.
fn bounded_diff(diff: Value) -> Value {
    use crate::tools::receipts::capped;

    fn count(counts: &mut serde_json::Map<String, Value>, key: &str, amount: usize) {
        if amount > 0 {
            let was = counts.get(key).and_then(Value::as_u64).unwrap_or(0);
            counts.insert(key.to_owned(), json!(was + amount as u64));
        }
    }
    fn value(value: &mut Value, counts: &mut serde_json::Map<String, Value>) {
        let limit = kition_kdm::diff::EXCERPT_CHARS;
        // The generic diff already excerpts text around the first changed character.
        if value["excerpt"].is_string() && value["length"].as_u64().is_some_and(|length| length > limit as u64) {
            count(counts, "values", 1);
            return;
        }
        let text = match &*value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let length = text.chars().count();
        if length > limit {
            let excerpt: String = text.chars().take(limit - 1).chain(std::iter::once('…')).collect();
            *value = json!({ "excerpt": excerpt, "length": length });
            count(counts, "values", 1);
        }
    }
    fn array(entry: &mut Value, key: &str, counts: &mut serde_json::Map<String, Value>) {
        if let Some(items) = entry.get_mut(key).and_then(Value::as_array_mut) {
            count(counts, key, items.len().saturating_sub(DIFF_ENTRIES));
            items.truncate(DIFF_ENTRIES);
        }
    }

    let mut diff = capped(diff, Some(DIFF_ENTRIES));
    let mut counts = diff.get("truncated").and_then(Value::as_object).cloned().unwrap_or_default();
    for list in ["created", "changed", "moved", "deleted"] {
        if let Some(entries) = diff.get_mut(list).and_then(Value::as_array_mut) {
            entries.retain_mut(|entry| {
                let mut nested = serde_json::Map::new();
                array(entry, "fields", &mut nested);
                array(entry, "edits", &mut nested);
                for edit in entry.get_mut("edits").and_then(Value::as_array_mut).into_iter().flatten() {
                    value(&mut edit["before"], &mut nested);
                    value(&mut edit["after"], &mut nested);
                }
                if let Some(members) = entry.get_mut("values").and_then(Value::as_object_mut) {
                    count(&mut nested, "members", members.len().saturating_sub(DIFF_ENTRIES));
                    let kept: std::collections::BTreeSet<String> = members.keys().take(DIFF_ENTRIES).cloned().collect();
                    members.retain(|key, _| kept.contains(key));
                    for item in members.values_mut() {
                        value(item, &mut nested);
                    }
                }
                if entry.to_string().len() > DIFF_ENTRY_BYTES {
                    count(&mut counts, list, 1);
                    return false;
                }
                for (key, amount) in nested {
                    count(&mut counts, &key, amount.as_u64().unwrap_or(0) as usize);
                }
                true
            });
        }
    }
    for list in ["texts", "renumbered"] {
        if let Some(entries) = diff.get_mut(list).and_then(Value::as_array_mut) {
            count(&mut counts, list, entries.len().saturating_sub(DIFF_ENTRIES));
            entries.truncate(DIFF_ENTRIES);
            entries.retain_mut(|entry| {
                let mut nested = serde_json::Map::new();
                if list == "texts" {
                    value(&mut entry["before"], &mut nested);
                    value(&mut entry["after"], &mut nested);
                }
                if entry.to_string().len() > DIFF_ENTRY_BYTES {
                    count(&mut counts, list, 1);
                    return false;
                }
                for (key, amount) in nested {
                    count(&mut counts, &key, amount.as_u64().unwrap_or(0) as usize);
                }
                true
            });
        }
    }
    if !counts.is_empty() {
        // All four counts are present, as in a receipt; zero means no omitted object there.
        for list in ["created", "changed", "moved", "deleted"] {
            counts.entry(list.to_owned()).or_insert(json!(0));
        }
        diff["truncated"] = Value::Object(counts);
    }
    diff
}

/// The schema's types from the described ones: each field keeps what the schema declares, and
/// its marks (named in the description) expand after, which only editing reads. `bookkeeping`
/// (M4d) is kept so that every change set read with this schema leaves such fields out.
fn schema_types(described: &Value) -> Value {
    const FIELD_KEYS: [&str; 8] = ["kind", "of", "values", "optional", "readOnly", "owns", "position", "bookkeeping"];
    let mut types = serde_json::Map::new();
    for (name, ty) in described.as_object().into_iter().flatten() {
        let mut fields = serde_json::Map::new();
        for (field, def) in ty["fields"].as_object().into_iter().flatten() {
            let mut kept: serde_json::Map<String, Value> =
                FIELD_KEYS.iter().filter_map(|key| def.get(*key).map(|value| ((*key).to_owned(), value.clone()))).collect();
            if let Some(marks) = def.get("marks").and_then(Value::as_array) {
                let marks: serde_json::Map<String, Value> =
                    marks.iter().filter_map(Value::as_str).map(|mark| (mark.to_owned(), json!({ "expand": "after" }))).collect();
                kept.insert("marks".into(), Value::Object(marks));
            }
            fields.insert(field.clone(), Value::Object(kept));
        }
        let mut kept = json!({ "fields": fields });
        for key in ["readOnly", "readOnlyWhen", "toolId", "pathName", "projected", "projectedOps"] {
            if let Some(value) = ty.get(key) {
                kept[key] = value.clone();
            }
        }
        types.insert(name.clone(), kept);
    }
    Value::Object(types)
}

/// The kit's document schema, from what its `model.describe` answers (`kit`, `schemaVersion`,
/// `root`, `types`: the schema's own fields).
async fn schema(kits: &KitManager, kit: &'static KitDefinition, id: &str) -> Result<kition_kdm::Schema, String> {
    let described = kits
        .model(Caller::User, kit.id, id, "model.describe", serde_json::Map::new())
        .await
        .map_err(|error| format!("the kit does not describe its objects: {error}"))?;
    schema_of(&described)
}

/// The schema a kit's `model.describe` answer describes.
pub fn schema_of(described: &Value) -> Result<kition_kdm::Schema, String> {
    let field = |name: &str| described.get(name).cloned().ok_or_else(|| format!("the kit's description has no `{name}`"));
    let schema = json!({
        "kdm": kition_kdm::KDM_VERSION,
        "kit": field("kit")?,
        "schemaVersion": field("schemaVersion")?,
        "root": field("root")?,
        "types": schema_types(&field("types")?),
    });
    serde_json::from_value(schema).map_err(|error| format!("the kit's described schema does not read: {error}"))
}

/// The comparison a person reviews before merging (A13): `{ path, kit, mode, state, version, stale,
/// diff, summary: { base, draft } }`, `state` and `version` as the agent's tools answer them. `diff` is the bounded generic receipt change set, with `texts`,
/// between the fork's base and draft, for kits declaring an object model. File copies export
/// and pair their states; KDM states keep their identities. `null` with `diffUnavailable` when
/// the kit cannot supply its schema or states. With `previews`, both sides rendered as base64 PNG
/// (`previews: { base, draft }`).
pub async fn compare(kits: &KitManager, path: &str, previews: bool) -> Result<Value, DraftError> {
    stored(kits, path)?;
    let kit = kit_of(kits, path)?;
    kits.reviewing(kit, compare_inner(kits, kit, path, previews)).await
}

async fn compare_inner(kits: &KitManager, kit: &'static KitDefinition, path: &str, previews: bool) -> Result<Value, DraftError> {
    let (folder, meta) = stored(kits, path)?;
    let stale = stale_of(kits, path, &folder, &meta)?;
    // The state is read once: the version is that of the state that is compared. A copy is opened by the
    // kit: its version is taken before, so of one that the agent changes meanwhile it is the older one.
    let content = content_file(kits, path, &folder, &meta).ok().and_then(|file| read_part(&file).ok());
    let version = content.as_deref().and_then(|content| version_of_bytes(content, &folder.dir)).map(|content| of_draft(&meta, &content));
    let mut opened = Vec::new();
    let mut diff = Value::Null;
    let mut unavailable = Some(match meta["kdmStateError"].as_str() {
        Some(reason) => format!("a copy of the file has no KDM state history to compare (the kit's KDM state did not fork: {reason})"),
        None => "a copy of the file has no KDM state history to compare".to_owned(),
    });
    if is_file_mode(&meta) {
        for side in ["base", "draft"] {
            let view = kits.open_own(Caller::User, &copy_path(kits, path, &folder, side)?).await?;
            opened.push((side, view.document_id));
        }
        if kit.agent.object_model {
            let compared = async {
                let schema = schema(kits, kit, &opened[1].1).await?;
                let before = exported_state(kits, kit, &opened[0].1, &schema).await?;
                let after = exported_state(kits, kit, &opened[1].1, &schema).await?;
                Ok::<_, String>(kition_kdm::reread::diff_paired(&schema, &before, &after).to_json())
            }
            .await;
            match compared {
                Ok(found) => diff = found,
                Err(reason) => unavailable = Some(format!("{}; object comparison failed: {reason}", unavailable.unwrap_or_default())),
            }
        }
    } else {
        let read = |name: &str| read_part(&folder.dir.join(name)).map_err(|error| io(path, &error));
        let (base, draft) = (read(BASE)?, content.map_or_else(|| read(DRAFT), Ok)?);
        let blobs = read_part(&folder.dir.join(BLOBS)).ok();
        opened.push(("base", open_kdm_state(kits, kit, path, &base, blobs.as_deref(), Over::Nothing).await?));
        opened.push(("draft", open_kdm_state(kits, kit, path, &draft, blobs.as_deref(), Over::Nothing).await?));
        let compared = match schema(kits, kit, &opened[1].1).await {
            Ok(schema) => diff_of(&schema, &base, &draft),
            Err(reason) => Err(reason),
        };
        match compared {
            Ok(found) => diff = found,
            Err(reason) => unavailable = Some(reason),
        }
    }
    if !diff.is_null() {
        crate::tools::receipts::IdForm::of(kits.described(kit.id).as_ref()).changes(&mut diff);
        diff = bounded_diff(diff);
    }
    let mut summaries = serde_json::Map::new();
    let mut images = serde_json::Map::new();
    for (side, id) in &opened {
        if let Ok(view) = kits.document(Caller::User, kit.id, id).await {
            summaries.insert((*side).into(), Value::String(view.summary));
        }
        if previews && let Ok(png) = kits.preview(kit.id, id, PREVIEW_SIZE).await {
            images.insert((*side).into(), encode(&png));
        }
        // The agent's own draft document stays open; the comparison's copies close.
        if !(*side == "draft" && is_file_mode(&meta)) {
            let _ = kits.close(kit.id, id, true).await;
        }
    }
    let mut answer = json!({
        "path": path,
        "kit": kit.id,
        "mode": meta["mode"],
        "state": meta["state"],
        "version": version,
        "diff": diff,
        "summary": summaries,
    });
    stale.describe(&mut answer);
    if let Some(reason) = unavailable.filter(|_| diff.is_null()) {
        answer["diffUnavailable"] = Value::String(reason);
    }
    if previews {
        answer["previews"] = Value::Object(images);
    }
    Ok(answer)
}

/// Merges the draft of `path` (A14): writes the draft as the file and closes the draft. Refused
/// as `stale` when the file or its document data changed since the draft forked, unless
/// `overwrite`, which drops the file's newer edits and, when it names the versions the person
/// reviewed (`versions` of [`compare`]), the newer data: it is refused as `stale` again when either
/// moved since those. An overwrite that names no versions replaces only a changed file; changed
/// data still refuses it. Refused as `unsaved` while the file's headless document here holds work
/// not kept yet. It is one of the document's calls: it waits for the one that runs (an agent's run,
/// a save, an idle reclaim), and the next one waits for it.
pub async fn merge(kits: &KitManager, path: &str, overwrite: bool, reviewed: Option<&Versions>) -> Result<Value, DraftError> {
    merge_version(kits, path, None, overwrite, reviewed).await
}

/// [`merge`] of the draft a person reviewed: `version` is the one its comparison answered. Refused as
/// `stale`, `changed: ["draft"]`, when the agent edited the draft since. What the agent stores while the merge
/// runs is not written, and stays in the draft (`draftKept`).
pub async fn merge_version(
    kits: &KitManager,
    path: &str,
    version: Option<&str>,
    overwrite: bool,
    reviewed: Option<&Versions>,
) -> Result<Value, DraftError> {
    let key = kits.document_key(&json!({ "path": path }));
    let merged = merge_inner(kits, path, version, overwrite, reviewed);
    match kit_of(kits, path) {
        Ok(kit) => kits.in_document(key, kits.reviewing(kit, merged)).await,
        Err(_) => kits.in_document(key, merged).await,
    }
}

/// Refuses a draft that is not the one a person reviewed (`version`; `None`: not said).
fn check_reviewed(kits: &KitManager, path: &str, folder: &Folder, meta: &Value, version: Option<&str>) -> Result<(), DraftError> {
    if version.is_none_or(|version| content_version(kits, path, folder, meta).as_deref() == Some(version)) {
        return Ok(());
    }
    Err(changed_since_compared(path))
}

fn changed_since_compared(path: &str) -> DraftError {
    DraftError {
        code: "stale",
        message: format!("the draft of `{path}` changed since it was compared: compare it again"),
        data: Some(json!({ "changed": ["draft"] })),
    }
}

/// Why a merge does not write over what changed since the draft forked (`stale`), as the person said it may.
fn refused_as_stale(path: &str, stale: &Staleness, overwrite: bool, reviewed: Option<&Versions>) -> Option<DraftError> {
    let reviewed = reviewed.filter(|_| overwrite);
    let message = if reviewed.is_some_and(|reviewed| *reviewed != stale.versions) {
        format!("`{path}` or its comments changed since the comparison the overwrite names: compare the draft again, then merge")
    } else if stale.data && reviewed.is_none() {
        format!(
            "the comments of `{path}` changed since the draft forked from it: merging would replace them with the draft's. Discard the draft, or compare it again and merge with overwrite naming the versions compared."
        )
    } else if stale.file && !overwrite {
        format!(
            "`{path}` changed since the draft forked from it: merging would drop those edits. Discard the draft, or merge with overwrite to replace them."
        )
    } else {
        return None;
    };
    Some(DraftError { code: "stale", message, data: Some(json!({ "changed": stale.changed(), "versions": stale.versions.to_json() })) })
}

/// Refuses a merge over the file `path` unless its kit opens it now and nobody needs a password for it,
/// and, for the bytes of a `copy`, unless the kit would write over it itself (`model.save`, which a KDM
/// state asks as it opens; a kit without that method has nothing to say about it).
async fn writable(kits: &KitManager, kit: &'static KitDefinition, path: &str, copy: bool) -> Result<(), DraftError> {
    let locked = || {
        DraftError::new(
            "failed",
            format!(
                "`{path}` opens with a password since the draft forked from it, and merging would replace it with a file anybody opens: discard the draft"
            ),
        )
    };
    let there = match kits.open(Caller::Agent, path).await {
        Ok(there) => there,
        Err(error) if error.wants_password() => return Err(locked()),
        Err(error) => {
            let error = KitToolError::from(error);
            return Err(DraftError::new(error.code.as_str(), format!("`{path}` does not open, so no draft is merged over it: {}", error.message)));
        }
    };
    if there.encrypted {
        return Err(locked());
    }
    if copy {
        match kits.headless_request(Caller::User, kit, "model.save", json!({ "documentId": there.document_id })).await {
            Err(error) if !error.is_missing_method() => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

async fn merge_inner(
    kits: &KitManager,
    path: &str,
    version: Option<&str>,
    overwrite: bool,
    reviewed: Option<&Versions>,
) -> Result<Value, DraftError> {
    let (folder, meta) = stored(kits, path)?;
    // Another draft than the one reviewed is refused at once, without a wait for the agent's edit.
    check_reviewed(kits, path, &folder, &meta, version)?;
    // So is work of the person's that is not kept yet, and what a merge does not write over.
    let unsaved =
        || DraftError::new("unsaved", format!("`{path}` is open with work that is not saved or kept yet: save or close it, then merge the draft"));
    if kits.has_unkept_work(path).await {
        return Err(unsaved());
    }
    if let Some(refused) = refused_as_stale(path, &stale_of(kits, path, &folder, &meta)?, overwrite, reviewed) {
        return Err(refused);
    }
    let (meta, draft) = read_draft(kits, path, &folder)?;
    if version.is_some_and(|version| draft.as_ref().is_none_or(|draft| draft.version != version)) {
        return Err(changed_since_compared(path));
    }
    let kit = kit_of(kits, path)?;
    let Some(draft) = draft else {
        return Err(DraftError::new("failed", format!("the draft of `{path}` does not read now, so it was not merged")));
    };
    if kits.has_unkept_work(path).await {
        return Err(unsaved());
    }
    let stale = stale_of(kits, path, &folder, &meta)?;
    if let Some(refused) = refused_as_stale(path, &stale, overwrite, reviewed) {
        return Err(refused);
    }
    let Some(file_now) = stale.versions.file.clone() else {
        return Err(DraftError::new("failed", format!("`{path}` does not read")));
    };
    // The file the draft forked from was open then, and was plain; a kit that does not write over it did
    // not save its copy either.
    if stale.file {
        writable(kits, kit, path, is_file_mode(&meta)).await?;
    }
    let mut warnings: Vec<String> = Vec::new();
    let replaced_since = || DraftError {
        code: "stale",
        message: format!("`{path}` changed while the draft was merged: nothing was written. Compare the draft again."),
        data: Some(json!({ "changed": ["file"], "versions": stale.versions.to_json() })),
    };
    if is_file_mode(&meta) {
        // A copy of the file: the comments part stored for it was never brought into the copy, so
        // it is left as it is (a merge deletes no part it did not read). Comments the copy holds
        // that only the document data can hold (a `home` format) cannot be kept this way.
        let copy_path = copy_path(kits, path, &folder, "draft")?;
        warnings.extend(copy_comments(kits, kit, path, &folder, &copy_path, &meta).await);
        if !kits.replace_file_if(path, &draft.content, &file_now)? {
            return Err(replaced_since());
        }
        // A copy's merge commits no document data: what is stored is what the check read.
        let left = Versions { file: Some(sha256(&draft.content)), data: stale.stored.map(data_version) };
        return Ok(merged(kits, path, &folder, warnings, &draft.revision, &left).await);
    }
    // The draft's comments (forked with its KDM state, from the file's comments part) are kept
    // beside the merged file as a save of it keeps them, over the data the fork read (with an
    // overwrite naming what the person reviewed, over that). A fork that did not read the stored
    // data never writes over it.
    let over = match fork_data(&meta) {
        ForkData::Unknown => None,
        ForkData::Read(_) | ForkData::Nothing if stale.data => stale.stored,
        ForkData::Read(generation) => Some(generation),
        ForkData::Nothing => Some(Generation::NONE),
    };
    let id = open_kdm_state(kits, kit, path, &draft.content, draft.blobs.as_deref(), Over::File).await?;
    let written = async {
        let saved = kits.headless_request(Caller::User, kit, "model.save", json!({ "documentId": id })).await?;
        let bytes = decode(&saved["data"], "file")?;
        // Comments another process committed while the draft was opened and written out: found before
        // the file is written, so nothing is.
        let now = store(kits)?.named_generation(&folder.file_id).ok();
        if over.is_some() && now != stale.stored {
            let versions = Versions { file: stale.versions.file.clone(), data: now.map(data_version) };
            return Err(DraftError {
                code: "stale",
                message: format!("the comments of `{path}` changed while the draft was merged: nothing was written. Compare the draft again."),
                data: Some(json!({ "changed": ["data"], "versions": versions.to_json() })),
            });
        }
        if !kits.replace_file_if(path, &bytes, &file_now)? {
            return Err(replaced_since());
        }
        Ok::<_, DraftError>(bytes)
    }
    .await;
    // The data's version the merge left: its own commit, or (nothing committed) what the check read.
    let mut data_left = stale.stored;
    if written.is_ok() {
        match over {
            Some(generation) => {
                kits.grant_read(kit, &id, path, Read::At(generation)).await;
                match kits.keep_document_data_outcome(kit, path, &id).await {
                    Keeping::Kept => {}
                    // A kit that lists no comments now, though it listed them when the draft forked:
                    // the draft's comments were not kept.
                    Keeping::Unlisted if meta["listsComments"] != false => warnings.push(format!(
                        "the kit did not list the draft's comments, so they were not kept beside {path}; the draft keeps them"
                    )),
                    Keeping::Unlisted => {}
                    Keeping::NotKept(why) => warnings.push(why),
                }
                // What the draft's document holds after keeping: the generation it committed, or
                // the one it was granted when nothing was committed.
                if let Some(Read::At(generation)) = kits.data_read(kit, &id, path).await {
                    data_left = Some(generation);
                }
            }
            None => warnings.push(format!(
                "the document data of {path} was not read when the draft forked, so the draft's comments were not kept beside it and what is stored is left as it is"
            )),
        }
    }
    let _ = kits.close(kit.id, &id, true).await;
    let written = written?;
    let left = Versions { file: Some(sha256(&written)), data: data_left.map(data_version) };
    Ok(merged(kits, path, &folder, warnings, &draft.revision, &left).await)
}

/// The warning for comments a `file` draft's copy holds that only the document data could keep
/// (its format's `home`), which a merge of the copy's bytes does not keep; `None` when it holds
/// none, or the format keeps its own comments.
async fn copy_comments(kits: &KitManager, kit: &'static KitDefinition, path: &str, folder: &Folder, copy: &str, meta: &Value) -> Option<String> {
    if crate::document_data::role_of(kit, path) != kition_kdm::comments_part::CommentsRole::Home {
        return None;
    }
    let holds = || {
        format!(
            "the draft of {path} is a copy of the file and holds comments its format keeps only beside it; they were not kept, and the draft keeps them"
        )
    };
    // Kept beside the copy (or there and not reading): no kit need hold them now.
    if !matches!(stored_comments(path, folder), Ok(None)) {
        return Some(holds());
    }
    let view = match kits.open_own(Caller::User, copy).await {
        Ok(view) => view,
        Err(error) => return Some(format!("the draft's comments could not be read, so they were not kept beside {path}: {error}")),
    };
    let params = serde_json::Map::from_iter([
        ("command".to_owned(), json!("comment.list")),
        ("params".to_owned(), json!({})),
        ("origin".to_owned(), json!("user")),
    ]);
    match kits.model(Caller::User, kit.id, &view.document_id, "command.execute", params).await {
        Ok(answer) => {
            let listed = answer.get("result").cloned().unwrap_or(Value::Null);
            let threads = listed.get("threads").and_then(Value::as_array).or_else(|| listed.as_array()).map_or(0, Vec::len);
            (threads > 0).then(holds)
        }
        Err(error) if meta["listsComments"] == false || is_unknown_command(&error) => (meta["listsComments"] != false)
            .then(|| format!("the kit did not list the draft's comments, so they were not kept beside {path}; the draft keeps them")),
        Err(error) => Some(format!("the draft's comments could not be listed, so they were not kept beside {path}: {error}")),
    }
}

fn is_unknown_command(error: &KitError) -> bool {
    matches!(error, KitError::Kit { reason: Some(kition_kit_process_protocol::ErrorReason::CommandNotFound), .. }) || error.is_missing_method()
}

/// After a merge wrote the draft as `path`: the kits' documents of the file are closed (they are
/// behind it now; the next open reads it again), and the answer says so, with the `warnings` of
/// its document data. The draft is gone, unless its comments were not kept (`warnings`): it may
/// hold their only copy, so it stays for the person to merge again with overwrite, or discard, and
/// the answer says it was kept (`draftKept`). It is removed only while it is still the draft that
/// was merged (`merging`, its revision then); one changed meanwhile, or a removal that fails, stays
/// and the answer says so. `left` is what the merge left (`versions: { file, data }`, as a
/// comparison names them): a comparison of a kept draft whose versions are these changed nothing
/// since the merge but the merge itself.
async fn merged(kits: &KitManager, path: &str, folder: &Folder, mut warnings: Vec<String>, merging: &str, left: &Versions) -> Value {
    kits.close_file(path).await;
    if warnings.is_empty() {
        let still = |dir: &Path| read_meta(dir).is_some_and(|meta| revision(kits, path, folder, &meta).as_deref() == Some(merging));
        match discard_folder(kits, path, folder, still).await {
            Ok(true) => {}
            Ok(false) => warnings.push(format!("the draft of {path} changed while it was merged, so it was kept")),
            Err(why) => warnings.push(format!("the draft of {path} could not be removed: {why}")),
        }
    } else {
        changed(kits, path);
    }
    let mut answer = json!({ "path": path, "merged": true, "sha256": left.file, "versions": left.to_json() });
    if !warnings.is_empty() {
        answer["warnings"] = json!(warnings);
        answer["draftKept"] = json!(true);
    }
    answer
}

/// Discards the draft of `path` (A14): the file stays as it is. `discarded: false` with the reason
/// when the draft could not be removed. It is one of the document's calls, as [`merge`] is.
pub async fn discard(kits: &KitManager, path: &str) -> Result<Value, DraftError> {
    discard_version(kits, path, None).await
}

/// [`discard`] of the draft a person reviewed, as [`merge_version`].
pub async fn discard_version(kits: &KitManager, path: &str, version: Option<&str>) -> Result<Value, DraftError> {
    let key = kits.document_key(&json!({ "path": path }));
    kits.in_document(key, discard_inner(kits, path, version)).await
}

async fn discard_inner(kits: &KitManager, path: &str, version: Option<&str>) -> Result<Value, DraftError> {
    let folder = match (stored(kits, path), existing(kits, path)?) {
        (Ok((folder, meta)), _) => {
            check_reviewed(kits, path, &folder, &meta, version)?;
            folder
        }
        // A draft that does not read is discarded too, unless the person saw one that did: nothing
        // else can be done with it.
        (Err(_), Some(folder)) if version.is_none() && folder.dir.join(META).exists() => folder,
        (Err(_), Some(folder)) if folder.dir.join(META).exists() => return Err(changed_since_compared(path)),
        (Err(error), _) => return Err(error),
    };
    let still = |dir: &Path| {
        version.is_none_or(|version| read_meta(dir).is_some_and(|meta| content_version(kits, path, &folder, &meta).as_deref() == Some(version)))
    };
    Ok(match discard_folder(kits, path, &folder, still).await {
        Ok(true) => json!({ "path": path, "discarded": true }),
        Ok(false) => return Err(changed_since_compared(path)),
        Err(why) => json!({ "path": path, "discarded": false, "warnings": [format!("the draft of {path} could not be removed: {why}")] }),
    })
}

/// Closes the draft's documents and removes its folder, only while the draft in it is `still` the
/// one that was merged or reviewed (`Ok(false)`: it changed, nothing removed).
async fn discard_folder(kits: &KitManager, path: &str, folder: &Folder, still: impl Fn(&Path) -> bool) -> Result<bool, String> {
    // Checked before the documents close (an edit after this point is refused by the lock below).
    if !still(&folder.dir) {
        changed(kits, path);
        return Ok(false);
    }
    // Taken out in a statement of its own: closing waits for the document's calls, and an idle reclaim
    // of the same document waits for this lock.
    let held = kits.inner.draft_documents.lock().await.remove(path);
    if let Some(held) = held
        && let Some(kit) = kits.kit_for_path(path)
    {
        let _ = kits.close(kit.id, &held.id, true).await;
    }
    for side in ["base", "draft"] {
        if let Ok(copy) = copy_path(kits, path, folder, side) {
            kits.close_file(&copy).await;
        }
    }
    let removed = match store(kits) {
        Ok(store) => store.remove_drafts_when(&folder.file_id, &still).map_err(|error| error.to_string()),
        Err(error) => Err(error.message),
    };
    changed(kits, path);
    removed
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kition_kdm::batch::{self, KdmStateTarget};
    use kition_kdm::{ActorId, DocId, KdmState, Schema};
    use serde_json::{Value, json};

    #[test]
    fn a_reader_keeps_the_complete_previous_draft_during_replacement() -> std::io::Result<()> {
        use std::io::Read;
        let dir = tempfile::tempdir()?;
        for name in [super::DRAFT, super::BLOBS, super::META] {
            let file = dir.path().join(name);
            super::replace_part(dir.path(), name, b"previous state")?;
            let mut reviewing = std::fs::File::open(&file)?;
            super::replace_part(dir.path(), name, b"new")?;
            let mut previous = Vec::new();
            reviewing.read_to_end(&mut previous)?;
            assert_eq!(previous, b"previous state");
            assert_eq!(std::fs::read(file)?, b"new");
        }
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 3);
        Ok(())
    }

    #[test]
    fn review_omits_oversized_addresses_and_bounds_created_members() {
        let huge = "a".repeat(super::DIFF_ENTRY_BYTES + 1);
        let values: serde_json::Map<String, Value> = (0..80).map(|index| (format!("key{index:03}"), json!(index))).collect();
        let bounded = super::bounded_diff(json!({
            "created": [
                { "id": "kept", "type": "Item", "fields": [], "values": values },
                { "id": huge, "type": "Item", "fields": [], "values": {} }
            ],
            "changed": [], "moved": [], "deleted": [], "texts": []
        }));
        assert_eq!(bounded["created"].as_array().unwrap().len(), 1);
        assert_eq!(bounded["created"][0]["id"], "kept");
        assert_eq!(bounded["created"][0]["values"].as_object().unwrap().len(), 50);
        assert_eq!(bounded["truncated"], json!({ "created": 1, "changed": 0, "moved": 0, "deleted": 0, "members": 30 }));
        let empty = json!({ "created": [], "changed": [], "moved": [], "deleted": [], "texts": [] });
        assert_eq!(super::bounded_diff(empty.clone()), empty);
    }

    /// The person's merge and discard wait for the call that holds the document (an agent's run, a
    /// save, an idle reclaim), and check the draft only then.
    #[tokio::test]
    async fn a_merge_and_a_discard_wait_for_the_call_that_holds_the_document() -> std::io::Result<()> {
        const FILE: &str = "a.queued";
        let manifest = json!({ "id": "kit.queued", "name": "Queued", "version": "0.1.0",
            "formats": [{ "role": "edit", "extensions": ["queued"] }], "agent": { "prefix": "queued", "drafts": true } });
        let kit = crate::KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        for merging in [true, false] {
            let workspace = tempfile::tempdir()?;
            let root = std::fs::canonicalize(workspace.path())?;
            std::fs::write(root.join(FILE), "file")?;
            let kits = crate::KitManager::new(Some(root.clone()), vec![(kit, None)]);
            let store = kition_document_store::DocumentStore::new(&root);
            let folder = store.drafts_dir(&store.assign_file_id(FILE)?)?;
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join("base.queued"), "file")?;
            std::fs::write(folder.join("draft.queued"), "drafted")?;
            let meta = json!({ "version": 1, "path": FILE, "kit": kit.id, "mode": "file", "state": "ready",
                "baseSha256": super::sha256(b"file"), "created": 1, "updated": 1 });
            std::fs::write(folder.join(super::META), meta.to_string())?;

            let (holding, held) = tokio::sync::oneshot::channel::<()>();
            let (release, released) = tokio::sync::oneshot::channel::<()>();
            let key = kits.document_key(&json!({ "path": FILE }));
            assert_eq!(key.as_deref(), Some(FILE));
            let holder = kits.in_document(key, async {
                let _ = holding.send(());
                let _ = released.await;
                assert_eq!(std::fs::read_to_string(root.join(FILE)).ok().as_deref(), Some("file"), "merging {merging}");
                assert!(folder.join(super::META).is_file(), "merging {merging}: the draft stays while the document is held");
            });
            let person = async {
                let _ = held.await;
                let answer = if merging { super::merge(&kits, FILE, false, None).await } else { super::discard(&kits, FILE).await };
                answer.unwrap_or_else(|error| panic!("{}", error.message))
            };
            let releasing = async {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                let _ = release.send(());
            };
            let ((), answer, ()) = tokio::join!(holder, person, releasing);
            assert_eq!(answer[if merging { "merged" } else { "discarded" }], true, "{answer}");
            assert_eq!(std::fs::read_to_string(root.join(FILE))?, if merging { "drafted" } else { "file" });
        }
        Ok(())
    }

    /// A merge reads the draft of the file it began with, and all of it or nothing: when the path is another file
    /// by the time it has the lock, and when the media of a state do not read, nothing is merged.
    #[test]
    fn a_merge_reads_one_draft_and_all_of_it() -> std::io::Result<()> {
        let manifest = json!({ "id": "kit.read", "name": "Read", "version": "0.1.0",
            "formats": [{ "role": "edit", "extensions": ["read"] }], "agent": { "prefix": "read", "drafts": true } });
        let kit = crate::KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let workspace = tempfile::tempdir()?;
        let root = std::fs::canonicalize(workspace.path())?;
        let kits = crate::KitManager::new(Some(root.clone()), vec![(kit, None)]);
        let store = kition_document_store::DocumentStore::new(&root);
        let draft = |file: &str| -> std::io::Result<super::Folder> {
            std::fs::write(root.join(file), "file")?;
            let file_id = store.assign_file_id(file)?;
            let dir = store.drafts_dir(&file_id)?;
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(super::DRAFT), format!("the draft of {file}"))?;
            std::fs::write(
                dir.join(super::META),
                json!({ "version": 1, "path": file, "kit": kit.id, "mode": "kdmState", "state": "ready" }).to_string(),
            )?;
            Ok(super::Folder { file_id, dir })
        };
        let (first, other) = (draft("a.read")?, draft("b.read")?);
        let read = |file: &str, folder: &super::Folder| match super::read_draft(&kits, file, folder) {
            Ok((_, draft)) => Ok(draft.map(|draft| (String::from_utf8_lossy(&draft.content).into_owned(), draft.blobs))),
            Err(error) => Err(error.code),
        };
        std::fs::write(first.dir.join(super::BLOBS), "")?;
        assert_eq!(read("a.read", &first), Ok(Some(("the draft of a.read".to_owned(), Some(Vec::new())))));
        assert_eq!(read("b.read", &first), Err("stale"), "the path is another file now");
        let media = other.dir.join(super::BLOBS);
        assert_eq!(read("b.read", &other), Ok(None), "its media are away");
        std::fs::create_dir(&media)?;
        assert_eq!(read("b.read", &other), Ok(None), "its media do not read");
        std::fs::remove_dir(&media)?;
        std::fs::write(&media, "media")?;
        assert_eq!(read("b.read", &other), Ok(Some(("the draft of b.read".to_owned(), Some(b"media".to_vec())))));
        Ok(())
    }

    /// The version of a KDM state draft is its content's: the changes its header counts do not move
    /// it when they left the content as it was, and any change of the content does.
    #[test]
    fn a_state_drafts_version_moves_with_its_content_alone() -> Result<(), Box<dyn std::error::Error>> {
        let schema = Schema::parse(
            &json!({ "kdm": 1, "kit": "kit.k", "schemaVersion": 1, "root": "Doc", "types": { "Doc": { "fields": { "name": { "kind": "string" } } } } })
                .to_string(),
        )?;
        let mut state = KdmState::create(Arc::new(schema), DocId::new(), ActorId::from_u64(1)?)?;
        let dir = tempfile::tempdir()?;
        let content = dir.path().join(super::DRAFT);
        let mut version = |ops: Value| -> Result<(Vec<u8>, Option<String>), Box<dyn std::error::Error>> {
            batch::run(&mut KdmStateTarget(&mut state), &json!({ "ops": ops })).map_err(|error| format!("{error:?}"))?;
            let bytes = state.snapshot()?;
            std::fs::write(&content, &bytes)?;
            Ok((bytes, super::version_of(&content, dir.path())))
        };
        let set = |name: &str| json!([{ "op": "set", "target": "doc", "field": "name", "value": name }]);
        let (first_bytes, first) = version(json!([{ "op": "create", "type": "Doc", "id": "doc", "fields": { "name": "a" } }]))?;
        let (_, second) = version(set("b"))?;
        let (back_bytes, back) = version(set("a"))?;
        assert!(first.is_some() && second.is_some());
        assert_ne!(first, second);
        assert_ne!(first_bytes, back_bytes, "the header counts the changes");
        assert_eq!(first, back, "the content is the same again");
        std::fs::write(dir.path().join(super::COMMENTS), "{}")?;
        assert_ne!(super::version_of(&content, dir.path()), back, "comments beside a copy are its content");
        Ok(())
    }

    /// A draft's version names what the draft was made from: the same content in a draft that was made at
    /// another time, from another file or over other comments is of another version, and what is only the
    /// draft's state moves none.
    #[test]
    fn a_version_names_what_its_draft_was_made_from() {
        let made = json!({ "created": 1, "baseSha256": "a", "dataRead": "read", "dataGeneration": "4", "state": "open", "updated": 1 });
        let version = |member: &str, value: Value| {
            let mut other = made.clone();
            other[member] = value;
            super::of_draft(&other, "content")
        };
        let seen = super::of_draft(&made, "content");
        assert_ne!(super::of_draft(&made, "other content"), seen);
        for (member, value) in [("created", json!(2)), ("baseSha256", json!("b")), ("dataRead", json!("none")), ("dataGeneration", json!("5"))] {
            assert_ne!(version(member, value), seen, "{member}");
        }
        for (member, value) in [("state", json!("ready")), ("updated", json!(2))] {
            assert_eq!(version(member, value), seen, "{member}");
        }
    }

    /// A draft's comparison names objects as the tool interface does (KHP A47, KitObjectModel
    /// OM9): the schema read back from `model.describe` keeps each type's `toolId`, and created,
    /// changed and deleted objects are named by their tool ids. Before, they were KDM object ids
    /// while every other tool answered the kit's own.
    #[test]
    fn a_comparison_names_objects_by_their_tool_ids() {
        let schema = Arc::new(
            Schema::parse(
                &json!({ "kdm": 1, "kit": "kit.k", "schemaVersion": 1, "root": "Doc", "types": {
                    "Doc": { "fields": { "items": { "kind": "list", "of": "Item" } } },
                    "Item": { "fields": { "number": { "kind": "integer", "optional": true, "readOnly": true }, "name": { "kind": "string" } }, "toolId": { "field": "number", "prefix": "item:" } }
                } })
                .to_string(),
            )
            .unwrap_or_else(|error| panic!("{error}")),
        );
        let mut base = KdmState::create(schema.clone(), DocId::new(), ActorId::from_u64(1).unwrap_or_else(|error| panic!("{error}")))
            .unwrap_or_else(|error| panic!("{error}"));
        let created = json!({ "ops": [
            { "op": "create", "type": "Doc", "id": "doc" },
            { "op": "create", "type": "Item", "id": "i1", "in": "doc.items", "fields": { "name": "a" } },
            { "op": "create", "type": "Item", "id": "i2", "in": "doc.items", "fields": { "name": "b" } }
        ] });
        batch::run(&mut KdmStateTarget(&mut base), &created).unwrap_or_else(|error| panic!("{error}"));
        kition_kdm::testing::number_tool_ids(&mut base).unwrap_or_else(|error| panic!("{error}"));
        let mut draft = base.fork(ActorId::from_u64(2).unwrap_or_else(|error| panic!("{error}"))).unwrap_or_else(|error| panic!("{error}"));
        let edit = json!({ "ops": [{ "op": "set", "target": "item:1", "field": "name", "value": "A" }, { "op": "delete", "target": "item:2" }] });
        batch::run(&mut KdmStateTarget(&mut draft), &edit).unwrap_or_else(|error| panic!("{error}"));

        let read = super::schema_of(&batch::describe(&draft)).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            read.types.get("Item").and_then(|ty| ty.tool_id.as_ref()).map(|tool| tool.prefix.as_str()),
            Some("item:"),
            "describe keeps the toolId"
        );
        let diff = super::diff_of(&read, &base.snapshot().unwrap_or_default(), &draft.snapshot().unwrap_or_default())
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            diff["changed"],
            json!([
                { "id": "doc", "type": "Doc", "fields": ["items"], "edits": [] },
                { "id": "item:1", "type": "Item", "fields": ["name"], "edits": [{ "field": "name", "before": "a", "after": "A" }] }
            ]),
            "{diff}"
        );
        assert_eq!(
            diff["deleted"],
            json!([{ "id": "item:2", "type": "Item", "fields": [], "at": { "parent": "doc", "field": "items", "index": 1 } }]),
            "{diff}"
        );
        assert_eq!(diff["texts"][0]["id"], Value::String("item:1".into()), "{diff}");
    }
}
