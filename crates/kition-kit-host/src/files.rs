// Copied from kition-sdk crates/kition-kit-host/src/files.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! File grants for kits (Kition platform `KitFiles 1.1`): a host's grant table and the files it
//! serves through them, to kit editor pages (Kit UI `files/*`) and to headless kits (Kit Process
//! Protocol `storage.*`, [`crate::KitFiles`]).
//!
//! A **session** is one kit editor page or one headless host connection. It is
//! bound to a kit, a person (the principal), the document it opened, and the kit manifest's
//! `files` lists (K15). A **handle** (`fh_` and 128 random bits, FA1) names a file or a folder
//! with a set of rights (`read`, `create`, `write`, FA2). The table maps each handle to its
//! session and its workspace path; the path never leaves this module, so a kit only ever sees
//! handles and display names (FA-P2).
//!
//! Every path is confined to the workspace: no `..`, no hidden segment (`.kition/` among them),
//! and no link that leads out of the workspace or into a hidden folder (H3, LR2, FA8). A file the
//! kit may not see is refused the same way whether it exists or not; only a path that passes every
//! one of those checks and names nothing is "not found" (`storage.resolve`). Writes are staged in a
//! temporary file beside the target and commit atomically (FA9); a `create` handle never replaces
//! a file (H5). Every grant, commit, release, and revocation is recorded in the session's log.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::content::{Content, Known, Passed};

/// The prefix of every file handle (FA1).
pub const FILE_HANDLE_PREFIX: &str = "fh_";
/// The prefix of every grant session id.
pub const SESSION_PREFIX: &str = "fs_";
/// The prefix of every choice (`GrantStore::choices`).
pub const CHOICE_PREFIX: &str = "ch_";
/// How long a choice the host offered stays good.
pub const CHOICE_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// The most entries one listing of choices offers.
pub const CHOICES_PER_LISTING: usize = 2000;
/// The most choices a session holds; the oldest go first.
const CHOICES_PER_SESSION: usize = 20_000;

/// What a handle allows (FA2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Right {
    Read,
    Create,
    Write,
}

/// Whether a handle names a file or a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Folder,
}

/// How a handle was granted (KitFiles section 3), as the grant log records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flow {
    /// The person chose the file in the host's picker.
    Pick,
    /// The person dropped the file on the kit's frame.
    Drop,
    /// `files/create`: a new file beside the document or in a granted folder.
    Create,
    /// An entry of a granted folder (`files/list`).
    List,
    /// A file an agent's command names (`KitAgent` A28): `write` only when approved (FA13).
    Agent,
    /// The document file the host opens in a headless kit, or saves it to (Kit Process Protocol
    /// `file.open`, `saveAs`, `export`): the host chose it, under the kit's formats.
    Document,
    /// A file a document refers to, resolved from its stored path (`storage.resolve`, E5): `read`.
    Lent,
}

/// The kit manifest's `files` lists (K15): extensions without the dot.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FilesManifest {
    pub read: Vec<String>,
    pub create: Vec<String>,
    pub folders: bool,
    pub print: bool,
}

impl FilesManifest {
    fn normalized(mut self) -> Self {
        let normalize = |list: &mut Vec<String>| {
            for item in list.iter_mut() {
                *item = item.trim_start_matches('.').to_ascii_lowercase();
            }
        };
        normalize(&mut self.read);
        normalize(&mut self.create);
        self
    }
}

/// A handle as the kit sees it (FA3): never a path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStat {
    pub handle: String,
    /// The last path segment only; untrusted text for the kit.
    pub name: String,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// The host's opaque version stamp; `None` for a created file not committed yet.
    pub version: Option<String>,
    pub rights: Vec<Right>,
}

/// An entry of the workspace the host offers the person to pick (`GrantStore::choices`): an
/// unguessable id standing for its path, its display name, and whether it is a file or a folder.
/// The person's choice comes back as the id, so a grant never takes a path from its caller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceView {
    pub choice: String,
    /// The last path segment only.
    pub name: String,
    pub kind: Kind,
}

/// One listing of choices: the listed folder itself (a choice to grant it, browse it again, or
/// name a new file in it), and its entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    pub folder: String,
    pub choices: Vec<ChoiceView>,
}

/// A handle as the host shows it to the person (FA16): its stat and how it was granted.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantView {
    #[serde(flatten)]
    pub stat: FileStat,
    pub flow: Flow,
}

/// What happened to a handle, in the session's log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GrantEvent {
    Grant,
    Commit,
    Release,
    Revoke,
}

/// One entry of a session's grant log (KitFiles section 7, A10, A30). It names the file by its
/// display name only.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantLogEntry {
    /// Milliseconds since the Unix epoch.
    pub at: u64,
    pub event: GrantEvent,
    pub handle: String,
    pub flow: Flow,
    pub kit: String,
    pub principal: String,
    pub rights: Vec<Right>,
    pub kind: Kind,
    pub name: String,
}

/// A session as the host shows it to the person (FA16).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub session: String,
    pub kit: String,
    /// The document the editor opened (workspace path), when it opened one.
    pub document: Option<String>,
    pub read_only: bool,
    pub grants: Vec<GrantView>,
    pub log: Vec<GrantLogEntry>,
}

/// Bytes read through a handle (`files/read`).
#[derive(Debug)]
pub struct FileRead {
    pub bytes: Vec<u8>,
    pub version: String,
    /// The whole file's size.
    pub size: u64,
}

/// A refusal, with its KitFiles reason (section 10).
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    /// Unknown, expired, revoked, or foreign handle or session, or a right the handle lacks.
    #[error("{0}")]
    NotGranted(String),
    /// The host's policy refuses the grant or the file.
    #[error("{0}")]
    NotAllowed(String),
    /// A file the kit asked for by path that passes every check of [`GrantStore`]'s confinement
    /// and does not exist. Never answered for a path that fails a check.
    #[error("no such file")]
    NotFound,
    #[error("this file was already committed")]
    AlreadyCommitted,
    #[error("{0}")]
    Conflict(String),
    #[error("the file is open with unsaved edits")]
    UnsavedEdits,
    #[error("this write passes the host's cap")]
    Quota,
    /// Storage failed; the message names no path.
    #[error("the host could not reach the file")]
    Io,
    /// Malformed parameters (`-32602` in the Kit UI protocol).
    #[error("{0}")]
    BadParams(String),
}

impl FileError {
    /// The KitFiles reason (`error.data.reason`), `None` for malformed parameters.
    pub fn reason(&self) -> Option<&'static str> {
        Some(match self {
            Self::NotGranted(_) => "file-not-granted",
            Self::NotAllowed(_) => "not-allowed",
            Self::NotFound => "not-found",
            Self::AlreadyCommitted => "already-committed",
            Self::Conflict(_) => "conflict",
            Self::UnsavedEdits => "unsaved-edits",
            Self::Quota => "quota",
            Self::Io => "io-error",
            Self::BadParams(_) => return None,
        })
    }
}

fn io(_: std::io::Error) -> FileError {
    FileError::Io
}

/// Caps and lifetimes of grants.
#[derive(Clone, Copy, Debug)]
pub struct GrantLimits {
    /// Bytes written through one handle (FA10).
    pub per_grant: u64,
    /// Bytes written in one session (FA10).
    pub per_session: u64,
    /// A session nobody used for this long ends, and its handles expire (FA4).
    pub idle: Duration,
    /// The most bytes one `files/read` answers; the kit reads on (KitFiles section 4).
    pub read_chunk: u64,
}

impl Default for GrantLimits {
    fn default() -> Self {
        Self { per_grant: 4 << 30, per_session: 16 << 30, idle: Duration::from_secs(12 * 60 * 60), read_chunk: 8 << 20 }
    }
}

/// What a session is opened with.
#[derive(Clone, Debug)]
pub struct SessionRequest<'a> {
    pub kit: &'a str,
    pub principal: &'a str,
    /// The document the editor opened (workspace path), beside which `files/create` makes files.
    pub document: Option<&'a str>,
    pub manifest: FilesManifest,
    /// A read-only document: no `write` grants (FA17).
    pub read_only: bool,
}

/// A grant of a file or folder the host chose (a pick, a drop, an agent's `file` parameter).
#[derive(Clone, Debug)]
pub struct GrantRequest<'a> {
    pub path: &'a str,
    pub kind: Kind,
    pub rights: &'a [Right],
    /// For a folder: the extensions its listed files may have (within the manifest's `read`).
    pub accept: &'a [String],
    pub flow: Flow,
    /// For an agent's `write`: a draft or the person's explicit approval stands behind it (FA13).
    pub approved: bool,
}

/// A chunk of a staged write (`files/write`).
#[derive(Clone, Copy, Debug)]
pub struct WriteChunk<'a> {
    pub bytes: &'a [u8],
    pub offset: u64,
    pub last: bool,
    pub expected: Option<&'a str>,
    /// The write gives the file its password ([`Commits::replacing`]).
    pub protects: bool,
}

/// A write in progress: a temporary file beside the target, removed unless it was committed.
struct Staging {
    /// Closed before the file is removed.
    file: File,
    temp: Temporary,
    /// The bytes written to it.
    passed: Passed,
}

/// The name of a file that is removed with it.
struct Temporary(PathBuf);

impl AsRef<Path> for Temporary {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // Committed staging files were moved already; the removal then finds nothing.
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Staging {
    /// Settles the staged file on its disk: what is left is its move into place. With it the file as it
    /// will be there, read here because after the move the save is made, whatever a look at it answers,
    /// and what another program saves over it then is not this save's. The file is closed first: only
    /// then has it its last time under Windows, and on some network shares.
    fn settle(self) -> std::io::Result<(Temporary, std::fs::Metadata)> {
        let Self { mut file, temp, .. } = self;
        file.flush()?;
        sync_file(&file)?;
        drop(file);
        let written = std::fs::metadata(&temp)?;
        Ok((temp, written))
    }
}

struct Grant {
    handle: String,
    flow: Flow,
    rights: Vec<Right>,
    kind: Kind,
    name: String,
    /// The absolute path, inside the workspace.
    path: PathBuf,
    /// For a `files/create` handle: the folder it goes in, for a name taken meanwhile.
    folder: Option<PathBuf>,
    accept: Vec<String>,
    mime: Option<String>,
    version: Option<String>,
    size: Option<u64>,
    /// The file as the kit read it or a commit wrote it: a handle that replaces it.
    known: Option<Known>,
    committed: bool,
    staging: Option<Staging>,
    staged: u64,
    written: u64,
    /// A file the host keeps itself, which may be hidden (an agent's drafts under `.kition/`).
    own: bool,
}

impl Grant {
    /// The real path while, links followed, it is still inside the workspace (and not hidden,
    /// but for the host's own files).
    fn reach(&self, workspace: &Path) -> Option<PathBuf> {
        reach(workspace, &self.path, self.own)
    }

    /// The version of the file at `real` now, whose metadata is `metadata` ([`Known::now`]).
    fn version_now(&self, real: &Path, metadata: &std::fs::Metadata) -> String {
        self.known.as_ref().map_or_else(|| version_of(metadata), |known| known.now(real, metadata).0)
    }

    fn has(&self, right: Right) -> bool {
        self.rights.contains(&right)
    }

    fn stat(&self) -> FileStat {
        FileStat {
            handle: self.handle.clone(),
            name: self.name.clone(),
            kind: self.kind,
            size: self.size,
            mime: self.mime.clone(),
            version: self.version.clone(),
            rights: self.rights.clone(),
        }
    }
}

/// A workspace entry offered to the person (`GrantStore::choices`).
struct Choice {
    /// The absolute path, inside the workspace, as it was when offered.
    path: PathBuf,
    kind: Kind,
    offered: Instant,
}

/// One kit editor page: its identity is the kit and the document it opened, for the person.
struct Session {
    kit: String,
    principal: String,
    /// The document the editor opened, workspace-relative.
    document: Option<String>,
    /// The document's folder, where `files/create` without a folder makes files.
    beside: Option<PathBuf>,
    manifest: FilesManifest,
    read_only: bool,
    grants: HashMap<String, Grant>,
    written: u64,
    touched: Instant,
    log: Vec<GrantLogEntry>,
    /// The entries offered to the person, by choice id.
    choices: HashMap<String, Choice>,
}

/// The log entry of `event` on `grant` in the session of `kit` and `principal`.
fn log_entry(kit: &str, principal: &str, event: GrantEvent, grant: &Grant) -> GrantLogEntry {
    let entry = GrantLogEntry {
        at: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX)),
        event,
        handle: grant.handle.clone(),
        flow: grant.flow,
        kit: kit.to_owned(),
        principal: principal.to_owned(),
        rights: grant.rights.clone(),
        kind: grant.kind,
        name: grant.name.clone(),
    };
    tracing::info!(
        target: "kition::kit_files",
        event = ?entry.event,
        handle = %entry.handle,
        flow = ?entry.flow,
        kit = %entry.kit,
        principal = %entry.principal,
        rights = ?entry.rights,
        name = %entry.name,
        "kit file grant"
    );
    entry
}

impl Session {
    fn record(&mut self, event: GrantEvent, grant: &Grant) {
        let entry = log_entry(&self.kit, &self.principal, event, grant);
        self.log.push(entry);
    }

    fn add(&mut self, mut grant: Grant) -> FileStat {
        grant.handle = random_id(FILE_HANDLE_PREFIX);
        let stat = grant.stat();
        self.record(GrantEvent::Grant, &grant);
        self.grants.insert(grant.handle.clone(), grant);
        stat
    }

    fn granted(&mut self, handle: &str) -> Result<&mut Grant, FileError> {
        self.grants.get_mut(handle).ok_or_else(|| FileError::NotGranted("this handle was not granted to this session".into()))
    }

    fn may_read(&self, name: &str, accept: &[String]) -> bool {
        let extension = extension_of(name);
        self.manifest.read.contains(&extension) && (accept.is_empty() || accept.contains(&extension))
    }

    fn may_create(&self, name: &str) -> bool {
        self.manifest.create.contains(&extension_of(name))
    }
}

/// What a host does about the workspace files its kits' commits write (`files/write`).
pub trait Commits: Send + Sync {
    /// The kit is about to replace `file`, which is still as it was; `protects` when the new
    /// bytes open only with a password and `file`, as far as is known, does not: no copy of it may stay.
    fn replacing(&self, file: &Path, protects: bool);
    /// The kit replaced `file`.
    fn replaced(&self, file: &Path);
    /// The kit made the new file `file`.
    fn made(&self, file: &Path);
}

/// The grant table of one workspace. Its sessions end with the runtime.
pub struct GrantStore {
    workspace: Option<PathBuf>,
    commits: Option<Arc<dyn Commits>>,
    limits: Mutex<GrantLimits>,
    sessions: Mutex<HashMap<String, Session>>,
}

/// The refusal for a file the kit may not see, the same whether it exists or not (FA8).
fn unavailable() -> FileError {
    FileError::NotAllowed("this file is not available to the kit".into())
}

impl GrantStore {
    pub fn new(workspace: Option<PathBuf>) -> Self {
        Self { workspace, commits: None, limits: Mutex::new(GrantLimits::default()), sessions: Mutex::default() }
    }

    /// Tells `commits` of every file a kit's commit replaces or makes.
    #[must_use]
    pub fn with_commits(mut self, commits: Arc<dyn Commits>) -> Self {
        self.commits = Some(commits);
        self
    }

    /// Changes the caps and lifetimes for grants made from now on and sessions still open.
    pub fn set_limits(&self, limits: GrantLimits) {
        *self.limits.lock().unwrap_or_else(PoisonError::into_inner) = limits;
    }

    fn limits(&self) -> GrantLimits {
        *self.limits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn workspace(&self) -> Result<&Path, FileError> {
        self.workspace.as_deref().ok_or_else(|| FileError::NotAllowed("open a workspace folder first".into()))
    }

    /// Opens a session for a kit's editor page.
    pub fn open_session(&self, request: SessionRequest<'_>) -> Result<String, FileError> {
        if request.kit.trim().is_empty() {
            return Err(FileError::BadParams("kit is a kit id".into()));
        }
        let workspace = self.workspace()?;
        let (document, beside) = match request.document {
            Some(document) => {
                let path = self.confine(document)?;
                if !path.is_file() {
                    return Err(unavailable());
                }
                (relative_to(workspace, &path), path.parent().map(Path::to_path_buf))
            }
            None => (None, None),
        };
        let id = random_id(SESSION_PREFIX);
        let session = Session {
            kit: request.kit.to_owned(),
            principal: request.principal.to_owned(),
            document,
            beside,
            manifest: request.manifest.normalized(),
            read_only: request.read_only,
            grants: HashMap::new(),
            written: 0,
            touched: Instant::now(),
            log: Vec::new(),
            choices: HashMap::new(),
        };
        let mut sessions = self.sessions();
        sessions.insert(id.clone(), session);
        Ok(id)
    }

    /// Ends a session (its frame closed): every handle expires and staged writes are dropped
    /// (FA4, FA9). Answers the revoked handles; an unknown session has none.
    pub fn end_session(&self, session: &str, principal: &str) -> Vec<String> {
        let mut sessions = self.sessions();
        let owned = sessions.get(session).is_some_and(|found| found.principal == principal);
        if !owned {
            return Vec::new();
        }
        let Some(mut ended) = sessions.remove(session) else {
            return Vec::new();
        };
        let grants: Vec<Grant> = ended.grants.drain().map(|(_, grant)| grant).collect();
        for grant in &grants {
            ended.record(GrantEvent::Revoke, grant);
        }
        let mut handles: Vec<String> = grants.into_iter().map(|grant| grant.handle).collect();
        handles.sort();
        handles
    }

    /// What a session holds now, and its grant log (FA16).
    pub fn view(&self, session: &str, principal: &str) -> Result<SessionView, FileError> {
        self.with_session(session, principal, |id, session| {
            let mut grants: Vec<GrantView> = session.grants.values().map(|grant| GrantView { stat: grant.stat(), flow: grant.flow }).collect();
            grants.sort_by(|a, b| a.stat.handle.cmp(&b.stat.handle));
            Ok(SessionView {
                session: id.to_owned(),
                kit: session.kit.clone(),
                document: session.document.clone(),
                read_only: session.read_only,
                grants,
                log: session.log.clone(),
            })
        })
    }

    /// Grants a handle on a file or folder the host chose: the person's pick or drop, or a file
    /// an agent's command names (FA6, FA8, FA13, FA17, K15).
    pub fn grant(&self, session: &str, principal: &str, request: GrantRequest<'_>) -> Result<FileStat, FileError> {
        let mut rights: Vec<Right> = Vec::new();
        for right in request.rights {
            if !rights.contains(right) {
                rights.push(*right);
            }
        }
        if rights.is_empty() {
            return Err(FileError::BadParams("rights lists at least one right".into()));
        }
        if matches!(request.flow, Flow::Create | Flow::List | Flow::Document | Flow::Lent) {
            return Err(FileError::BadParams("flow is pick, drop, or agent".into()));
        }
        let path = self.confine(request.path)?;
        self.with_session(session, principal, |_, session| {
            let name = display_name(&path);
            let metadata = std::fs::metadata(&path).ok();
            let grant = match request.kind {
                // Every policy check comes before the file is looked for, so a refusal says nothing
                // about whether it exists (FA8).
                Kind::Folder => {
                    if !session.manifest.folders {
                        return Err(FileError::NotAllowed("the kit may not ask for folders".into()));
                    }
                    if rights.contains(&Right::Write) {
                        return Err(FileError::BadParams("a folder has no write right".into()));
                    }
                    if rights.contains(&Right::Create) && session.manifest.create.is_empty() {
                        return Err(FileError::NotAllowed("the kit may not create files".into()));
                    }
                    let accept = normalized(request.accept);
                    if accept.iter().any(|extension| !session.manifest.read.contains(extension)) {
                        return Err(FileError::NotAllowed("the kit asked for a file type its manifest does not declare".into()));
                    }
                    if !metadata.as_ref().is_some_and(std::fs::Metadata::is_dir) {
                        return Err(unavailable());
                    }
                    Grant { accept, ..new_grant(request.flow, rights, Kind::Folder, name, path.clone(), None) }
                }
                Kind::File if rights.contains(&Right::Create) => {
                    if rights.len() > 1 {
                        return Err(FileError::BadParams("a create right on a file comes alone".into()));
                    }
                    // A new file only: create never replaces one (H5).
                    if std::fs::symlink_metadata(&path).is_ok() {
                        return Err(FileError::Conflict("a file with this name exists; create never replaces one".into()));
                    }
                    if !session.may_create(&name) {
                        return Err(FileError::NotAllowed(format!("the kit may not create .{} files", extension_label(&name))));
                    }
                    new_grant(request.flow, rights, Kind::File, name, path.clone(), None)
                }
                Kind::File => {
                    if rights.contains(&Right::Read) && !session.may_read(&name, &[]) {
                        return Err(FileError::NotAllowed(format!("the kit may not read .{} files", extension_label(&name))));
                    }
                    if rights.contains(&Right::Write) {
                        if session.read_only {
                            return Err(FileError::NotAllowed("a read-only session replaces no file".into()));
                        }
                        if request.flow == Flow::Agent && !request.approved {
                            return Err(FileError::NotAllowed("an agent replaces a file only through a draft or the person's approval".into()));
                        }
                        if !session.may_create(&name) {
                            return Err(FileError::NotAllowed(format!("the kit may not write .{} files", extension_label(&name))));
                        }
                    }
                    let Some(metadata) = metadata.filter(std::fs::Metadata::is_file) else {
                        return Err(unavailable());
                    };
                    Grant {
                        version: Some(version_of(&metadata)),
                        size: Some(metadata.len()),
                        ..new_grant(request.flow, rights, Kind::File, name, path.clone(), None)
                    }
                }
            };
            Ok(session.add(grant))
        })
    }

    /// The entries of a workspace folder the session's kit may be granted, offered to the person
    /// to pick: the workspace's top folder, or the folder an earlier choice offered (`folder`).
    /// Hidden entries, entries that a link leads out of the workspace or into a hidden folder,
    /// and files of types the kit's manifest neither reads nor creates are not offered; folders
    /// are, to browse into. At most [`CHOICES_PER_LISTING`] entries, by name. Each choice is good
    /// for [`CHOICE_LIFETIME`] and only in this session; its path never leaves the store.
    pub fn choices(&self, session: &str, principal: &str, folder: Option<&str>) -> Result<Choices, FileError> {
        let workspace = self.workspace()?.to_path_buf();
        self.with_session(session, principal, |_, session| {
            session.choices.retain(|_, choice| choice.offered.elapsed() <= CHOICE_LIFETIME);
            let parent = match folder {
                None => workspace.clone(),
                Some(id) => {
                    let choice = session
                        .choices
                        .get(id)
                        .ok_or_else(|| FileError::NotGranted("this choice was not offered to this session, or it expired".into()))?;
                    if choice.kind != Kind::Folder {
                        return Err(FileError::BadParams("this choice is not a folder".into()));
                    }
                    choice.path.clone()
                }
            };
            let real = still_inside(&workspace, &parent).filter(|real| real.is_dir()).ok_or_else(unavailable)?;
            let listed = random_id(CHOICE_PREFIX);
            session.choices.insert(listed.clone(), Choice { path: parent.clone(), kind: Kind::Folder, offered: Instant::now() });
            let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(real)
                .map_err(io)?
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name().to_str()?.to_owned();
                    (!name.starts_with('.')).then(|| (name, entry.path()))
                })
                .collect();
            entries.sort();
            let mut offered = Vec::new();
            for (name, path) in entries {
                if offered.len() >= CHOICES_PER_LISTING {
                    break;
                }
                let Some(metadata) = still_inside(&workspace, &path).and_then(|real| std::fs::metadata(real).ok()) else {
                    continue;
                };
                let kind = if metadata.is_dir() {
                    Kind::Folder
                } else if metadata.is_file() && (session.may_read(&name, &[]) || session.may_create(&name)) {
                    Kind::File
                } else {
                    continue;
                };
                let choice = random_id(CHOICE_PREFIX);
                session.choices.insert(choice.clone(), Choice { path, kind, offered: Instant::now() });
                offered.push(ChoiceView { choice, name, kind });
            }
            if session.choices.len() > CHOICES_PER_SESSION {
                let mut ages: Vec<(Instant, String)> = session.choices.iter().map(|(id, choice)| (choice.offered, id.clone())).collect();
                ages.sort();
                for (_, id) in ages.into_iter().take(session.choices.len() - CHOICES_PER_SESSION) {
                    session.choices.remove(&id);
                }
            }
            Ok(Choices { folder: listed, choices: offered })
        })
    }

    /// A grant of the entry the person picked or dropped, named by the choice [`Self::choices`]
    /// offered: the caller names no path. With `name`, the person named a new file in the folder
    /// `choice` offers (a save-as): one plain file name, no folder, not hidden. The entry is
    /// confined again now (it may have become a link out of the workspace since it was offered),
    /// and the grant is checked as [`Self::grant`] checks one.
    #[allow(clippy::too_many_arguments)]
    pub fn grant_choice(
        &self,
        session: &str,
        principal: &str,
        choice: &str,
        name: Option<&str>,
        rights: &[Right],
        accept: &[String],
        flow: Flow,
    ) -> Result<FileStat, FileError> {
        if !matches!(flow, Flow::Pick | Flow::Drop) {
            return Err(FileError::BadParams("flow is pick or drop".into()));
        }
        let workspace = self.workspace()?.to_path_buf();
        let (path, kind) = self.with_session(session, principal, |_, session| {
            session.choices.retain(|_, choice| choice.offered.elapsed() <= CHOICE_LIFETIME);
            let choice = session
                .choices
                .get(choice)
                .ok_or_else(|| FileError::NotGranted("this choice was not offered to this session, or it expired".into()))?;
            Ok((choice.path.clone(), choice.kind))
        })?;
        let (path, kind) = match name {
            None => (path, kind),
            Some(name) => {
                if kind != Kind::Folder {
                    return Err(FileError::BadParams("a new file's name goes with a folder choice".into()));
                }
                let plain = !name.is_empty() && name != ".." && !name.contains(['/', '\\', '\0']) && Path::new(name).components().count() == 1;
                if !plain {
                    return Err(FileError::BadParams("a new file's name is one file name".into()));
                }
                if name.starts_with('.') {
                    return Err(unavailable());
                }
                (path.join(name), Kind::File)
            }
        };
        let relative = relative_to(&workspace, &path).ok_or_else(unavailable)?;
        self.grant(session, principal, GrantRequest { path: &relative, kind, rights, accept, flow, approved: false })
    }

    /// `files/create`: a handle with right `create` on a new file, beside the session's document
    /// or in a granted folder, under an unused name (FA7, FA15). The file appears when committed.
    pub fn create(
        &self,
        session: &str,
        principal: &str,
        suggested_name: &str,
        mime: Option<&str>,
        folder: Option<&str>,
    ) -> Result<FileStat, FileError> {
        self.with_session(session, principal, |_, session| {
            let parent = match folder {
                Some(handle) => {
                    let folder = session.granted(handle)?;
                    if folder.kind != Kind::Folder || !folder.has(Right::Create) {
                        return Err(FileError::NotGranted("this handle is not a folder with a create right".into()));
                    }
                    folder.path.clone()
                }
                None => session.beside.clone().ok_or_else(|| FileError::BadParams("this session has no document to create beside".into()))?,
            };
            let suggested = sanitize_file_name(suggested_name);
            if !session.may_create(&suggested) {
                return Err(FileError::NotAllowed(format!("the kit may not create .{} files", extension_label(&suggested))));
            }
            let name = free_name(session, &parent, &suggested)?;
            let path = parent.join(&name);
            let grant = Grant { mime: mime.map(str::to_owned), ..new_grant(Flow::Create, vec![Right::Create], Kind::File, name, path, Some(parent)) };
            Ok(session.add(grant))
        })
    }

    /// `files/stat`.
    pub fn stat(&self, session: &str, principal: &str, handle: &str) -> Result<FileStat, FileError> {
        let workspace = self.workspace()?.to_path_buf();
        self.with_session(session, principal, |_, session| {
            let grant = session.granted(handle)?;
            let creating = grant.has(Right::Create) && grant.kind == Kind::File;
            if grant.kind == Kind::File
                && (!creating || grant.committed)
                && let Some(real) = grant.reach(&workspace)
                && let Some(metadata) = std::fs::metadata(&real).ok().filter(std::fs::Metadata::is_file)
            {
                grant.version = Some(grant.version_now(&real, &metadata));
                grant.size = Some(metadata.len());
            }
            Ok(grant.stat())
        })
    }

    /// `files/read`: at most `length` bytes from `offset`, capped at the read chunk.
    pub fn read(&self, session: &str, principal: &str, handle: &str, offset: u64, length: Option<u64>) -> Result<FileRead, FileError> {
        let workspace = self.workspace()?.to_path_buf();
        let chunk = self.limits().read_chunk;
        self.with_session(session, principal, |_, session| {
            let grant = session.granted(handle)?;
            if grant.kind != Kind::File || !grant.has(Right::Read) {
                return Err(FileError::NotGranted("this handle has no read right on a file".into()));
            }
            // The file may have become a link out of the workspace since it was granted; the file
            // opened is the one checked (`open_inside`).
            let (mut file, real) = open_inside(&workspace, &grant.path, grant.own).ok_or_else(unavailable)?;
            let metadata = file.metadata().map_err(io)?;
            if !metadata.is_file() {
                return Err(unavailable());
            }
            let size = metadata.len();
            let start = offset.min(size);
            let wanted = length.unwrap_or(u64::MAX).min(chunk).min(size - start);
            file.seek(SeekFrom::Start(start)).map_err(io)?;
            let mut bytes = Vec::with_capacity(usize::try_from(wanted).unwrap_or(0));
            (&file).take(wanted).read_to_end(&mut bytes).map_err(io)?;
            let version = grant.version_now(&real, &metadata);
            if grant.has(Right::Write) {
                if offset == 0 && !grant.known.as_ref().is_some_and(|known| known.version() == version && known.is_whole(size)) {
                    grant.known = Some(Known::reading(&metadata, version.clone()));
                }
                if let Some(known) = grant.known.as_mut().filter(|known| known.version() == version) {
                    known.pass(offset, &bytes, &file.metadata().map_err(io)?);
                }
            }
            grant.version = Some(version.clone());
            grant.size = Some(size);
            Ok(FileRead { bytes, version, size })
        })
    }

    /// The version of the document file `path` now, as the kit that opened it is given it, and what it
    /// holds, when that is still what the kit read, all of it, or what its last commit wrote. `None` for a
    /// file this session does not hold for writing.
    pub fn document_now(&self, session: &str, principal: &str, path: &str) -> Option<(String, Option<Content>)> {
        let workspace = self.workspace.clone()?;
        self.of_document(session, principal, path, |grant| {
            let real = grant.reach(&workspace).ok_or_else(unavailable)?;
            let metadata = std::fs::metadata(&real).map_err(io)?;
            Ok(grant.known.as_ref().map_or_else(|| (version_of(&metadata), None), |known| known.now(&real, &metadata)))
        })
    }

    /// The version of the document file `path` that the kit read or its last commit wrote; `None` when it
    /// did neither.
    pub fn document_known(&self, session: &str, principal: &str, path: &str) -> Option<String> {
        self.of_document(session, principal, path, |grant| Ok(grant.known.as_ref().map(|known| known.version().to_owned()))).flatten()
    }

    /// What `ask` says of the grant this session holds on the document file `path` for writing.
    fn of_document<T>(&self, session: &str, principal: &str, path: &str, ask: impl Fn(&Grant) -> Result<T, FileError>) -> Option<T> {
        let path = self.confine(path).ok()?;
        let held = |grant: &&Grant| grant.flow == Flow::Document && grant.has(Right::Write) && grant.path == path;
        self.with_session(session, principal, |_, session| ask(session.grants.values().find(held).ok_or_else(unavailable)?)).ok()
    }

    /// `files/list`: the folder's files its grant accepts, not recursively, each with `read`.
    pub fn list(&self, session: &str, principal: &str, handle: &str) -> Result<Vec<FileStat>, FileError> {
        let workspace = self.workspace()?.to_path_buf();
        self.with_session(session, principal, |_, session| {
            let folder = session.granted(handle)?;
            if folder.kind != Kind::Folder || !folder.has(Right::Read) {
                return Err(FileError::NotGranted("this handle has no read right on a folder".into()));
            }
            let real = still_inside(&workspace, &folder.path).ok_or_else(unavailable)?;
            let accept = folder.accept.clone();
            let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(real)
                .map_err(io)?
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name().to_str()?.to_owned();
                    (!name.starts_with('.')).then(|| (name, entry.path()))
                })
                .collect();
            entries.sort();
            let mut files = Vec::new();
            for (name, path) in entries {
                if !session.may_read(&name, &accept) {
                    continue;
                }
                let Some(metadata) = still_inside(&workspace, &path).and_then(|real| std::fs::metadata(real).ok()).filter(std::fs::Metadata::is_file)
                else {
                    continue;
                };
                let grant = Grant {
                    version: Some(version_of(&metadata)),
                    size: Some(metadata.len()),
                    ..new_grant(Flow::List, vec![Right::Read], Kind::File, name, path, None)
                };
                files.push(session.add(grant));
            }
            Ok(files)
        })
    }

    /// The workspace path a final `write` chunk would replace, for the unsaved-edits check (FA14);
    /// `None` when the chunk replaces nothing.
    pub fn replaces(&self, session: &str, principal: &str, handle: &str) -> Option<String> {
        let workspace = self.workspace.clone()?;
        let mut sessions = self.sessions();
        let session = sessions.get_mut(session).filter(|found| found.principal == principal)?;
        let grant = session.grants.get(handle)?;
        if grant.kind != Kind::File || !grant.has(Right::Write) {
            return None;
        }
        relative_to(&workspace, &grant.path)
    }

    /// `files/write`: stages a chunk; the final one commits atomically (FA9). `unsaved` says the
    /// file is open with unsaved edits in an editor (FA14).
    pub fn write(&self, session: &str, principal: &str, handle: &str, chunk: WriteChunk<'_>, unsaved: bool) -> Result<Option<String>, FileError> {
        let workspace = self.workspace()?.to_path_buf();
        let limits = self.limits();
        self.with_session(session, principal, |_, session| {
            let written = session.written;
            let grant = session.granted(handle)?;
            if grant.kind != Kind::File {
                return Err(FileError::NotGranted("this handle is not a file".into()));
            }
            // A `create` right commits once (H5); a document's handle that also has `write` then
            // replaces the file it made, with the version that commit answered.
            let creating = grant.has(Right::Create) && !grant.committed;
            if !creating && !grant.has(Right::Write) {
                if grant.has(Right::Create) {
                    return Err(FileError::AlreadyCommitted);
                }
                return Err(FileError::NotGranted("this handle has no create or write right".into()));
            }
            if chunk.offset != grant.staged {
                return Err(FileError::BadParams(format!("offset is {}, the bytes staged so far", grant.staged)));
            }
            let size = chunk.bytes.len() as u64;
            if grant.written.saturating_add(size) > limits.per_grant || written.saturating_add(size) > limits.per_session {
                return Err(FileError::Quota);
            }
            let mut expected = None;
            if chunk.last && !creating {
                let refused = match chunk.expected {
                    None => Some(FileError::Conflict("the final chunk carries the version it replaces".into())),
                    Some(_) if unsaved => Some(FileError::UnsavedEdits),
                    Some(_) => None,
                };
                if let Some(refused) = refused {
                    // A commit that is refused drops the staged bytes, as one that fails: the next write
                    // starts at 0, and they count no more toward the caps.
                    grant.staging = None;
                    let dropped = std::mem::take(&mut grant.staged);
                    grant.written -= dropped;
                    session.written -= dropped;
                    return Err(refused);
                }
                expected = chunk.expected.map(str::to_owned);
            }
            if grant.staging.is_none() {
                grant.staging = Some(stage(&workspace, &grant.path, grant.own)?);
            }
            if let Some(staging) = grant.staging.as_mut()
                && let Err(error) = staging.file.write_all(chunk.bytes)
            {
                // Part of the chunk may be in the file already (a full disk): drop it all, so the
                // kit's next write, from 0, goes to a new file and never after that part.
                grant.staging = None;
                let dropped = std::mem::take(&mut grant.staged);
                grant.written -= dropped;
                session.written -= dropped;
                return Err(io(error));
            }
            if let Some(staging) = grant.staging.as_mut() {
                staging.passed.take(chunk.bytes);
            }
            grant.staged += size;
            grant.written += size;
            session.written += size;
            if !chunk.last {
                return Ok(None);
            }
            let Some(grant) = session.grants.get_mut(handle) else {
                return Err(FileError::Io);
            };
            let staging = grant.staging.take();
            let staged = std::mem::take(&mut grant.staged);
            let committed = staging
                .ok_or(FileError::Io)
                .and_then(|staging| commit(&workspace, grant, staging, expected.as_deref(), chunk.protects, self.commits.as_deref()));
            let version = match committed {
                Ok(version) => version,
                Err(refused) => {
                    grant.written -= staged;
                    session.written -= staged;
                    return Err(refused);
                }
            };
            if creating {
                grant.committed = true;
            }
            let entry = log_entry(&session.kit, &session.principal, GrantEvent::Commit, grant);
            session.log.push(entry);
            Ok(Some(version))
        })
    }

    /// Grants a handle on the document file a headless kit opens or saves to (`Flow::Document`),
    /// on the kit's formats rather than its `files` lists: `read` and `write` on an existing file,
    /// `create` (with `read` and `write`, for the saves after the first) on a new one. `own` lets
    /// it be one of the host's own hidden files (drafts). Answers the existing grant of the same
    /// file with the same rights, so a file opened twice is one document (section 5).
    pub fn grant_document(&self, session: &str, principal: &str, path: &str, rights: &[Right], own: bool) -> Result<FileStat, FileError> {
        let path = self.confine_as(path, own)?;
        self.with_session(session, principal, |_, session| {
            // A document's handle stays its handle: a new file's handle, once its first save made
            // the file, answers for it as an existing file's would.
            let wants_write = rights.contains(&Right::Write);
            // An export's `create` handle (no `read`) is never shared: each export is a new file.
            let same = |grant: &&Grant| {
                grant.flow == Flow::Document
                    && rights.contains(&Right::Read)
                    && grant.has(Right::Read)
                    && grant.path == path
                    && grant.has(Right::Write) == wants_write
                    && (rights.contains(&Right::Create) || !grant.has(Right::Create) || grant.committed)
            };
            if let Some(existing) = session.grants.values().find(same) {
                return Ok(existing.stat());
            }
            let exists = std::fs::symlink_metadata(&path).is_ok();
            if rights.contains(&Right::Create) == exists {
                return Err(if exists {
                    FileError::Conflict("a file with this name exists; create never replaces one".into())
                } else {
                    unavailable()
                });
            }
            if rights.contains(&Right::Write) && session.read_only {
                return Err(FileError::NotAllowed("a read-only session replaces no file".into()));
            }
            let metadata = std::fs::metadata(&path).ok();
            if exists && !metadata.as_ref().is_some_and(std::fs::Metadata::is_file) {
                return Err(unavailable());
            }
            let grant = Grant {
                version: metadata.as_ref().map(version_of),
                size: metadata.as_ref().map(std::fs::Metadata::len),
                own,
                ..new_grant(Flow::Document, rights.to_vec(), Kind::File, display_name(&path), path.clone(), None)
            };
            Ok(session.add(grant))
        })
    }

    /// `storage.resolve`: a `read` handle on a file the document of handle `document` refers to by
    /// `link`, the path as the document stores it: relative to the document's folder, or from the
    /// workspace with a leading `/`, never outside it or into a hidden folder (E5, H3, LR2). A link
    /// that passes every one of those checks and names nothing is [`FileError::NotFound`]; one that
    /// fails a check is refused the same way whether its target exists or not (FA8).
    pub fn resolve(&self, session: &str, principal: &str, document: &str, link: &str) -> Result<FileStat, FileError> {
        let workspace = self.workspace()?.to_path_buf();
        let folder = self.with_session(session, principal, |_, session| {
            let grant = session.granted(document)?;
            if grant.flow != Flow::Document {
                return Err(FileError::NotGranted("this handle is not a document's".into()));
            }
            Ok(grant.path.parent().and_then(|parent| relative_to(&workspace, parent)).unwrap_or_default())
        })?;
        let relative = resolve_link(&folder, link).ok_or_else(unavailable)?;
        let path = self.look_up(&relative)?.ok_or(FileError::NotFound)?;
        self.with_session(session, principal, |_, session| {
            if let Some(existing) = session.grants.values().find(|grant| grant.flow == Flow::Lent && grant.path == path) {
                return Ok(existing.stat());
            }
            let Some(metadata) = std::fs::metadata(&path).ok().filter(std::fs::Metadata::is_file) else {
                return Err(unavailable());
            };
            let grant = Grant {
                version: Some(version_of(&metadata)),
                size: Some(metadata.len()),
                ..new_grant(Flow::Lent, vec![Right::Read], Kind::File, display_name(&path), path.clone(), None)
            };
            Ok(session.add(grant))
        })
    }

    /// `storage.new` beside the document of handle `document` (`documentId` in the request).
    pub fn create_beside(
        &self,
        session: &str,
        principal: &str,
        suggested_name: &str,
        mime: Option<&str>,
        document: &str,
    ) -> Result<FileStat, FileError> {
        self.with_session(session, principal, |_, session| {
            let parent = session.granted(document)?.path.parent().map(Path::to_path_buf).ok_or(FileError::Io)?;
            let suggested = sanitize_file_name(suggested_name);
            if !session.may_create(&suggested) {
                return Err(FileError::NotAllowed(format!("the kit may not create .{} files", extension_label(&suggested))));
            }
            let name = free_name(session, &parent, &suggested)?;
            let path = parent.join(&name);
            let grant = Grant { mime: mime.map(str::to_owned), ..new_grant(Flow::Create, vec![Right::Create], Kind::File, name, path, Some(parent)) };
            Ok(session.add(grant))
        })
    }

    /// Whether the workspace path `path` names an existing file or folder the kit may reach.
    pub fn exists(&self, path: &str, own: bool) -> bool {
        self.confine_as(path, own).is_ok_and(|path| std::fs::symlink_metadata(path).is_ok())
    }

    /// The workspace path a handle names, for the host itself; the kit never sees it.
    pub fn path_of(&self, session: &str, principal: &str, handle: &str) -> Option<String> {
        let workspace = self.workspace.clone()?;
        let mut sessions = self.sessions();
        let session = sessions.get_mut(session).filter(|found| found.principal == principal)?;
        relative_to(&workspace, &session.grants.get(handle)?.path)
    }

    /// `files/release`: drops handles; an unknown or expired one is not an error.
    pub fn release(&self, session: &str, principal: &str, handles: &[String]) {
        let _ = self.with_session(session, principal, |_, session| {
            for handle in handles {
                if let Some(grant) = session.grants.remove(handle) {
                    session.record(GrantEvent::Release, &grant);
                }
            }
            Ok(())
        });
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let idle = self.limits().idle;
        sessions.retain(|_, session| session.touched.elapsed() <= idle);
        sessions
    }

    /// The one gate of every request on a session and its handles: the session must be open and
    /// the caller's. A check of the caller's kit origin (kit frame isolation) belongs here too.
    fn with_session<T>(&self, id: &str, principal: &str, run: impl FnOnce(&str, &mut Session) -> Result<T, FileError>) -> Result<T, FileError> {
        let mut sessions = self.sessions();
        let session = sessions
            .get_mut(id)
            .filter(|session| session.principal == principal)
            .ok_or_else(|| FileError::NotGranted("this session has ended or is not yours".into()))?;
        session.touched = Instant::now();
        run(id, session)
    }

    /// The absolute path of a workspace path the kit may reach (H3, LR2, FA8): no `..`, no hidden
    /// segment, and, once links are followed, inside the workspace and outside its hidden
    /// folders. A missing file is confined through its folder, which must exist.
    fn confine(&self, path: &str) -> Result<PathBuf, FileError> {
        self.confine_as(path, false)
    }

    /// [`Self::confine`], allowing hidden segments for the host's `own` files.
    fn confine_as(&self, path: &str, own: bool) -> Result<PathBuf, FileError> {
        let workspace = self.workspace()?;
        let absolute = lexical(workspace, path, own)?;
        if std::fs::symlink_metadata(&absolute).is_ok() {
            return reach(workspace, &absolute, own).ok_or_else(unavailable);
        }
        let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
            return Err(unavailable());
        };
        let parent = reach(workspace, parent, own).ok_or_else(unavailable)?;
        if !parent.is_dir() {
            return Err(unavailable());
        }
        Ok(parent.join(name))
    }

    /// A file the kit reads by path (`storage.resolve`): `Some` real path when the workspace path
    /// `path` names an entry the kit may reach ([`Self::confine`]), `None` when it passes every
    /// check and names nothing. Every check runs before the answer can be `None`: no `..`, no
    /// hidden segment (the host's own `.kition/` among them), and the nearest folder that exists,
    /// links followed, inside the workspace and outside its hidden folders; the missing segments
    /// below it are no links. A path that fails a check is refused alike, existing or not (FA8).
    fn look_up(&self, path: &str) -> Result<Option<PathBuf>, FileError> {
        let workspace = self.workspace()?;
        let absolute = lexical(workspace, path, false)?;
        if std::fs::symlink_metadata(&absolute).is_ok() {
            return reach(workspace, &absolute, false).map(Some).ok_or_else(unavailable);
        }
        let folder = absolute.ancestors().skip(1).find(|folder| std::fs::symlink_metadata(folder).is_ok()).ok_or_else(unavailable)?;
        let real = reach(workspace, folder, false).ok_or_else(unavailable)?;
        if !real.is_dir() {
            return Err(unavailable());
        }
        Ok(None)
    }
}

/// `path` (workspace-relative, `/`-separated) under `workspace`, refused unless every segment is a
/// plain name: no `..` or `.`, no hidden segment (unless `own`), no absolute part (H3, LR2). Links
/// are not followed here; [`reach`] does that.
fn lexical(workspace: &Path, path: &str, own: bool) -> Result<PathBuf, FileError> {
    let trimmed = path.trim().trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(unavailable());
    }
    let mut absolute = workspace.to_path_buf();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." || (part.starts_with('.') && !own) || Path::new(part).is_absolute() {
            return Err(unavailable());
        }
        absolute.push(part);
    }
    Ok(absolute)
}

fn new_grant(flow: Flow, rights: Vec<Right>, kind: Kind, name: String, path: PathBuf, folder: Option<PathBuf>) -> Grant {
    Grant {
        handle: String::new(),
        flow,
        rights,
        kind,
        name,
        path,
        folder,
        accept: Vec::new(),
        mime: None,
        version: None,
        size: None,
        known: None,
        committed: false,
        staging: None,
        staged: 0,
        written: 0,
        own: false,
    }
}

/// `link` as a workspace path: relative to `folder` (workspace-relative, `/`-separated), from the
/// workspace with a leading `/`; `..` climbs no higher than the workspace.
fn resolve_link(folder: &str, link: &str) -> Option<String> {
    if link.trim().is_empty() || link.ends_with('/') || link.contains('\\') || link.contains('\0') {
        return None;
    }
    let start = if link.starts_with('/') { "" } else { folder };
    let mut parts: Vec<&str> = Vec::new();
    for part in start.split('/').chain(link.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `prefix` and 128 random bits in hex (FA1).
fn random_id(prefix: &str) -> String {
    format!("{prefix}{}", hex::encode(rand::random::<[u8; 16]>()))
}

/// The real path of `path` when, links followed, it is inside `workspace` and no part of it
/// below the workspace is hidden.
fn still_inside(workspace: &Path, path: &Path) -> Option<PathBuf> {
    reach(workspace, path, false)
}

/// [`still_inside`], allowing hidden parts for the host's `own` files.
fn reach(workspace: &Path, path: &Path, own: bool) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    let inside = real.strip_prefix(workspace).ok()?;
    let hidden = inside.components().any(|part| match part {
        Component::Normal(part) => !own && part.to_string_lossy().starts_with('.'),
        _ => true,
    });
    (!hidden).then_some(real)
}

/// Opens `path` for reading when, links followed, it is inside `workspace` and no part of it
/// below the workspace is hidden (but for the host's `own` files), and answers the file with its
/// real path. A check and an open by path leave a gap a link swapped in between can use, so the
/// path is checked again after the open, and the file opened must be the file at the checked real
/// path (Unix: the same device and inode). A swap in that gap leads the open elsewhere and is
/// refused. What std cannot close: a swap timed into the second check's own gap, between its
/// resolving the path and reading the file there, and a hard link to a file outside the workspace
/// (a hard link is that file, inside).
pub fn open_inside(workspace: &Path, path: &Path, own: bool) -> Option<(File, PathBuf)> {
    let checked = reach(workspace, path, own)?;
    let file = File::open(&checked).ok()?;
    let opened = file.metadata().ok()?;
    let again = reach(workspace, path, own)?;
    let at = std::fs::metadata(&again).ok()?;
    (again == checked && same_file(&opened, &at)).then_some((file, again))
}

#[cfg(unix)]
fn same_file(opened: &std::fs::Metadata, at: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    opened.dev() == at.dev() && opened.ino() == at.ino()
}

/// Without a stable file identity in std, the size, the type and the modification time.
#[cfg(not(unix))]
fn same_file(opened: &std::fs::Metadata, at: &std::fs::Metadata) -> bool {
    opened.len() == at.len() && opened.is_file() == at.is_file() && opened.modified().ok() == at.modified().ok()
}

/// `path` relative to `workspace`, `/`-separated.
fn relative_to(workspace: &Path, path: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = path
        .strip_prefix(workspace)
        .ok()?
        .components()
        .map(|part| match part {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect();
    Some(parts?.join("/"))
}

fn display_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The host's version stamp of a file: its modification time and size.
pub fn version_of(metadata: &std::fs::Metadata) -> String {
    let modified = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map_or(0, |since| since.as_nanos());
    format!("\"{modified}-{}\"", metadata.len())
}

/// The extension of a name, lower case, without the dot; empty when it has none.
pub fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn extension_label(name: &str) -> String {
    let extension = extension_of(name);
    if extension.is_empty() { "(none)".into() } else { extension }
}

fn normalized(list: &[String]) -> Vec<String> {
    list.iter().map(|item| item.trim_start_matches('.').to_ascii_lowercase()).collect()
}

/// A name the host may create (FA15): the last segment only, no control characters or
/// characters the platforms reserve, no leading dot, no trailing dot or space, no reserved
/// device name (`CON`, `NUL` on Windows), at most 255 characters; `Untitled` when nothing is
/// left.
pub fn sanitize_file_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')).collect();
    let mut name = cleaned.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_owned();
    let base_end = name.find('.').unwrap_or(name.len());
    let base = name[..base_end].to_owned();
    let reserved = matches!(base.to_ascii_lowercase().as_str(), "con" | "prn" | "aux" | "nul") || {
        let lower = base.to_ascii_lowercase();
        (lower.starts_with("com") || lower.starts_with("lpt"))
            && lower.len() == 4
            && lower.as_bytes()[3].is_ascii_digit()
            && lower.as_bytes()[3] != b'0'
    };
    if reserved {
        name = format!("{base}_{}", &name[base_end..]);
    }
    if name.chars().count() > 255 {
        let extension = extension_of(&name);
        name = if extension.is_empty() {
            name.chars().take(255).collect()
        } else {
            let keep = 254usize.saturating_sub(extension.chars().count());
            format!("{}.{extension}", name.chars().take(keep).collect::<String>())
        };
    }
    if name.is_empty() { "Untitled".into() } else { name }
}

/// `Report.pdf`, then `Report 2.pdf`, `Report 3.pdf`, …: the first name `taken` says is free (FA7).
pub fn unused_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    let (base, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    (1..10_000).find_map(|number| {
        let candidate = if number == 1 { name.to_owned() } else { format!("{base} {number}{extension}") };
        (!taken(&candidate)).then_some(candidate)
    })
}

/// An unused name in `folder`, skipping names this session's uncommitted creates hold.
fn free_name(session: &Session, folder: &Path, suggested: &str) -> Result<String, FileError> {
    let reserved: Vec<&PathBuf> = session
        .grants
        .values()
        .filter(|grant| grant.kind == Kind::File && grant.has(Right::Create) && !grant.committed)
        .map(|grant| &grant.path)
        .collect();
    unused_name(suggested, |candidate| {
        let path = folder.join(candidate);
        reserved.contains(&&path) || std::fs::symlink_metadata(&path).is_ok()
    })
    .ok_or(FileError::Io)
}

/// A new staging file beside `target`, hidden so no kit reads it.
fn stage(workspace: &Path, target: &Path, own: bool) -> Result<Staging, FileError> {
    let parent = target.parent().ok_or(FileError::Io)?;
    let parent = reach(workspace, parent, own).ok_or_else(unavailable)?;
    scratch(&parent, target).map_err(io)
}

/// A new hidden file in `folder` for the bytes of `target`, with the permissions of the file it
/// replaces: a document only its owner may read is never readable by others, not even meanwhile.
fn scratch(folder: &Path, target: &Path) -> std::io::Result<Staging> {
    // Not made of the target's name: with more letters than that has, it would pass what a disk takes.
    // Kition Desktop's watcher of the folder leaves `.tmp` out.
    let temp = folder.join(format!(".kition-{}.tmp", hex::encode(rand::random::<[u8; 8]>())));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let kept = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let kept = std::fs::metadata(target).ok().map(|metadata| metadata.permissions().mode() & 0o777);
        if let Some(mode) = kept {
            options.mode(mode);
        }
        kept
    };
    // A new file has the permissions its folder gives there.
    #[cfg(not(unix))]
    let _ = target;
    let staging = Staging { file: options.open(&temp)?, temp: Temporary(temp), passed: Passed::default() };
    #[cfg(unix)]
    if let Some(mode) = kept {
        // `open` takes the umask off the mode.
        use std::os::unix::fs::PermissionsExt;
        let made = staging.file.metadata()?.permissions().mode() & 0o777;
        keep_mode(made, mode, |mode| staging.file.set_permissions(std::fs::Permissions::from_mode(mode)))?;
    }
    Ok(staging)
}

/// Gives a new file, `made` with one mode, the mode it has to `keep`. A disk that refuses every
/// change of permissions, as some network and foreign ones do, is only asked when there is one to
/// make; its refusal then stands, for a document is never left readable by more people.
#[cfg(unix)]
fn keep_mode(made: u32, keep: u32, change: impl FnOnce(u32) -> std::io::Result<()>) -> std::io::Result<()> {
    if made == keep { Ok(()) } else { change(keep) }
}

/// Writes `bytes` as the file `target`, whole or not at all: to a hidden file beside it, synced to
/// the disk and then moved into place, so neither a crash nor another write of the same file
/// leaves a part of either. With `new`, a file that is there is never replaced, not even one made
/// meanwhile (`AlreadyExists`).
pub fn write_whole(target: &Path, bytes: &[u8], new: bool) -> std::io::Result<()> {
    write_whole_if(target, bytes, new, || true).map(|_| ())
}

/// [`write_whole`] that asks `still` last, when the bytes are on the disk and only the move into place
/// is left: on `false` the target stays as it is, and there is no answer. Else the file as it was
/// written ([`Staging::settle`]). An error says that the target was not written.
pub fn write_whole_if(target: &Path, bytes: &[u8], new: bool, still: impl FnOnce() -> bool) -> std::io::Result<Option<std::fs::Metadata>> {
    let folder = target.parent().unwrap_or(Path::new("."));
    let mut staging = scratch(folder, target)?;
    staging.file.write_all(bytes)?;
    let (staged, written) = staging.settle()?;
    if !still() {
        return Ok(None);
    }
    if new {
        place_new(staged.as_ref(), target)?
    } else {
        std::fs::rename(&staged, target)?
    }
    sync_folder(folder);
    Ok(Some(written))
}

/// Settles what was written to `file` on its disk. A disk that cannot be asked for that, as a network
/// share under macOS refuses the full sync (ENOTSUP, which has no kind there, or ENOTTY), has what it
/// was given: no reason to fail the save.
fn sync_file(file: &File) -> std::io::Result<()> {
    let refused = |error: &std::io::Error| {
        matches!(error.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput)
            || cfg!(unix) && error.raw_os_error() == Some(25)
            || cfg!(target_vendor = "apple") && error.raw_os_error() == Some(45)
    };
    file.sync_all().or_else(|error| if refused(&error) { Ok(()) } else { Err(error) })
}

/// Keeps a rename in `folder` across a crash, where the system can.
fn sync_folder(folder: &Path) {
    #[cfg(unix)]
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = folder;
}

/// Commits a staged write. A `create` handle's file never replaces one: when its name was taken
/// since it was granted, a `files/create` handle moves on to the next unused name, and any other
/// answers `conflict` (FA7, FA9, H5). A `write` handle replaces the file only while its version
/// is still `expected`. A failed commit drops the staged bytes; the kit writes again from 0.
fn commit(
    workspace: &Path,
    grant: &mut Grant,
    mut staging: Staging,
    expected: Option<&str>,
    protects: bool,
    commits: Option<&dyn Commits>,
) -> Result<String, FileError> {
    let passed = std::mem::take(&mut staging.passed);
    let (staged, written) = staging.settle().map_err(io)?;
    if let Some(expected) = expected {
        let real = grant.reach(workspace).ok_or_else(unavailable)?;
        let as_read = || match grant.version_now(&real, &std::fs::metadata(&real).map_err(io)?) {
            version if version == expected => Ok(()),
            _ => Err(FileError::Conflict("the file changed since the version the kit read".into())),
        };
        as_read()?;
        if let Some(commits) = commits {
            commits.replacing(&real, protects);
            // Keeping the file as it was may copy all of it: another program may have saved it meanwhile.
            as_read()?;
        }
        std::fs::rename(&staged, &real).map_err(io)?;
        let version = finish(grant, &written, passed);
        real.parent().into_iter().for_each(sync_folder);
        if let Some(commits) = commits {
            commits.replaced(&real);
        }
        return Ok(version);
    }
    for _ in 0..8 {
        match place_new(staged.as_ref(), &grant.path) {
            Ok(()) => {
                let version = finish(grant, &written, passed);
                if let Some(commits) = commits {
                    commits.made(&grant.path);
                }
                return Ok(version);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let Some(folder) = grant.folder.clone().filter(|_| grant.flow == Flow::Create) else {
                    return Err(FileError::Conflict("a file with this name exists; create never replaces one".into()));
                };
                let name = unused_name(&grant.name, |candidate| std::fs::symlink_metadata(folder.join(candidate)).is_ok()).ok_or(FileError::Io)?;
                grant.path = folder.join(&name);
                grant.name = name;
            }
            Err(_) => return Err(FileError::Io),
        }
    }
    Err(FileError::Io)
}

/// Moves `temp` to `target` unless `target` exists, in one step: by a hard link, which fails when it does,
/// and where the file system has none (FAT, the usual one of a small memory stick), by the system's move that
/// replaces nothing. Where it has neither (exFAT under macOS), the target is claimed first, then replaced.
fn place_new(temp: &Path, target: &Path) -> std::io::Result<()> {
    // A move by the system's own call takes such a name up to its first zero, which is another file's.
    if target.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(ErrorKind::InvalidInput.into());
    }
    place_new_by(temp, target, |from, to| std::fs::hard_link(from, to), move_new)
}

/// [`place_new`], given how the file system links a file and moves one to a new name.
fn place_new_by(
    temp: &Path,
    target: &Path,
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    move_new: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    match link(temp, target) {
        Ok(()) => {
            let _ = std::fs::remove_file(temp);
            return Ok(());
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error),
        Err(_) => {}
    }
    match move_new(temp, target) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => {}
        moved => return moved,
    }
    OpenOptions::new().write(true).create_new(true).open(target)?;
    std::fs::rename(temp, target).inspect_err(|_| {
        let _ = std::fs::remove_file(target);
    })
}

/// Moves `temp` to the new name `target` by the system's own move that replaces nothing. An error leaves `temp`.
fn move_new(temp: &Path, target: &Path) -> std::io::Result<()> {
    tempfile::TempPath::try_from_path(temp)?.persist_noclobber(target).map_err(|refused| {
        let _ = refused.path.keep();
        refused.error
    })
}

/// The handle is the file as this commit wrote it: `written` before it was moved into place, of the
/// bytes that `passed`.
fn finish(grant: &mut Grant, written: &std::fs::Metadata, passed: Passed) -> String {
    let version = version_of(written);
    grant.known = Some(Known::wrote(written, passed));
    grant.version = Some(version.clone());
    grant.size = Some(written.len());
    version
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitised() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("a\\b\\Report.pdf"), "Report.pdf");
        assert_eq!(sanitize_file_name(".hidden.png"), "hidden.png");
        assert_eq!(sanitize_file_name("CON.txt"), "CON_.txt");
        assert_eq!(sanitize_file_name("com1"), "com1_");
        assert_eq!(sanitize_file_name("trail. "), "trail");
        assert_eq!(sanitize_file_name("a\u{7}b?.pdf"), "ab.pdf");
        assert_eq!(sanitize_file_name("..."), "Untitled");
        let long = format!("{}.pdf", "x".repeat(300));
        let cut = sanitize_file_name(&long);
        assert_eq!(cut.chars().count(), 255);
        assert!(cut.ends_with(".pdf"));
    }

    /// regressions/issue-new-file-without-hard-links: a new file is put in place without replacing one that another
    /// program put there, on a disk without hard links too.
    #[test]
    fn a_new_file_replaces_none_on_a_disk_without_hard_links() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, target) = (dir.path().join(".kition-1.tmp"), dir.path().join("Report.pdf"));
        let none = |_: &Path, _: &Path| Err(ErrorKind::Unsupported.into());
        // The system's move, as a disk with one answers.
        let moves = |from: &Path, to: &Path| match to.exists() {
            true => Err(ErrorKind::AlreadyExists.into()),
            false => std::fs::rename(from, to),
        };
        let staged = || std::fs::write(&temp, "mine").unwrap();
        let read = |file: &Path| std::fs::read_to_string(file).ok();
        for with_move in [true, false] {
            let place = || if with_move { place_new_by(&temp, &target, none, moves) } else { place_new_by(&temp, &target, none, none) };
            staged();
            place().unwrap();
            assert_eq!((read(&target).as_deref(), read(&temp)), (Some("mine"), None), "with a move: {with_move}");
            staged();
            std::fs::write(&target, "theirs").unwrap();
            assert_eq!(place().unwrap_err().kind(), ErrorKind::AlreadyExists, "with a move: {with_move}");
            assert_eq!((read(&target).as_deref(), read(&temp).as_deref()), (Some("theirs"), Some("mine")), "with a move: {with_move}");
            std::fs::remove_file(&target).unwrap();
        }
        // The program puts it there once the link was tried: the move finds it.
        let late = |from: &Path, to: &Path| {
            std::fs::write(to, "theirs").unwrap();
            moves(from, to)
        };
        assert_eq!(place_new_by(&temp, &target, none, late).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!((read(&target).as_deref(), read(&temp).as_deref()), (Some("theirs"), Some("mine")));
    }

    /// The same with the system's own move, which the disks of these systems have: a file that is put there once
    /// the link was tried stays, and a free name is taken.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn a_new_file_is_moved_by_the_system_where_a_disk_has_no_hard_links() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, target) = (dir.path().join(".kition-1.tmp"), dir.path().join("Report.pdf"));
        let read = |file: &Path| std::fs::read_to_string(file).ok();
        std::fs::write(&temp, "mine").unwrap();
        let put_there = |_: &Path, to: &Path| {
            std::fs::write(to, "theirs").unwrap();
            Err(ErrorKind::Unsupported.into())
        };
        assert_eq!(place_new_by(&temp, &target, put_there, move_new).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!((read(&target).as_deref(), read(&temp).as_deref()), (Some("theirs"), Some("mine")));
        std::fs::remove_file(&target).unwrap();
        move_new(&temp, &target).unwrap();
        assert_eq!((read(&target).as_deref(), read(&temp)), (Some("mine"), None));
    }

    /// The system's own move makes no file under the new name first: who looks there meanwhile finds none, or the
    /// whole one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_new_file_is_never_seen_empty_while_the_system_moves_it() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let (temp, target) = (dir.path().join(".kition-1.tmp"), dir.path().join("Report.pdf"));
        let done = AtomicBool::new(false);
        let (moved, seen_empty) = std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let mut empty = false;
                while !done.load(Ordering::Acquire) {
                    empty |= std::fs::metadata(&target).is_ok_and(|file| file.len() == 0);
                }
                empty
            });
            let moved = (0..2_000).try_for_each(|_| {
                std::fs::write(&temp, "mine")?;
                move_new(&temp, &target)?;
                std::fs::remove_file(&target)
            });
            done.store(true, Ordering::Release);
            (moved, watcher.join().unwrap())
        });
        moved.unwrap();
        assert!(!seen_empty);
    }

    /// A name with a zero in it is no name, and the part before the zero is not taken for it.
    #[test]
    fn a_new_file_with_a_zero_in_its_name_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(write_whole(&dir.path().join("report\0.pdf"), b"mine", true).unwrap_err().kind(), ErrorKind::InvalidInput);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// regressions/issue-save-after-full-disk: a chunk the disk took only in part stayed in the
    /// staged file while the count of staged bytes did not grow, so the retry went after that part
    /// and the document was replaced with damaged bytes. The write starts again from 0 instead.
    #[test]
    fn a_chunk_that_fails_is_dropped_with_all_staged_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.grid"), b"before").unwrap();
        let store = GrantStore::new(Some(root.clone()));
        let session = store
            .open_session(SessionRequest {
                kit: "kit.grid",
                principal: "person:local",
                document: None,
                manifest: FilesManifest::default(),
                read_only: false,
            })
            .unwrap();
        let stat = store.grant_document(&session, "person:local", "a.grid", &[Right::Read, Right::Write], false).unwrap();
        let version = stat.version;
        let write = |bytes: &[u8], offset, last| {
            let chunk = WriteChunk { bytes, offset, last, expected: version.as_deref().filter(|_| last), protects: false };
            store.write(&session, "person:local", &stat.handle, chunk, false)
        };
        write(b"one", 0, false).unwrap();
        // The disk refuses the next chunk: the staged file is open for reading only.
        {
            let mut sessions = store.sessions();
            let staging = sessions.get_mut(&session).unwrap().grants.get_mut(&stat.handle).unwrap().staging.as_mut().unwrap();
            staging.file = File::open(&staging.temp).unwrap();
        }
        assert!(matches!(write(b"two", 3, true), Err(FileError::Io)));
        assert_eq!(std::fs::read(root.join("a.grid")).unwrap(), b"before");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "nothing staged is left");
        assert!(matches!(write(b"two", 3, true), Err(FileError::BadParams(_))), "the bytes before it are gone");
        write(b"whole", 0, true).unwrap();
        assert_eq!(std::fs::read(root.join("a.grid")).unwrap(), b"whole");
    }

    /// regressions/issue-refused-save-starts-again: the chunks of a save that was refused for unsaved
    /// edits stayed staged, so the same save sent again from its beginning was refused for good.
    #[test]
    fn a_refused_save_can_be_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.grid"), b"before").unwrap();
        let store = GrantStore::new(Some(root.clone()));
        let request =
            SessionRequest { kit: "kit.grid", principal: "person:local", document: None, manifest: FilesManifest::default(), read_only: false };
        let session = store.open_session(request).unwrap();
        let stat = store.grant_document(&session, "person:local", "a.grid", &[Right::Read, Right::Write], false).unwrap();
        let version = stat.version.unwrap();
        let write = |bytes: &[u8], offset, expected: Option<&str>, unsaved| {
            let chunk = WriteChunk { bytes, offset, last: offset > 0, expected, protects: false };
            store.write(&session, "person:local", &stat.handle, chunk, unsaved)
        };
        // A cap the save fits under once: the chunks that were dropped count no more.
        store.set_limits(GrantLimits { per_grant: 5, per_session: 5, ..GrantLimits::default() });
        for (expected, unsaved) in [(Some(version.as_str()), true), (None, false), (Some("another version"), false)] {
            write(b"wh", 0, None, false).unwrap();
            assert!(matches!(write(b"ole", 2, expected, unsaved), Err(FileError::UnsavedEdits | FileError::Conflict(_))));
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "nothing staged is left");
        }
        assert_eq!(std::fs::read(root.join("a.grid")).unwrap(), b"before");
        write(b"wh", 0, None, false).unwrap();
        write(b"ole", 2, Some(&version), false).unwrap();
        assert_eq!(std::fs::read(root.join("a.grid")).unwrap(), b"whole");
    }

    /// Another program saves the file while the host keeps it as it was, which copies all of it on a
    /// disk without links: the kit's save is refused, as when the file changed before.
    #[test]
    fn a_file_saved_while_its_original_is_kept_is_not_replaced() {
        struct Meanwhile;
        impl Commits for Meanwhile {
            fn replacing(&self, file: &Path, _: bool) {
                std::fs::write(file, b"saved by another program").unwrap();
            }
            fn replaced(&self, _: &Path) {}
            fn made(&self, _: &Path) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.grid"), b"before").unwrap();
        let store = GrantStore::new(Some(root.clone())).with_commits(Arc::new(Meanwhile));
        let request =
            SessionRequest { kit: "kit.grid", principal: "person:local", document: None, manifest: FilesManifest::default(), read_only: false };
        let session = store.open_session(request).unwrap();
        let stat = store.grant_document(&session, "person:local", "a.grid", &[Right::Read, Right::Write], false).unwrap();
        let chunk = WriteChunk { bytes: b"mine", offset: 0, last: true, expected: stat.version.as_deref(), protects: false };
        assert!(matches!(store.write(&session, "person:local", &stat.handle, chunk, false), Err(FileError::Conflict(_))));
        assert_eq!(std::fs::read(root.join("a.grid")).unwrap(), b"saved by another program");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "nothing staged is left");
    }

    /// Another program saves the file just after the kit's save, while the host still settles it: the
    /// save answers its own version, so the kit's next one does not replace what it never saw.
    #[test]
    fn a_save_answers_its_own_version() {
        struct After;
        impl Commits for After {
            fn replacing(&self, _: &Path, _: bool) {}
            fn replaced(&self, file: &Path) {
                std::fs::write(file, b"saved by another program").unwrap();
            }
            fn made(&self, file: &Path) {
                self.replaced(file);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.grid"), b"before").unwrap();
        let store = GrantStore::new(Some(root.clone())).with_commits(Arc::new(After));
        let request =
            SessionRequest { kit: "kit.grid", principal: "person:local", document: None, manifest: FilesManifest::default(), read_only: false };
        let session = store.open_session(request).unwrap();
        let there = store.grant_document(&session, "person:local", "a.grid", &[Right::Read, Right::Write], false).unwrap();
        let new = store.grant_document(&session, "person:local", "b.grid", &[Right::Read, Right::Write, Right::Create], false).unwrap();
        for (handle, version, file) in [(there.handle, there.version, "a.grid"), (new.handle, None, "b.grid")] {
            let write = |expected: Option<&str>| {
                store.write(&session, "person:local", &handle, WriteChunk { bytes: b"mine", offset: 0, last: true, expected, protects: false }, false)
            };
            let answered = write(version.as_deref()).unwrap();
            assert!(matches!(write(answered.as_deref()), Err(FileError::Conflict(_))), "{file}");
            assert_eq!(std::fs::read(root.join(file)).unwrap(), b"saved by another program");
        }
    }

    /// Another program takes the file away the moment the save put it there: the save was made, and
    /// answers what it wrote. It was looked at once more there, and what that failed with was the answer.
    #[cfg(unix)]
    #[test]
    fn a_save_that_was_made_is_no_error() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.grid");
        let stop = AtomicBool::new(false);
        let answers: Vec<_> = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::fs::remove_file(&target);
                }
            });
            let answers = (0..300).map(|_| write_whole_if(&target, b"mine", false, || true)).collect();
            stop.store(true, Ordering::Relaxed);
            answers
        });
        for written in answers {
            assert_eq!(written.unwrap().unwrap().len(), 4);
        }
    }

    /// The staged file is not named after the document: a name a disk just takes can be saved.
    #[test]
    fn a_file_with_the_longest_name_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(format!("{}.grid", "n".repeat(250)));
        write_whole(&target, b"one", true).unwrap();
        write_whole(&target, b"two", false).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"two");
    }

    /// regressions/issue-template-document-mode: some network and foreign disks refuse every change of
    /// permissions, one to the same permissions too.
    #[cfg(unix)]
    #[test]
    fn a_disk_that_refuses_permissions_is_asked_only_for_a_change() {
        let refuse = |_: u32| -> std::io::Result<()> { Err(ErrorKind::PermissionDenied.into()) };
        assert!(keep_mode(0o644, 0o644, refuse).is_ok(), "nothing to change");
        let refused = keep_mode(0o644, 0o600, refuse).map_err(|error| error.kind());
        assert_eq!(refused, Err(ErrorKind::PermissionDenied), "a private document is not written for others to read");
    }

    /// regressions/issue-save-whole: a save goes through a file of its own name, keeps who may read
    /// the document, and a new file never takes the place of one another write made meanwhile.
    #[test]
    fn a_whole_write_keeps_the_permissions_and_a_new_file_replaces_none() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.grid");
        write_whole(&target, b"one", true).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for mode in [0o600, 0o666] {
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();
                write_whole(&target, b"two", false).unwrap();
                assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, mode);
            }
        }
        write_whole(&target, b"two", false).unwrap();
        assert_eq!(write_whole(&target, b"three", true).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"two");

        // Many at once: one of them makes the file, each save is whole, and nothing is left beside it.
        let new = dir.path().join("b.grid");
        let made = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..16u8)
                .map(|byte| {
                    let (new, target) = (&new, &target);
                    scope.spawn(move || {
                        write_whole(target, &vec![byte; 50_000], false).unwrap();
                        write_whole(new, &[byte], true).is_ok()
                    })
                })
                .collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).filter(|made| *made).count()
        });
        assert_eq!(made, 1);
        let saved = std::fs::read(&target).unwrap();
        assert!(saved.len() == 50_000 && saved.iter().all(|byte| *byte == saved[0]));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn unused_names_count_up() {
        let taken = ["Report.pdf", "Report 2.pdf"];
        assert_eq!(unused_name("Report.pdf", |name| taken.contains(&name)).as_deref(), Some("Report 3.pdf"));
        assert_eq!(unused_name("notes", |_| false).as_deref(), Some("notes"));
    }

    /// regressions/issue-link-swap-read: a file was checked (its link followed, inside the
    /// workspace) and then opened by path, so a link swapped in between led the open out of the
    /// workspace. `open_inside` checks again after the open and refuses a file that is not the
    /// one at the checked path: a link flipping between a file inside and one outside, as fast
    /// as a thread can rename it, never lets the outside file be read.
    #[cfg(unix)]
    #[test]
    fn a_link_swapped_between_check_and_open_never_leads_out() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let (workspace, outside) = (base.join("workspace"), base.join("outside"));
        std::fs::create_dir_all(workspace.join("art")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(workspace.join("art/inside.png"), "inside").unwrap();
        std::fs::write(outside.join("secret.png"), "secret").unwrap();
        let link = workspace.join("art/link.png");
        std::os::unix::fs::symlink(workspace.join("art/inside.png"), &link).unwrap();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let flipper = {
            let (stop, art, outside) = (std::sync::Arc::clone(&stop), workspace.join("art"), outside.clone());
            std::thread::spawn(move || {
                let mut turn = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    turn += 1;
                    let target = if turn.is_multiple_of(2) { art.join("inside.png") } else { outside.join("secret.png") };
                    let staged = art.join(format!(".next-{turn}"));
                    if std::os::unix::fs::symlink(&target, &staged).is_ok() {
                        let _ = std::fs::rename(&staged, art.join("link.png"));
                    }
                }
            })
        };
        let (mut opened, mut refused) = (0, 0);
        for _ in 0..20_000 {
            match open_inside(&workspace, &link, false) {
                Some((mut file, real)) => {
                    let mut text = String::new();
                    file.read_to_string(&mut text).unwrap();
                    assert_eq!(text, "inside", "read {} through the link", real.display());
                    opened += 1;
                }
                None => refused += 1,
            }
        }
        stop.store(true, Ordering::Relaxed);
        flipper.join().unwrap();
        assert!(opened > 0 && refused > 0, "the link flipped while it was read: {opened} opened, {refused} refused");
    }

    #[test]
    fn handles_carry_128_random_bits() {
        let handle = random_id(FILE_HANDLE_PREFIX);
        assert!(handle.starts_with("fh_"));
        assert_eq!(handle.len(), 3 + 32);
        assert_ne!(handle, random_id(FILE_HANDLE_PREFIX));
    }
}
