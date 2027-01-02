// Copied from kition-sdk crates/kition-kits/src/manager.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Running kits for the open workspace.
//!
//! A kit starts on first use, headless; it serves previews and the agent (kit editors run in the
//! page, `KitFrame`). Each kit process gets two connections: the `host` connection serves people
//! and answers the kit's `storage.*` from the workspace (Kit Process Protocol, section 5.1, through a
//! grant session of its own, `kition_kit_host::KitFiles`), and an `agent` connection serves agent
//! tools, so the kit itself enforces the agent's role. The kit never sees a path: the manager
//! mints a handle for every file it names to the kit. Kits stop when the manager is dropped, which
//! happens when the runtime restarts for another workspace.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use kition_kit_host::content::Content;
use kition_kit_host::files::{FileStat, FilesManifest, GrantStore, Right};
use kition_kit_host::{ClientError, HOST_PRINCIPAL, HostService, KitClient, KitFiles, KitProcess, LaunchOptions, file_error};
use kition_kit_process_protocol::methods::{self, NotificationMethod, RequestMethod};
use kition_kit_process_protocol::seconds;
use kition_kit_process_protocol::types::*;
use kition_kit_process_protocol::{ErrorReason, PROTOCOL_VERSION};
use serde::Serialize;
use serde_json::{Map, Value};

pub use crate::definitions::{KitAgent, KitDefinition, KitExport, KitSources};

/// The refusal of a new file where one is.
fn taken(path: &str) -> KitError {
    KitError::InvalidPath(format!("`{path}` exists; a new file never replaces one"))
}

/// What [`KitManager::write_file`] may do to its target.
#[derive(Debug, Clone, Copy)]
pub enum FileWrite<'a> {
    /// Saves `document`, the file an editor opened: only that file is replaced, and only while it is
    /// the version `expected` names, when it names one. A save that gives `sha256` (lower-case hex) is
    /// refused too when the file holds other content than that SHA-256's: a program can put other bytes in
    /// the file and set the time it had. Both are asked at two moments, before anything is kept or written
    /// and once the bytes are on the disk and only the move into place is left; what another program puts
    /// there while they are asked the second time, or later, may be replaced.
    /// `protects` says that the bytes open only with a password and that the file may not: it is not
    /// kept as it was then (document-data standard, D21).
    Save { document: &'a str, expected: Option<ExpectedVersion<'a>>, sha256: Option<&'a str>, protects: bool },
    /// Makes a new file (a new document, or an export); an existing file is never replaced.
    New,
}

/// The version of a file an editor read, for its save ([`FileWrite::Save`]).
#[derive(Debug, Clone, Copy)]
pub struct ExpectedVersion<'a> {
    /// The version as the editor holds it.
    pub stamp: &'a str,
    /// How the host that served the file writes a file's version.
    pub of: fn(&std::fs::Metadata) -> String,
}

impl ExpectedVersion<'_> {
    /// Whether a save may replace `file`: it is this version. One that is not there any more was moved
    /// or deleted, and the save does not bring it back unasked.
    fn allows(&self, file: &Path) -> bool {
        std::fs::metadata(file).is_ok_and(|metadata| metadata.is_file() && (self.of)(&metadata) == self.stamp)
    }
}

/// Whether `file` is a file that holds the content of the SHA-256 `sha256`, whatever its size and its time say.
fn holds(file: &Path, sha256: &str) -> bool {
    file.is_file() && kition_resources::file_hash(file).is_ok_and(|(there, _)| there == sha256)
}

/// The optional parameters of [`KitManager::instantiate`] (`KitTemplates 1.0` TI5): the properties
/// to write, whether the template's comments are kept, and the workspace path of a package whose
/// `objects/` give attachment bytes.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct TemplateRequest {
    #[serde(default)]
    pub properties: Option<kition_kit_process_protocol::TemplateProperties>,
    #[serde(default)]
    pub comments: Option<kition_kit_process_protocol::TemplateComments>,
    #[serde(default)]
    pub assets: Option<String>,
}

/// Who is asking: a person in a kit tab or the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    User,
    Agent,
}

/// Why [`KitManager::execute_checked`] failed: the command did not run, or it ran (and changed the
/// document when `changed`) and the document could not be read after it.
#[derive(Debug)]
pub(crate) enum ExecuteFailure {
    NotExecuted(KitError),
    Unread { changed: bool, result: Option<Value>, error: KitError },
}

/// Why [`KitManager::save_checked`] failed: the file was not saved, or it was and the document
/// could not be read after it.
#[derive(Debug)]
pub(crate) enum SaveFailure {
    NotSaved(KitError),
    Unread(KitError),
}

#[derive(Debug, thiserror::Error)]
pub enum KitError {
    #[error("`{0}` is not a known kit")]
    UnknownKit(String),
    #[error("{name} is not installed: its headless executable is not with Kition yet.")]
    NotInstalled { name: &'static str },
    #[error("open a workspace folder first")]
    NoWorkspace,
    #[error("{0}")]
    InvalidPath(String),
    /// A path the person's or the agent's request may not name (KHP A29).
    #[error("{0}")]
    NotAllowed(String),
    #[error("{name} could not start: {detail}")]
    Launch { name: &'static str, detail: String },
    /// The executable is another version of the kit than the manifest of the package it serves
    /// (host rule H11; Kit Process Protocol section 4): a stale build, or another release's.
    #[error(
        "{name} could not start: its executable `{}` is version {reported}, and the kit.json it serves says {manifest} (lock-step, host rule H11). Rebuild the executable from the kit's source at version {manifest}, or install the {name} package whose executable is version {manifest}.",
        executable.display()
    )]
    VersionMismatch { name: &'static str, executable: PathBuf, reported: String, manifest: &'static str },
    #[error("{name} stopped. Open the file again.")]
    Stopped { name: &'static str },
    #[error("{name}: `{method}` exceeded its call deadline; the process was stopped")]
    Timeout { name: &'static str, method: String },
    #[error("{name} exceeded its process memory ceiling and was stopped")]
    MemoryLimit { name: &'static str },
    #[error("the kit call was cancelled")]
    Cancelled,
    #[error("{0}")]
    Unavailable(String),
    /// The document was saved to its file, and the read of it after the save failed with the
    /// error inside, whose kind (a timeout, a stopped kit) is the failure's: the file holds the
    /// save, so it is no failure to retry as if nothing happened.
    #[error("the document was saved to its file, but reading it after the save failed: {0}")]
    Saved(Box<KitError>),
    /// The kit's refusal: its reason, its message, and for `invalid_params` the wrong
    /// parameters (`data.errors`, `{ path, message, expected? }` each). `step` is the step of a
    /// premise plan's request whose own error this is (`data.step`).
    #[error("{message}")]
    Kit { reason: Option<ErrorReason>, message: String, errors: Vec<Value>, step: Option<usize> },
    /// An object-model failure (`model.batch`, `model.describe`): the kit's `data.model`, whose
    /// `code` is a `BatchErrorCode` (`invalid-op`, `not-found`, `invalid-value`, `read-only`,
    /// `command-failed`) and `index` the operation that failed. `step` is the step of a premise
    /// plan's request whose own error this is (`data.step`).
    #[error("{message}")]
    Model { code: String, index: Option<usize>, message: String, step: Option<usize> },
}

/// What the error of a method a kit does not serve starts with ([`KitError::is_missing_method`]).
const NO_METHOD: &str = "method not found";

impl KitError {
    /// Whether the kit has no such method, which is another answer than the refusal of this one call.
    pub(crate) fn is_missing_method(&self) -> bool {
        matches!(self, Self::Kit { message, .. } if message.starts_with(NO_METHOD))
    }

    /// Whether the file opens with a password that was not given, or with another one.
    pub(crate) fn wants_password(&self) -> bool {
        matches!(self, Self::Kit { reason: Some(ErrorReason::PasswordRequired | ErrorReason::PasswordIncorrect), .. })
    }

    /// Whether the kit's process failed the request, not the kit's answer to it: it did not start in
    /// time, stopped, or did not answer. The next request starts it again and may succeed.
    pub(crate) fn unreached(&self) -> bool {
        matches!(self, Self::Launch { .. } | Self::Stopped { .. } | Self::Timeout { .. } | Self::MemoryLimit { .. } | Self::Cancelled)
    }

    pub(crate) fn from_client(kit: &'static KitDefinition, error: ClientError) -> Self {
        match error {
            ClientError::Rpc(error) if error.data.as_ref().and_then(|data| data.get("model")).is_some_and(Value::is_object) => {
                let model = &error.data.as_ref().map_or(Value::Null, |data| data["model"].clone());
                Self::Model {
                    code: model["code"].as_str().unwrap_or("invalid-op").to_owned(),
                    index: model["index"].as_u64().and_then(|index| usize::try_from(index).ok()),
                    message: model["message"].as_str().map_or_else(|| error.message.clone(), str::to_owned),
                    step: error.step(),
                }
            }
            ClientError::Rpc(error) => {
                let detail = error.data.as_ref().and_then(|data| data.get("detail")).and_then(Value::as_str).map(str::to_owned);
                let message = match detail {
                    Some(detail) if !detail.is_empty() => format!("{}: {detail}", error.message),
                    _ => error.message.clone(),
                };
                let unnamed = error.code == kition_kit_process_protocol::RpcError::METHOD_NOT_FOUND && !message.starts_with(NO_METHOD);
                let message = if unnamed { format!("{NO_METHOD}: {message}") } else { message };
                let errors = error.data.as_ref().and_then(|data| data.get("errors")).and_then(Value::as_array).cloned().unwrap_or_default();
                Self::Kit { reason: error.reason(), message, errors, step: error.step() }
            }
            ClientError::Closed | ClientError::Io(_) => Self::Stopped { name: kit.name },
            ClientError::Timeout(method) => Self::Timeout { name: kit.name, method },
            ClientError::MemoryLimit => Self::MemoryLimit { name: kit.name },
            ClientError::Cancelled => Self::Cancelled,
            other => Self::Kit { reason: None, message: other.to_string(), errors: Vec::new(), step: None },
        }
    }
}

/// The error of a request on a document. One that failed, where the kit did not refuse or say that it
/// cannot tell, is noted for the check of a write that asked ([`note_failed`]).
fn request_error(kit: &'static KitDefinition, error: ClientError) -> KitError {
    let failed = match &error {
        ClientError::Rpc(error) => {
            error.code == kition_kit_process_protocol::RpcError::INTERNAL_ERROR
                || matches!(error.reason(), Some(ErrorReason::IoError | ErrorReason::RequestCancelled))
        }
        _ => true,
    };
    let error = KitError::from_client(kit, error);
    if failed {
        note_failed(&error);
    }
    error
}

/// A grant the host's own files refused a kit, as the kit's error with its reason.
fn granted_error(error: &kition_kit_host::files::FileError) -> KitError {
    let error = file_error(error);
    KitError::Kit {
        reason: error.reason(),
        message: error.data.as_ref().and_then(|data| data["detail"].as_str()).unwrap_or(&error.message).to_owned(),
        errors: Vec::new(),
        step: None,
    }
}

/// Notes that a request on a document failed with `error`, for the check of a write that asked
/// ([`crate::tools::guard::request_failed`]).
fn note_failed(error: &KitError) {
    use crate::tools::{ErrorCode, KitToolError};
    crate::tools::guard::request_failed(|| {
        let code = match error {
            KitError::Timeout { .. } => ErrorCode::Timeout,
            KitError::MemoryLimit { .. } => ErrorCode::MemoryLimit,
            KitError::Cancelled => ErrorCode::Cancelled,
            error if error.unreached() => ErrorCode::Unavailable,
            _ => ErrorCode::Failed,
        };
        KitToolError::new(code, error.to_string())
    });
}

/// What a preview asks a kit's `view.screenshot` for (Kit Process Protocol section 7; KHP A39): at most `max_size`
/// pixels on the longer side, at `scale` (the kit's 1 when `None`), of `target` (the whole
/// document when `None`).
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewRequest {
    pub max_size: u32,
    pub scale: Option<f64>,
    pub target: Option<Map<String, Value>>,
}

impl PreviewRequest {
    /// The whole document at the kit's scale 1, within `max_size`.
    pub fn within(max_size: u32) -> Self {
        Self { max_size, scale: None, target: None }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KitStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub extensions: Vec<&'static str>,
    /// Extensions it opens to view only, read-only.
    pub views: Vec<&'static str>,
    /// Extensions this kit can create new documents in.
    pub creates: Vec<&'static str>,
    pub installed: bool,
}

/// A document open in a kit, as Kition shows it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    pub kit_id: &'static str,
    pub document_id: String,
    /// Workspace-relative, `/`-separated; `None` until the document is saved.
    pub path: Option<String>,
    pub title: String,
    pub format: String,
    pub read_only: bool,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The file changed under unsaved edits: the next save fails `file_conflict`; reload or save
    /// elsewhere (Kit Process Protocol section 5).
    pub conflict: bool,
    /// The file opens only with a password, so nothing is kept beside it (document data D21).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub encrypted: bool,
    /// Increments whenever the kit reports a change, so views know when to refresh.
    pub version: u64,
    pub summary: String,
    /// Kit-defined structure from `view.describe`, for example layers.
    pub details: Map<String, Value>,
    /// What a save did not keep and the person or agent should know: the document's comments not
    /// kept beside its file in the workspace's document data (another app holding the store
    /// included). Only a save's answer has any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandView {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub group: String,
    /// JSON Schema for the command's params, as the kit's `command.list` gives it.
    pub params: Value,
    /// JSON Schema for what the command answers (KHP A1 `output.schema`), when the kit gives one.
    pub output: Option<Value>,
    pub mutates: bool,
    pub enabled: bool,
    pub menu: Vec<String>,
    pub shortcut: Option<String>,
    /// The query matched no command, and this is one of the closest by spelling.
    pub closest: bool,
    /// The command has every word of the query (a ranked search also answers commands that have
    /// some of them; counting those as matches said "310 commands match `layer timing`").
    pub all_words: bool,
    /// The command's keywords the query named (at most eight): what it was found by when its
    /// title does not say, for example `Gradient Ramp` for `effect.apply`.
    pub matched: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteView {
    pub changed: bool,
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<DocumentView>,
}

type Versions = Arc<Mutex<HashMap<String, u64>>>;

#[derive(Clone)]
struct DocumentRoute {
    kit: &'static KitDefinition,
    slot: String,
    path: Option<String>,
}

type Routes = Arc<Mutex<HashMap<String, DocumentRoute>>>;

/// One kit process, its two connections, and the files its host connection serves it.
pub(crate) struct RunningKit {
    pub(crate) process: Arc<tokio::sync::Mutex<KitProcess>>,
    pub(crate) host: Arc<KitClient>,
    pub(crate) agent: Arc<KitClient>,
    files: Arc<KitFiles>,
    /// The manager's ([`KitManager::held_data`]): the comments a save did not keep.
    data: Arc<crate::document_data::Held>,
    versions: Versions,
    limits: crate::control::Limits,
    definition: &'static KitDefinition,
    slot: String,
    path: Option<String>,
    /// It runs a program lent for a review ([`KitManager::reviewing`]), and serves reviews alone.
    lent: bool,
    namespace: String,
    /// Public manager ids to this process's wire ids. Kit ids are process-local.
    document_ids: Mutex<HashMap<String, String>>,
    /// The documents with changes their files do not hold, by the process's wire ids.
    unsaved: Mutex<HashSet<String>>,
    routes: Routes,
    activity: Arc<Mutex<crate::control::Activity>>,
    memory_reported: AtomicBool,
    saves: tokio::sync::broadcast::Sender<SavedFile>,
    /// The kit takes the agent's own name with its commands (`command.agentLabel`).
    agent_labels: bool,
    /// The kit lists the feature `template.instantiate` (`KitTemplates 1.0`): only then is it sent
    /// (host rule H19: a host reads the feature and never probes by calling).
    templates: bool,
    /// The kit lists the feature `file.takeOutput`: it hands over the files its commands answer.
    outputs: bool,
}

/// What a document of a process holds that [`KitManager::save_dirty`] could not save.
enum Unsaved {
    /// Its edits, and why.
    Work(ClientError),
    /// Its comments, whose file is saved, and why.
    Comments(String),
}

/// How long a host that stops waits for the calls that run, all of them together: as long as for a kit
/// to exit.
const TURNS: std::time::Duration = kition_kit_process_protocol::launch::SHUTDOWN_TIMEOUT;

struct InFlight<'a> {
    kit: &'a RunningKit,
    complete: bool,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        // A process that holds unsaved work of earlier calls goes on: it ends the request in its own time.
        if !self.complete && !self.kit.held_work() {
            self.kit.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
            let process = Arc::clone(&self.kit.process);
            tokio::spawn(async move {
                // KitClient's dropped request sends $/cancelRequest within this bound first.
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                process.lock().await.kill().await;
            });
        }
    }
}

impl RunningKit {
    /// Whether the process held work of earlier calls that is nowhere else when the running call came
    /// to it (edits no file holds, comments a save did not keep): stopping it would lose more than what
    /// this call did.
    fn held_work(&self) -> bool {
        let unsaved = || !self.unsaved.lock().unwrap_or_else(PoisonError::into_inner).is_empty();
        crate::control::Operation::found_unsaved(&self.namespace, || unsaved() || self.data.pending_in(&self.namespace))
    }

    /// What `method` on the document `id` (as the process names it), which answered `answer`, leaves
    /// unsaved in it. A document without a file is a draft, stored after each call that edits it.
    fn note_unsaved(&self, method: &str, id: Option<&str>, edits: bool, answer: &Value) {
        let id = id.or_else(|| answer["documentId"].as_str());
        let Some(id) = id.filter(|id| self.files.handle_of(id).is_some()) else { return };
        let unsaved = match method {
            "command.execute" if answer["result"]["closed"] == true => false,
            "command.execute" if answer["changed"] == true => true,
            "model.batch" if edits => true,
            "file.save" | "file.saveAs" | "file.close" => false,
            "file.open" | "file.reload" => answer["dirty"] == true,
            _ => return,
        };
        let mut documents = self.unsaved.lock().unwrap_or_else(PoisonError::into_inner);
        if unsaved {
            documents.insert(id.to_owned());
        } else {
            documents.remove(id);
        }
    }

    /// The running call uses this process, said before each request, so before the first one whatever
    /// path the call takes to it. When a cancellation comes, the process is stopped, unless it held work
    /// of earlier calls ([`RunningKit::held_work`]).
    fn observe_call(&self) {
        if self.held_work() {
            kition_kit_host::client::RequestControl::go_on();
            return;
        }
        let activity = Arc::clone(&self.activity);
        let process = Arc::clone(&self.process);
        kition_kit_host::client::RequestControl::on_abort(
            self.namespace.clone(),
            Arc::new(move || {
                activity.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
                let process = Arc::clone(&process);
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    process.lock().await.kill().await;
                })
            }),
        );
    }

    pub(crate) async fn request(&self, caller: Caller, method: &str, params: Value) -> Result<Value, ClientError> {
        {
            let mut activity = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
            if activity.stopped {
                return Err(ClientError::Closed);
            }
            activity.active += 1;
        }
        let _lease = crate::control::Lease(&self.activity);
        let mut flight = InFlight { kit: self, complete: false };
        let result = self.exchange(caller, method, params).await;
        flight.complete = true;
        result
    }

    async fn exchange(&self, caller: Caller, method: &str, params: Value) -> Result<Value, ClientError> {
        self.observe_call();
        let mut params = params;
        if let Some(id) = params.get("documentId").and_then(Value::as_str) {
            params["documentId"] = Value::String(self.wire_id(id));
        }
        let document = params.get("documentId").and_then(Value::as_str).map(str::to_owned);
        let edits = params.get("ops").and_then(Value::as_array).is_some_and(|ops| !ops.is_empty());
        // Includes waiting for the socket writer and writing the frame, not only the response.
        let result = self.client(caller).request(method, params, Some(self.limits.deadline(method))).await;
        {
            let mut process = self.process.lock().await;
            if process.memory_exceeded() {
                self.memory_reported.store(true, Ordering::Relaxed);
                self.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
                process.kill().await;
                return Err(ClientError::MemoryLimit);
            }
            if process.memory_monitor_failed() {
                self.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
                process.kill().await;
                return Err(ClientError::MemoryMonitor);
            }
        }
        match result {
            Ok(mut answer) => {
                self.note_unsaved(method, document.as_deref(), edits, &answer);
                if matches!(method, "file.open" | "file.reload" | "model.open") {
                    self.name_document(&mut answer, method == "file.open");
                } else if method == "file.list"
                    && let Some(documents) = answer.get_mut("documents").and_then(Value::as_array_mut)
                {
                    for document in documents {
                        self.name_document(document, false);
                    }
                }
                Ok(answer)
            }
            Err(error) => {
                if error.is_fatal() || matches!(error, ClientError::Cancelled) {
                    self.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
                    self.process.lock().await.kill().await;
                }
                Err(error)
            }
        }
    }

    fn wire_id(&self, id: &str) -> String {
        self.document_ids.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned().unwrap_or_else(|| id.to_owned())
    }

    /// The name under which its calls take their turns: the file it was started for.
    fn key(&self) -> String {
        self.path.clone().unwrap_or_else(|| self.slot.clone())
    }

    /// The document `id` as this process holds it (`document_data::Held` keys a session by it).
    pub(crate) fn incarnation(&self, id: &str) -> crate::document_data::Incarnation {
        crate::document_data::Incarnation { namespace: self.namespace.clone(), wire: self.wire_id(id) }
    }

    fn name_document(&self, answer: &mut Value, file: bool) {
        let Some(wire) = answer.get("documentId").and_then(Value::as_str).map(str::to_owned) else { return };
        let mut ids = self.document_ids.lock().unwrap_or_else(PoisonError::into_inner);
        let mut routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        let id = ids.iter().find(|(_, raw)| **raw == wire).map(|(id, _)| id.clone()).unwrap_or_else(|| {
            // A file slot has one main document. Preserve its public id across reclaim/restart.
            let previous =
                file.then(|| routes.iter().find(|(_, route)| route.slot == self.slot && route.path.is_some()).map(|(id, _)| id.clone())).flatten();
            previous.filter(|id| !ids.contains_key(id)).unwrap_or_else(|| format!("{}:{wire}", self.namespace))
        });
        ids.insert(id.clone(), wire);
        routes.entry(id.clone()).or_insert_with(|| DocumentRoute {
            kit: self.definition,
            slot: self.slot.clone(),
            path: if file { self.path.clone() } else { None },
        });
        answer["documentId"] = Value::String(id);
    }

    pub(crate) async fn call<M: RequestMethod>(&self, caller: Caller, params: &M::Params) -> Result<M::Result, ClientError> {
        let answer = self.request(caller, M::NAME, serde_json::to_value(params)?).await?;
        Ok(serde_json::from_value(answer)?)
    }

    pub(crate) fn client(&self, caller: Caller) -> &KitClient {
        match caller {
            Caller::User => &self.host,
            Caller::Agent => &self.agent,
        }
    }

    fn version(&self, document_id: &str) -> u64 {
        self.versions.lock().unwrap_or_else(PoisonError::into_inner).get(&self.wire_id(document_id)).copied().unwrap_or(0)
    }

    /// The workspace path of the open document `document_id`, from the handle it was opened with.
    fn path_of(&self, document_id: &str) -> Option<String> {
        self.files.path_of(&self.files.handle_of(&self.wire_id(document_id))?)
    }

    pub(crate) async fn stop(&self) {
        self.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped = true;
        let limit = kition_kit_process_protocol::launch::SHUTDOWN_TIMEOUT.min(self.limits.call_timeout);
        let graceful = async {
            let _ = self.host.request("kit.shutdown", serde_json::json!({}), Some(limit)).await;
            self.process.lock().await.wait_for_exit(limit).await
        };
        if !matches!(tokio::time::timeout(limit, graceful).await, Ok(Some(_))) {
            self.process.lock().await.kill().await;
        }
    }
}

/// The fields of an object model's types that hold times, by type ([`seconds::timed_fields`]).
pub(crate) type TimedFields = HashMap<String, Map<String, Value>>;

/// A kit's object model as `model.describe` answered it, and what is worked out from it once.
struct Described {
    model: Value,
    timed: OnceLock<Arc<TimedFields>>,
}

pub(crate) struct Inner {
    workspace: Option<PathBuf>,
    /// Known kits and their executables, when installed. Kits are added while serving when a
    /// [`crate::supply::KitSupply`] installs one ([`KitManager::add`]).
    kits: RwLock<Vec<(&'static KitDefinition, Option<PathBuf>)>>,
    /// Where kits that are not installed yet come from, when the program has such a place
    /// (`kition mcp` with its kit store).
    supply: OnceLock<Arc<dyn crate::supply::KitSupply>>,
    running: tokio::sync::Mutex<HashMap<String, Arc<RunningKit>>>,
    /// The processes of the programs lent to reviews ([`KitManager::reviewing`]), by slot: only a review
    /// finds them ([`KitManager::processes`]).
    lent: tokio::sync::Mutex<HashMap<String, Arc<RunningKit>>>,
    launches: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    routes: Routes,
    pub(crate) documents: crate::control::Documents,
    /// Kit editors open in the renderer, for the agent (`bridge.rs`).
    bridge: Arc<crate::bridge::Bridge>,
    /// Each kit's object model as `model.describe` last answered it (the kit's schema, which is
    /// the same for all its documents): the agent's `<prefix>_query` and `<prefix>_batch`
    /// argument schemas are generated from it.
    described: Mutex<HashMap<&'static str, Arc<Described>>>,
    /// Whether an agent's draft of a file no editor has open lives headless (`drafts.rs`):
    /// `kition-kits-mcp` turns it on; Kition keeps drafts in the person's open editor.
    headless_drafts: AtomicBool,
    /// Whether the host shows kits in editors whose documents the agent reaches through the Kit AI
    /// bridge (Kition Desktop): a kit without its headless executable still offers the agent the
    /// tools that run on an open editor ([`KitManager::with_editors`]).
    editors: AtomicBool,
    /// The host's tool that opens a workspace file in its editor ([`KitManager::with_opener`]).
    opener: std::sync::OnceLock<String>,
    /// Opens a workspace file out of the person's sight ([`KitManager::with_unseen_opener`]).
    unseen_opener: std::sync::OnceLock<OpenUnseen>,
    /// Which files no agent may have a kit open ([`KitManager::with_refused_files`]).
    refused_files: std::sync::OnceLock<RefuseFile>,
    /// Finds the program that a review of a draft runs ([`KitManager::with_review_programs`]).
    review_programs: std::sync::OnceLock<FindProgram>,
    /// How many reviews run now with a lent program, by kit id ([`KitManager::reviewing`]).
    reviews: Mutex<HashMap<&'static str, usize>>,
    /// Whether kits run under the platform's sandbox (`kition_kit_host::sandbox`, host H14):
    /// `kition-kits-mcp --sandbox` and `kition-kits serve --sandbox` turn it on.
    sandbox: AtomicBool,
    /// The fonts the headless kits are lent (`fonts`, Kit Process Protocol section 5.1a); none
    /// unless the program lends the machine's ([`KitManager::with_fonts`]).
    fonts: Mutex<Option<Arc<dyn kition_kit_host::FontSource>>>,
    /// Gets the files the kits' locks list ([`KitManager::with_resources`]).
    resources: Mutex<Option<kition_resources::Fetches>>,
    limits: Mutex<crate::control::Limits>,
    /// The headless kits' draft documents, by workspace path.
    pub(crate) draft_documents: tokio::sync::Mutex<HashMap<String, crate::drafts::HeldDraft>>,
    /// The workspace's document data (`.kition/data/`), where the drafts and the headless
    /// documents' comments parts are kept (`document_data.rs`).
    store: Option<kition_document_store::DocumentStore>,
    /// Keeps a person's file as it was before a save replaces it.
    originals: Option<Arc<crate::originals::Keeper>>,
    /// The workspace paths whose stored document data did not read this session.
    held_data: Arc<crate::document_data::Held>,
    /// The passwords of encrypted files, in memory only.
    passwords: Mutex<Passwords>,
    /// The store's writer lock this process holds for its whole life (`kition serve`'s editor
    /// pages), which the headless documents' writes use too ([`KitManager::share_store_lock`]).
    store_lock: OnceLock<Arc<kition_document_store::StoreLock>>,
    /// Done once an older Kition's store was looked for ([`KitManager::document_store`]).
    older_store: std::sync::Once,
    /// The file grants kits hold (`kition_kit_host::files`, KitFiles 1.1): the editor pages'
    /// sessions and each headless kit's.
    grants: Arc<GrantStore>,
    /// Every headless save of a workspace file, for whoever follows file edits (the host table
    /// client's triggers).
    saves: tokio::sync::broadcast::Sender<SavedFile>,
    /// Each document's journal of changes: its revisions, shared by every agent connection.
    pub(crate) journals: Arc<crate::tools::journal::Journals>,
    pub(crate) history: Arc<crate::tools::history::Cache>,
    /// Each kit document's derived values as this server last read them.
    pub(crate) derived: crate::tools::derived::Cache,
    /// The last whole read of each kit document.
    pub(crate) reads: crate::tools::reads::Reads,
}

/// A headless document saved to its workspace file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedFile {
    pub kit_id: &'static str,
    /// Workspace-relative, `/`-separated.
    pub path: String,
    /// The headless document, still open after the save.
    pub document_id: String,
}

/// The environment variable that gives a program running kits the password of the encrypted files it
/// opens ([`KitManager::with_password`]): read from the program's own environment, never passed on
/// to a kit's process.
pub const PASSWORD_VARIABLE: &str = "KITION_DOCUMENT_PASSWORD";

/// The passwords a kit is sent when an encrypted file asks for one ([`KitManager::open_handle`]).
#[derive(Default)]
struct Passwords {
    /// Tried on every encrypted file without one of its own.
    any: Option<Password>,
    /// By workspace path: what the file was opened with ([`KitManager::open_with_password`]).
    files: HashMap<String, Password>,
}

/// The kits of one workspace. Cheap to clone.
#[derive(Clone)]
pub struct KitManager {
    pub(crate) inner: Arc<Inner>,
}

/// Opens the workspace file of a path in an editor the person does not see, and answers whether an editor has
/// it now ([`KitManager::with_unseen_opener`]).
pub type OpenUnseen = Arc<dyn Fn(String) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> + Send + Sync>;

/// Why no kit may be given the file at this path as it is, for the agent to be told; `None` for a file a
/// kit opens ([`KitManager::with_refused_files`]).
pub type RefuseFile = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// Finds the program of the kit with this id on the person's computer.
pub type FindProgram = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

tokio::task_local! {
    /// The kit whose program the running review of a draft was lent, and that program
    /// ([`KitManager::reviewing`]).
    static LENT: (&'static str, PathBuf);
}

/// The program the running review was lent of the kit `kit_id`; `None` outside a review.
fn lent_program(kit_id: &str) -> Option<PathBuf> {
    LENT.try_with(|(kit, program)| (*kit == kit_id).then(|| program.clone())).ok().flatten()
}

/// Whether this call is a review that runs with a lent program.
fn in_review() -> bool {
    LENT.try_with(|_| ()).is_ok()
}

/// A review that runs with a lent program, counted while it does.
struct Review<'a> {
    kits: &'a KitManager,
    kit: &'static str,
}

impl Drop for Review<'_> {
    fn drop(&mut self) {
        if let Some(reviews) = self.kits.inner.reviews.lock().unwrap_or_else(PoisonError::into_inner).get_mut(self.kit) {
            *reviews -= 1;
        }
    }
}

impl KitManager {
    /// The kits `sources` declare, for `workspace` (`definitions.rs`).
    pub fn discover(workspace: Option<PathBuf>, sources: &KitSources) -> Self {
        Self::new(workspace, crate::definitions::discover(sources))
    }

    pub fn new(workspace: Option<PathBuf>, kits: Vec<(&'static KitDefinition, Option<PathBuf>)>) -> Self {
        crate::definitions::register(kits.iter().map(|(kit, _)| kit));
        let workspace = workspace.map(|dir| std::fs::canonicalize(&dir).unwrap_or(dir));
        let originals = workspace.as_deref().map(|workspace| Arc::new(crate::originals::Keeper::new(workspace)));
        let mut grants = GrantStore::new(workspace.clone());
        if let Some(originals) = &originals {
            grants = grants.with_commits(Arc::clone(originals) as Arc<dyn kition_kit_host::files::Commits>);
        }
        Self {
            inner: Arc::new(Inner {
                grants: Arc::new(grants),
                originals,
                store: workspace.clone().map(kition_document_store::DocumentStore::new),
                held_data: Arc::default(),
                passwords: Mutex::new(Passwords {
                    any: std::env::var(PASSWORD_VARIABLE).ok().filter(|password| !password.is_empty()).map(Password::new),
                    files: HashMap::new(),
                }),
                store_lock: OnceLock::new(),
                older_store: std::sync::Once::new(),
                workspace,
                kits: RwLock::new(kits),
                supply: OnceLock::new(),
                running: tokio::sync::Mutex::new(HashMap::new()),
                lent: tokio::sync::Mutex::new(HashMap::new()),
                launches: Mutex::default(),
                routes: Arc::default(),
                documents: crate::control::Documents::default(),
                bridge: Arc::default(),
                described: Mutex::default(),
                headless_drafts: AtomicBool::new(false),
                editors: AtomicBool::new(false),
                opener: std::sync::OnceLock::new(),
                unseen_opener: std::sync::OnceLock::new(),
                refused_files: std::sync::OnceLock::new(),
                review_programs: std::sync::OnceLock::new(),
                reviews: Mutex::default(),
                sandbox: AtomicBool::new(false),
                fonts: Mutex::new(None),
                resources: Mutex::new(None),
                limits: Mutex::new(crate::control::Limits::default()),
                draft_documents: tokio::sync::Mutex::default(),
                saves: tokio::sync::broadcast::channel(256).0,
                journals: Arc::default(),
                history: Arc::default(),
                derived: crate::tools::derived::Cache::default(),
                reads: crate::tools::reads::Reads::default(),
            }),
        }
    }

    /// Keeps an agent's drafts of files no editor has open in the headless kits, stored in the
    /// file's document data, `.kition/data/<fileId>/drafts/` (`drafts.rs`), instead of refusing them.
    #[must_use]
    pub fn with_headless_drafts(self) -> Self {
        self.inner.headless_drafts.store(true, Ordering::Relaxed);
        self
    }

    /// Opens encrypted files with `password`, instead of the one in [`PASSWORD_VARIABLE`]. It is kept
    /// in this process's memory only, and sent to a kit only for a file that asks for one.
    #[must_use]
    pub fn with_password(self, password: &str) -> Self {
        self.passwords().any = Some(Password::new(password));
        self
    }

    fn passwords(&self) -> std::sync::MutexGuard<'_, Passwords> {
        self.inner.passwords.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says the host shows every kit it knows in an editor (Kition Desktop ships each kit's editor
    /// package): the agent's tools of a kit whose headless executable is not here are offered too,
    /// those that run on a file open in its editor through the Kit AI bridge (`tools::installed`);
    /// such a call on a file no editor has open answers that the file must be open in its editor.
    /// A host without a renderer (`kition mcp`, `kition-kits serve`) does not set it.
    #[must_use]
    pub fn with_editors(self) -> Self {
        self.inner.editors.store(true, Ordering::Relaxed);
        self
    }

    /// Whether the host shows kits in editors ([`KitManager::with_editors`]).
    pub fn editors(&self) -> bool {
        self.inner.editors.load(Ordering::Relaxed)
    }

    /// Names the host's own tool that opens a workspace file in its kit's editor (Kition Desktop's
    /// `show_document`, which takes `path`): a call on a file no editor has open then tells the
    /// agent to call it, instead of asking the person to open the file. Set once; a later call
    /// keeps the first name.
    #[must_use]
    pub fn with_opener(self, tool: &str) -> Self {
        let _ = self.inner.opener.set(tool.to_owned());
        self
    }

    /// The host's tool that opens a file in its editor ([`KitManager::with_opener`]).
    pub fn opener(&self) -> Option<&str> {
        self.inner.opener.get().map(String::as_str)
    }

    /// Opens the file of a call that no editor has open, in an editor the person does not see, so the call
    /// runs there: an agent that only reads a file changes nothing in the person's window. Set once; a later
    /// call keeps the first. Without one, or when it answers `false`, the call is refused (`not-open`).
    #[must_use]
    pub fn with_unseen_opener(self, open: OpenUnseen) -> Self {
        let _ = self.inner.unseen_opener.set(open);
        self
    }

    /// Opens `path` out of the person's sight ([`KitManager::with_unseen_opener`]): whether an editor has it.
    pub(crate) async fn open_unseen(&self, path: &str) -> bool {
        match self.inner.unseen_opener.get() {
            Some(open) => open(path.to_owned()).await,
            None => false,
        }
    }

    /// Names the files an agent never has opened, which only the host can tell from those a kit opens: one that a
    /// person has to open first, for the host to make today's file of it. An agent's call on one that no editor has
    /// open is refused with what `refuse` answers, before a kit's program or an editor is asked for anything; so is
    /// one that reads it from the disk for something else, open or not: as the template of a new document or its
    /// attachments, the picture a new photo is made of, or a source of Motion's media tool. A file that a command's
    /// own parameter names is not asked about. A host that cannot tell answers so: that is a refusal too. Set once;
    /// a later call keeps the first.
    #[must_use]
    pub fn with_refused_files(self, refuse: RefuseFile) -> Self {
        let _ = self.inner.refused_files.set(refuse);
        self
    }

    /// Why no agent may have `path` opened ([`KitManager::with_refused_files`]), for the host's own ways to open a
    /// file for one; `None` when it may, and for a file that is not there.
    #[must_use]
    pub fn refused_file(&self, path: &str) -> Option<String> {
        let refuse = self.inner.refused_files.get()?;
        let file = self.resolve(path).ok().filter(|file| file.is_file())?;
        refuse(&file)
    }

    /// Refuses `path` to an agent when the host does ([`KitManager::refused_file`]).
    pub(crate) fn refuse_to_agent(&self, path: &str) -> Result<(), KitError> {
        match self.refused_file(path) {
            Some(why) => Err(KitError::Kit {
                reason: Some(ErrorReason::UnsupportedFormat),
                message: format!("`{path}`: {why}."),
                errors: Vec::new(),
                step: None,
            }),
            None => Ok(()),
        }
    }

    /// Names where the program of a kit is that has none here, for a host that shows kits in editors and
    /// brings no program (Kition Desktop). The kit makes both sides of a draft's comparison, so a review
    /// ([`crate::drafts::compare`], [`crate::drafts::merge`]) runs the program that `find` names. Nothing else does:
    /// the agent's tools go by [`KitManager::has_executable`] and the open editors. Set once.
    #[must_use]
    pub fn with_review_programs(self, find: FindProgram) -> Self {
        let _ = self.inner.review_programs.set(find);
        self
    }

    /// Runs `review` with the program the host finds of `kit`, when the kit has none here. The kit runs it
    /// for reviews alone: any other call is answered as without it, also while it runs. It ends after the
    /// last review ([`KitManager::reclaim`]); one of the same file that starts before that runs in the
    /// process there is, whatever the host finds by then.
    pub(crate) async fn reviewing<F: std::future::Future>(&self, kit: &'static KitDefinition, review: F) -> F::Output {
        let review = Box::pin(review);
        let program = if self.has_executable(kit.id) { None } else { self.inner.review_programs.get().and_then(|find| find(kit.id)) };
        let Some(program) = program else { return review.await };
        *self.inner.reviews.lock().unwrap_or_else(PoisonError::into_inner).entry(kit.id).or_default() += 1;
        let _counted = Review { kits: self, kit: kit.id };
        LENT.scope((kit.id, program), review).await
    }

    /// Whether the headless executable of the kit `kit_id` is here (its [`KitStatus::installed`]).
    pub fn has_executable(&self, kit_id: &str) -> bool {
        self.kits().iter().any(|(kit, binary)| kit.id == kit_id && binary.as_deref().is_some_and(Path::is_file))
    }

    /// Keeps at most `entries` journal entries and `objects` objects of their change sets per
    /// document; a `basis` older than what is kept is answered as unknown.
    #[must_use]
    pub fn with_journal_limits(self, entries: usize, objects: usize) -> Self {
        self.inner.journals.set_limits(entries, objects);
        self
    }

    /// Bounds retained historical bytes per document (default 64 MiB). Evicted bytes
    /// are explicitly unavailable even while their basis remains in the journal.
    #[must_use]
    pub fn with_history_blob_limit(self, bytes: usize) -> Self {
        self.inner.history.set_limit(bytes);
        self
    }

    /// Runs every kit this manager starts from now on under the platform's sandbox
    /// (`kition_kit_host::sandbox`; host H14): it reads the platform's files and its package, keeps
    /// its state in its private folder, and reaches no other file and no network; its documents
    /// reach it as handles. A platform without the sandbox refuses to start a kit
    /// ([`KitError::Launch`]); it never runs one unconfined. Off by default for now; meant to
    /// become the default.
    #[must_use]
    pub fn with_sandbox(self) -> Self {
        self.inner.sandbox.store(true, Ordering::Relaxed);
        self
    }

    /// Lends the fonts of `source` to every headless kit it starts from now on (engine contract
    /// E9b): a program on a person's machine lends the fonts installed there
    /// ([`kition_kit_host::SystemFonts`]), so a document is laid out with the fonts it names.
    /// The editor pages it serves must be lent the same fonts (KHP A26).
    pub fn with_fonts(self, source: Arc<dyn kition_kit_host::FontSource>) -> Self {
        *self.inner.fonts.lock().unwrap_or_else(PoisonError::into_inner) = Some(source);
        self
    }

    /// Gets every headless kit it starts from now on the files its `resources.lock.json` lists, with
    /// `fetches`, which keeps them once for all kits (docs/standards/kit-resources.md).
    pub fn with_resources(self, fetches: kition_resources::Fetches) -> Self {
        *self.inner.resources.lock().unwrap_or_else(PoisonError::into_inner) = Some(fetches);
        self
    }

    /// What the kit whose executable is `binary` may ask for, if its package has a lock and the host
    /// gets such files.
    fn resources_of(&self, binary: &Path) -> Result<Option<kition_kit_host::KitResources>, String> {
        let Some(fetches) = self.inner.resources.lock().unwrap_or_else(PoisonError::into_inner).clone() else { return Ok(None) };
        kition_kit_host::KitResources::of(binary, &fetches)
    }

    /// The fonts the kits are lent, if any ([`KitManager::with_fonts`]).
    pub fn fonts(&self) -> Option<Arc<dyn kition_kit_host::FontSource>> {
        self.inner.fonts.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Installs kits that are not installed yet from `supply` when the agent names a file they
    /// open (`kition mcp`, `mcp.rs`).
    #[must_use]
    pub fn with_supply(self, supply: Arc<dyn crate::supply::KitSupply>) -> Self {
        let _ = self.inner.supply.set(supply);
        self
    }

    /// Where kits that are not installed yet come from, if anywhere.
    pub fn supply(&self) -> Option<&Arc<dyn crate::supply::KitSupply>> {
        self.inner.supply.get()
    }

    /// Adds a kit found while serving, or replaces the one with its id (a kit installed on
    /// demand). A process already running for the replaced kit keeps running until it stops.
    pub fn add(&self, found: (&'static KitDefinition, Option<PathBuf>)) {
        crate::definitions::register([&found.0]);
        let mut kits = self.inner.kits.write().unwrap_or_else(PoisonError::into_inner);
        kits.retain(|(kit, _)| kit.id != found.0.id);
        kits.push(found);
        kits.sort_by_key(|(kit, _)| kit.id);
    }

    fn kits(&self) -> Vec<(&'static KitDefinition, Option<PathBuf>)> {
        self.inner.kits.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// A private workspace using this manager's installed kits and process limits.
    pub(crate) fn in_workspace(&self, workspace: PathBuf) -> Self {
        let manager = Self::new(Some(workspace), self.kits());
        *manager.inner.limits.lock().unwrap_or_else(PoisonError::into_inner) = *self.inner.limits.lock().unwrap_or_else(PoisonError::into_inner);
        if self.sandboxed() { manager.with_sandbox() } else { manager }
    }

    /// Applies to subsequently launched processes. Set before serving requests.
    pub fn with_limits(self, limits: crate::control::Limits) -> Result<Self, String> {
        *self.inner.limits.lock().unwrap_or_else(PoisonError::into_inner) = limits.validate()?;
        Ok(self)
    }

    /// Whether kits run sandboxed ([`KitManager::with_sandbox`]).
    pub fn sandboxed(&self) -> bool {
        self.inner.sandbox.load(Ordering::Relaxed)
    }

    /// Whether drafts of files no editor has open live headless.
    pub fn headless_drafts(&self) -> bool {
        self.inner.headless_drafts.load(Ordering::Relaxed)
    }

    /// The workspace folder, if there is one.
    pub fn workspace_dir(&self) -> Option<&Path> {
        self.inner.workspace.as_deref()
    }

    /// The workspace's document data (`.kition/data/`), if there is a workspace. An older Kition's
    /// is moved there before the first use.
    pub fn document_store(&self) -> Option<&kition_document_store::DocumentStore> {
        let store = self.inner.store.as_ref()?;
        if self.inner.store_lock.get().is_none() {
            self.inner.older_store.call_once(|| kition_document_store::move_older_store(store.root()));
        }
        Some(store)
    }

    /// Has the headless documents' document data written under `lock`, the store's writer lock this
    /// process holds (`kition serve`), instead of taking the lock for each write. Set once.
    pub fn share_store_lock(&self, lock: Arc<kition_document_store::StoreLock>) {
        let _ = self.inner.store_lock.set(lock);
    }

    /// The store lock this process holds ([`KitManager::share_store_lock`]), if any.
    pub(crate) fn store_lock(&self) -> Option<&Arc<kition_document_store::StoreLock>> {
        self.inner.store_lock.get()
    }

    /// The workspace paths whose stored document data did not read this session (`document_data.rs`).
    pub(crate) fn held_data(&self) -> &crate::document_data::Held {
        &self.inner.held_data
    }

    /// The file grants kits hold in this workspace (KitFiles 1.1).
    pub fn grants(&self) -> &GrantStore {
        &self.inner.grants
    }

    /// `files/write` through a handle: stages the chunk, and the final one commits. A final
    /// chunk that replaces a file is refused while an editor has that file open with unsaved
    /// edits (FA14).
    pub async fn write_granted(
        &self,
        session: &str,
        principal: &str,
        handle: &str,
        chunk: kition_kit_host::files::WriteChunk<'_>,
    ) -> Result<Option<String>, kition_kit_host::files::FileError> {
        let grants = self.grants();
        let unsaved = match grants.replaces(session, principal, handle) {
            Some(path) if chunk.last => self.inner.bridge.find(&path).await.is_some_and(|document| document.dirty),
            _ => false,
        };
        grants.write(session, principal, handle, chunk, unsaved)
    }

    /// A Kit Process Protocol request to the kit's headless executable that names no document (or names
    /// it in `params`): `model.export`, `model.save`.
    pub(crate) async fn headless_request(&self, caller: Caller, kit: &'static KitDefinition, method: &str, params: Value) -> Result<Value, KitError> {
        let running = self.running_for(kit, &params).await?;
        running.request(caller, method, params).await.map_err(|error| KitError::from_client(kit, error))
    }

    /// `model.open` of a draft of the workspace file `path`, with a handle to read that file by as it is
    /// now: the kit keeps the file's rules in the draft, and when the draft is written over it. The
    /// handle writes nothing. A file the kit cannot be given refuses the draft, as the kit would take it
    /// for its own. Only a draft that is read or edited while its file is gone opens without; one that is
    /// written over the file (`merging`) never does.
    pub(crate) async fn open_draft_state(
        &self,
        caller: Caller,
        kit: &'static KitDefinition,
        path: &str,
        merging: bool,
        mut params: Value,
    ) -> Result<Value, KitError> {
        let running = self.running(kit).await?;
        let file = self.resolve(path)?;
        let gone = matches!(std::fs::symlink_metadata(&file), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
        if merging || !gone {
            let relative = self.relative(&file).filter(|_| file.is_file());
            let relative =
                relative.ok_or_else(|| KitError::InvalidPath(format!("`{path}` is no workspace file that its draft can be read against")))?;
            let granted = running.files.document(&relative, true, false).map_err(|error| granted_error(&error))?;
            params["file"] = Value::String(granted.handle);
        }
        running.request(caller, "model.open", params).await.map_err(|error| KitError::from_client(kit, error))
    }

    /// What the open headless document `document_id` read of the document data of `path` this
    /// session (`None`: it has no record of it).
    pub(crate) async fn data_read(&self, kit: &'static KitDefinition, document_id: &str, path: &str) -> Option<crate::document_data::Read> {
        let running = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await.ok()?;
        self.held_data().recorded(document_id, path, &running.incarnation(document_id)).map(|recorded| recorded.read)
    }

    /// Records that the headless document `document_id` (a draft opened from its KDM state) holds
    /// the document data of `path` as `read`, so keeping its comments commits over that.
    pub(crate) async fn grant_read(&self, kit: &'static KitDefinition, document_id: &str, path: &str, read: crate::document_data::Read) {
        if let Ok(running) = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await {
            self.held_data().begin(document_id, path, running.incarnation(document_id), read);
        }
    }

    /// Keeps the document data of the workspace file `path` from the headless document
    /// `document_id` (its comments part), as a save of it to `path` does
    /// ([`crate::document_data::keep_outcome`]): whether the comments were kept, the kit keeps
    /// none, or they were not kept.
    pub(crate) async fn keep_document_data_outcome(
        &self,
        kit: &'static KitDefinition,
        path: &str,
        document_id: &str,
    ) -> crate::document_data::Keeping {
        let running = match self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await {
            Ok(running) => running,
            Err(error) => return crate::document_data::Keeping::NotKept(format!("the comments of {path} were not kept beside it: {error}")),
        };
        crate::document_data::keep_outcome(self, kit, &running, path, document_id).await
    }

    /// The kit session that holds `path` for the agent, as text that another session of the same
    /// file does not share: `None` when no kit holds it.
    pub(crate) async fn session_of(&self, path: &str) -> Option<String> {
        let (_, document_id) = self.held_id(Caller::Agent, path).await?;
        self.current_incarnation(&document_id).await.map(|incarnation| format!("{}/{}", incarnation.namespace, incarnation.wire))
    }

    /// The table a process is in: the lent ones are apart.
    fn table(&self, lent: bool) -> &tokio::sync::Mutex<HashMap<String, Arc<RunningKit>>> {
        if lent { &self.inner.lent } else { &self.inner.running }
    }

    /// The kit processes there are for this call. The ones lent to a review are there for reviews alone:
    /// what they have open is open to nobody else.
    async fn processes(&self) -> Vec<Arc<RunningKit>> {
        let mut processes: Vec<_> = self.inner.running.lock().await.values().cloned().collect();
        if in_review() {
            processes.extend(self.inner.lent.lock().await.values().cloned());
        }
        processes
    }

    /// Takes a process that ended, or is about to, off its table.
    async fn retire(&self, kit: &Arc<RunningKit>) {
        let mut table = self.table(kit.lent).lock().await;
        if table.get(&kit.slot).is_some_and(|held| Arc::ptr_eq(held, kit)) {
            table.remove(&kit.slot);
        }
    }

    /// The document `document_id` as a running kit holds it now (its process and the kit's id of it),
    /// without starting a kit or opening anything; `None` when no running kit holds it.
    pub(crate) async fn current_incarnation(&self, document_id: &str) -> Option<crate::document_data::Incarnation> {
        let running = self.processes().await;
        running
            .iter()
            .filter(|kit| !kit.host.is_closed() && !kit.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped)
            .find(|kit| kit.document_ids.lock().unwrap_or_else(PoisonError::into_inner).contains_key(document_id))
            .map(|kit| kit.incarnation(document_id))
    }

    /// The version of the workspace file `path` now: the one its kit is given of it, which a change that
    /// kept the file's time and size changes too, else what the file's time and size say.
    pub(crate) async fn file_version(&self, path: &str) -> Option<String> {
        if let Some((version, _)) = self.document_now(path).await {
            return Some(version);
        }
        std::fs::metadata(self.resolve(path).ok()?).ok().map(|metadata| kition_kit_host::files::version_of(&metadata))
    }

    /// The SHA-256 of the workspace file `path` now; `None` when it does not read. The file is read for
    /// it only when neither its kit read or wrote it as it is nor Kition hashed it so.
    pub(crate) async fn file_sha256(&self, path: &str) -> Option<String> {
        if let Some((_, Some(content))) = self.document_now(path).await {
            return Some(content.sha256);
        }
        kition_resources::file_hash(&self.resolve(path).ok()?).ok().map(|(sha256, _)| sha256)
    }

    /// The document file `path` as its running kit has it now ([`kition_kit_host::kit_files::KitFiles::document_now`]).
    async fn document_now(&self, path: &str) -> Option<(String, Option<Content>)> {
        self.processes().await.iter().filter(|running| running.path.as_deref() == Some(path)).find_map(|running| running.files.document_now(path))
    }

    /// Forgets the document `document_id`, whose kit stopped: nothing opens it again under this id.
    pub(crate) fn forget_document(&self, document_id: &str) {
        self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).remove(document_id);
        self.replaced(document_id);
    }

    /// Forgets what was read of the document `document_id`, whose kit reads it again, opens it again
    /// or closed it: that does not hold for the one under this id from now on.
    fn replaced(&self, document_id: &str) {
        self.held_data().forget(document_id);
        self.inner.reads.read_again(document_id, None);
    }

    /// The kit saved the document `document_id`: its file is the one the kit wrote.
    fn wrote(&self, running: &RunningKit, document_id: &str) {
        if let Some(path) = running.path_of(document_id) {
            let version = running.files.document_known(&path).or_else(|| self.stamp_of(&path));
            if let (Some(version), Ok(file)) = (&version, self.resolve(&path)) {
                crate::tools::saved(file, version.clone());
            }
            self.inner.reads.saved(document_id, version);
        }
    }

    /// The version of the workspace file `path` now, as its kit `running` is told it: a kit reads a clean
    /// document again when it is not the one the kit has.
    fn version_for(&self, running: &RunningKit, path: &str) -> Option<String> {
        running.files.document_now(path).map(|(version, _)| version).or_else(|| self.stamp_of(path))
    }

    /// The time and size of a file no kit's grant answers for (one Kition keeps itself).
    fn stamp_of(&self, path: &str) -> Option<String> {
        std::fs::metadata(self.workspace_dir()?.join(path)).ok().map(|metadata| kition_kit_host::files::version_of(&metadata))
    }

    /// Whether the kit lists the comments of the open headless document `document_id`
    /// (`document_data::lists_comments`); `true` when that cannot be asked.
    pub(crate) async fn lists_comments(&self, kit: &'static KitDefinition, document_id: &str) -> bool {
        match self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await {
            Ok(running) => crate::document_data::lists_comments(&running, document_id).await,
            Err(_) => true,
        }
    }

    /// The comments the headless document `document_id`, open at `path`, holds that its file has no
    /// place for ([`crate::document_data::before_reread`]).
    pub(crate) async fn listed_comments(
        &self,
        kit: &'static KitDefinition,
        document_id: &str,
        path: &str,
    ) -> Result<crate::document_data::Unkept, KitError> {
        let running = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await?;
        Ok(crate::document_data::before_reread(kit, &running, path, document_id, self.workspace()?).await)
    }

    /// Replaces the workspace file `path` with `bytes` when its content is still the one whose
    /// SHA-256 is `expected` (what a check that it did not change read); `Ok(false)`, nothing
    /// written, when it changed since. The comparison is made just before the write.
    /// Never of an encrypted document: a draft of one is not made, nor merged over one.
    pub(crate) fn replace_file_if(&self, path: &str, bytes: &[u8], expected: &str) -> Result<bool, KitError> {
        let file = self.resolve(path)?;
        let unread = |error: std::io::Error| KitError::Kit {
            reason: Some(ErrorReason::IoError),
            message: format!("could not read `{path}`: {}", error.kind()),
            errors: Vec::new(),
            step: None,
        };
        // Its version is taken first, so a change during the read is one after it.
        let stamp = std::fs::metadata(&file).map(|metadata| kition_document_store::file_stamp(&metadata)).map_err(unread)?;
        let current = std::fs::read(&file).map_err(unread)?;
        if crate::drafts::sha256(&current) != expected {
            return Ok(false);
        }
        let expected = ExpectedVersion { stamp: &stamp, of: kition_document_store::file_stamp };
        match self.write_file(path, bytes, FileWrite::Save { document: path, expected: Some(expected), sha256: None, protects: false }) {
            Err(KitError::Kit { reason: Some(ErrorReason::FileConflict), .. }) => Ok(false),
            written => written.map(|_| true),
        }
    }

    /// Whether the headless document of the workspace file `path` has work no file or store holds
    /// yet: unsaved edits, or document data a save did not keep.
    pub(crate) async fn has_unkept_work(&self, path: &str) -> bool {
        match self.held_state(Caller::User, path).await {
            Some((_, _, state)) => state.dirty || self.held_data().pending(&state.document_id),
            None => false,
        }
    }

    /// The Kit AI bridge to the renderer's open kit editors.
    pub fn bridge(&self) -> &Arc<crate::bridge::Bridge> {
        &self.inner.bridge
    }

    pub(crate) fn document_key(&self, params: &Value) -> Option<String> {
        if let Some(id) = params.get("documentId").and_then(Value::as_str)
            && let Some(route) = self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).get(id)
        {
            return route.slot.strip_prefix(&format!("{}:", route.kit.id)).filter(|path| !path.is_empty()).map(str::to_owned);
        }
        if let Some(path) = params.get("path").and_then(Value::as_str) {
            return self.resolve(path).ok().and_then(|path| self.relative(&path));
        }
        None
    }

    pub(crate) async fn in_document<F: std::future::Future>(&self, key: Option<String>, future: F) -> F::Output {
        // On the heap: a document call's future is large, and held inline in each branch below it
        // took several times its size on the stack of whatever polls it.
        let future = Box::pin(future);
        match key {
            Some(key) if crate::control::Operation::is_on(&key) => future.await,
            Some(key) => {
                let mut ticket = self.inner.documents.reserve(&key);
                ticket.enter().await;
                crate::control::DOCUMENT.scope(crate::control::Operation::new(key), future).await
            }
            None => future.await,
        }
    }

    pub fn statuses(&self) -> Vec<KitStatus> {
        self.kits()
            .iter()
            .map(|(kit, binary)| KitStatus {
                id: kit.id,
                name: kit.name,
                extensions: kit.extensions.to_vec(),
                views: kit.views.to_vec(),
                creates: kit.creates.iter().map(|(extension, _)| *extension).collect(),
                installed: binary.as_deref().is_some_and(Path::is_file),
            })
            .collect()
    }

    /// The kit's object model as `model.describe` last answered it, when one was asked for.
    pub fn described(&self, kit_id: &str) -> Option<Value> {
        self.known(kit_id).map(|known| known.model.clone())
    }

    /// The fields of the kit's object model that hold times ([`seconds::timed_fields`]): none before
    /// `model.describe` was read. Every tool call asks for them twice, so they are worked out once
    /// for a description.
    pub(crate) fn timed_fields(&self, kit_id: &str) -> Arc<TimedFields> {
        self.known(kit_id).map(|known| Arc::clone(known.timed.get_or_init(|| Arc::new(seconds::timed_fields(&known.model))))).unwrap_or_default()
    }

    fn known(&self, kit_id: &str) -> Option<Arc<Described>> {
        self.inner.described.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(id, _)| **id == kit_id).map(|(_, known)| Arc::clone(known))
    }

    /// Keeps what `model.describe` answered for `kit_id` (a live editor's or a headless kit's).
    pub fn remember_described(&self, kit_id: &str, described: &Value) {
        let Ok(kit) = self.definition(kit_id) else {
            return;
        };
        if !described.get("types").is_some_and(Value::is_object) || self.known(kit.id).is_some_and(|known| known.model == *described) {
            return;
        }
        let known = Arc::new(Described { model: described.clone(), timed: OnceLock::new() });
        self.inner.described.lock().unwrap_or_else(PoisonError::into_inner).insert(kit.id, known);
    }

    /// The definitions of the kits this manager knows.
    pub fn definitions(&self) -> impl Iterator<Item = &'static KitDefinition> + '_ {
        self.kits().into_iter().map(|(kit, _)| kit)
    }

    pub(crate) fn definition(&self, id: &str) -> Result<&'static KitDefinition, KitError> {
        self.definitions().find(|kit| kit.id == id).ok_or_else(|| KitError::UnknownKit(id.to_owned()))
    }

    /// The kit that opens a workspace path, by extension.
    pub fn kit_for_path(&self, path: &str) -> Option<&'static KitDefinition> {
        let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
        self.definitions().find(|kit| kit.extensions.contains(&extension.as_str()))
    }

    /// The kit whose editor a page edits a workspace path in: an installed one, else one the supply
    /// offers. An editor is a package of its own, so a page can have it before the kit is installed.
    pub fn editor_for_path(&self, path: &str) -> Option<&'static KitDefinition> {
        self.kit_for_path(path).or_else(|| {
            let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
            self.supply()?.available().into_iter().find(|kit| kit.extensions.contains(&extension.as_str()))
        })
    }

    fn workspace(&self) -> Result<&Path, KitError> {
        self.inner.workspace.as_deref().ok_or(KitError::NoWorkspace)
    }

    /// Starts the headless kit if it is not running and returns it.
    async fn running(&self, kit: &'static KitDefinition) -> Result<Arc<RunningKit>, KitError> {
        let path = crate::control::Operation::document();
        self.running_at(kit, path.as_deref()).await
    }

    async fn running_at(&self, kit: &'static KitDefinition, path: Option<&str>) -> Result<Arc<RunningKit>, KitError> {
        let slot = format!("{}:{}", kit.id, path.unwrap_or_default());
        let gate = self.inner.launches.lock().unwrap_or_else(PoisonError::into_inner).entry(slot.clone()).or_default().clone();
        let _launch = gate.lock().await;
        let existing = self.table(lent_program(kit.id).is_some()).lock().await.get(&slot).cloned();
        if let Some(existing) = existing {
            {
                let mut process = existing.process.lock().await;
                if process.memory_exceeded() && !existing.memory_reported.swap(true, Ordering::Relaxed) {
                    process.kill().await;
                    return Err(KitError::MemoryLimit { name: kit.name });
                }
            }
            if !existing.host.is_closed() && !existing.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped {
                return Ok(existing);
            }
        }
        let started = Arc::new(self.launch(kit, slot.clone(), path.map(str::to_owned)).await?);
        self.table(started.lent).lock().await.insert(slot, Arc::clone(&started));
        watch_idle(Arc::downgrade(&self.inner), Arc::downgrade(&started));
        Ok(started)
    }

    async fn running_for(&self, kit: &'static KitDefinition, params: &Value) -> Result<Arc<RunningKit>, KitError> {
        let route = params
            .get("documentId")
            .and_then(Value::as_str)
            .and_then(|id| self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned().map(|route| (id.to_owned(), route)));
        let Some((id, route)) = route else { return self.running(kit).await };
        if route.kit.id != kit.id {
            return Err(KitError::InvalidPath("the document belongs to another kit".into()));
        }
        let slot_path = route.slot.strip_prefix(&format!("{}:", kit.id)).filter(|path| !path.is_empty());
        let running = self.running_at(kit, slot_path).await?;
        let known = running.document_ids.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&id);
        if !known {
            let path = route.path.ok_or(KitError::Stopped { name: kit.name })?;
            let own = path.starts_with(".kition/");
            let handle = self.document_grant(&running, &path, own, true)?.handle;
            let before = self.version_for(&running, &path);
            let (_, state) = self.open_handle(kit, Caller::User, Arc::clone(&running), &path, handle, None, None).await?;
            let wire = running.wire_id(&state.document_id);
            running.document_ids.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), wire);
            // The document under this id is a new one (its process was reclaimed or restarted): what
            // the old one read does not hold for it, so it reads the stored data again.
            self.replaced(&id);
            self.inner.reads.opened(&id, state.dirty, before, self.version_for(&running, &path));
            if !own {
                self.bring_data(kit, &running, &path, &id).await?;
            }
        }
        Ok(running)
    }

    async fn launch(&self, kit: &'static KitDefinition, slot: String, path: Option<String>) -> Result<RunningKit, KitError> {
        let workspace = self.workspace()?;
        let own = self.kits().into_iter().find(|(known, _)| known.id == kit.id).and_then(|(_, binary)| binary).filter(|path| path.is_file());
        let lent = own.is_none();
        let binary = own.or_else(|| lent_program(kit.id)).filter(|path| path.is_file()).ok_or(KitError::NotInstalled { name: kit.name })?;
        let binary = binary.as_path();
        let launch_error = |detail: String| KitError::Launch { name: kit.name, detail };
        // A kit built on another protocol version would exit at once; say why instead.
        let speaks = format!("kition-kit/{PROTOCOL_VERSION}");
        if let Some(protocol) = kit.protocol.filter(|protocol| *protocol != speaks) {
            return Err(launch_error(format!(
                "its kit.json says it speaks {protocol}, and this host speaks {speaks}: install a release built on Kit Process Protocol {PROTOCOL_VERSION}"
            )));
        }
        let manifest = FilesManifest { create: kit.exports.iter().map(|extension| (*extension).to_owned()).collect(), ..FilesManifest::default() };
        let files = Arc::new(
            KitFiles::open(Arc::clone(&self.inner.grants), kit.id, HOST_PRINCIPAL, manifest).map_err(|error| launch_error(error.to_string()))?,
        );
        let mut services: Arc<dyn HostService> = Arc::new(crate::tools::history::Services {
            files: Arc::clone(&files),
            journals: Arc::clone(&self.inner.journals),
            cache: Arc::clone(&self.inner.history),
            kit: kit.id,
        });
        if let Some(source) = self.fonts() {
            services = Arc::new(kition_kit_host::WithFonts::new(services, source));
        }
        let resources = self.resources_of(binary).map_err(launch_error)?;
        if let Some(resources) = &resources {
            services = Arc::new(kition_kit_host::WithResources::new(Some(services), resources.clone()));
        }
        let mut options = LaunchOptions::new(binary);
        // Named so the kit's private folder is refused inside it (KHP A58); the kit gets its files
        // as handles from `files`, never this path.
        options.workspace = Some(workspace.to_path_buf());
        options.sandbox = self.sandboxed().then(|| crate::definitions::sandbox_for(binary));
        options.resources = resources;
        let limits = *self.inner.limits.lock().unwrap_or_else(PoisonError::into_inner);
        options.memory_limit_bytes = limits.memory_limit_bytes;
        options.ready_timeout = options.ready_timeout.min(limits.call_timeout);
        let process = KitProcess::launch(options).await.map_err(|error| match error {
            kition_kit_host::LaunchError::MemoryExceeded => KitError::MemoryLimit { name: kit.name },
            other => launch_error(other.to_string()),
        })?;
        let params = |role: Role| InitializeParams {
            protocol_version: PROTOCOL_VERSION,
            token: process.token().to_owned(),
            role,
            client: ClientInfo { name: "Kition".into(), version: crate::version().into() },
            locale: (role == Role::Host).then(|| "en-US".to_owned()),
            appearance: (role == Role::Host).then_some(Appearance::Light),
            host_services: if role == Role::Host { services.services() } else { Vec::new() },
            features: Vec::new(),
        };
        let request_ids = Arc::new(std::sync::atomic::AtomicI64::new(1));
        let connect = |role: Role| {
            let params = params(role);
            let process = &process;
            let request_ids = Arc::clone(&request_ids);
            // The host connection answers the kit's files.*; an agent connection serves nothing.
            let service = (role == Role::Host).then(|| Arc::clone(&services));
            async move {
                let client = process.connect_serving(service).await.map_err(|error| launch_error(format!("cannot connect: {error}")))?;
                let client = client.with_request_ids(request_ids);
                let result = tokio::time::timeout(limits.deadline("kit.initialize"), client.initialize(&params))
                    .await
                    .map_err(|_| KitError::Timeout { name: kit.name, method: "kit.initialize".into() })?
                    .map_err(|error| launch_error(format!("kit.initialize failed: {error}")))?;
                let labels = result.capabilities.features.iter().any(|feature| feature == AGENT_LABEL_FEATURE);
                let templates = result.capabilities.features.iter().any(|feature| feature == kition_kit_process_protocol::TEMPLATE_FEATURE);
                let outputs = result.capabilities.features.iter().any(|feature| feature == TAKE_OUTPUT_FEATURE);
                if result.kit.id != kit.id {
                    return Err(launch_error(format!("the executable is `{}`, not `{}`", result.kit.id, kit.id)));
                }
                // Lock-step (H11): the executable is the version of the package it serves, so a
                // stale build never serves its old behaviour under a newer manifest.
                if result.kit.version != kit.version {
                    return Err(KitError::VersionMismatch {
                        name: kit.name,
                        executable: binary.to_path_buf(),
                        reported: result.kit.version,
                        manifest: kit.version,
                    });
                }
                Ok::<_, KitError>((Arc::new(client), labels, templates, outputs))
            }
        };
        let (host, agent_labels, templates, outputs) = connect(Role::Host).await?;
        let (agent, ..) = connect(Role::Agent).await?;
        let versions: Versions = Arc::default();
        tokio::spawn(watch_notifications(Arc::clone(&host), Arc::clone(&versions)));
        // The agent connection receives the same notifications; drain them.
        let drained = Arc::clone(&agent);
        tokio::spawn(async move { while drained.next_notification().await.is_some() {} });
        tracing::info!(kit = kit.id, pid = ?process.id(), "kit started");
        Ok(RunningKit {
            process: Arc::new(tokio::sync::Mutex::new(process)),
            host,
            agent,
            files,
            data: Arc::clone(&self.inner.held_data),
            versions,
            limits,
            definition: kit,
            slot,
            path,
            lent,
            namespace: hex::encode(rand::random::<[u8; 16]>()),
            document_ids: Mutex::default(),
            unsaved: Mutex::default(),
            routes: Arc::clone(&self.inner.routes),
            activity: Arc::default(),
            memory_reported: AtomicBool::new(false),
            saves: self.inner.saves.clone(),
            agent_labels,
            templates,
            outputs,
        })
    }

    async fn call<M: RequestMethod>(
        &self,
        kit: &'static KitDefinition,
        caller: Caller,
        params: &M::Params,
    ) -> Result<(Arc<RunningKit>, M::Result), KitError> {
        let value = serde_json::to_value(params).map_err(|error| KitError::from_client(kit, error.into()))?;
        let running = self.running_for(kit, &value).await?;
        match running.call::<M>(caller, params).await {
            Ok(result) => Ok((running, result)),
            Err(error) => {
                let error = KitError::from_client(kit, error);
                if matches!(error, KitError::Stopped { .. } | KitError::Timeout { .. }) {
                    self.retire(&running).await;
                }
                Err(error)
            }
        }
    }

    /// A handle on the workspace file `path` for the kit (`read` and `write`, or `read`, `create`
    /// and `write` on a new file), as the workspace path the kit's grant session reaches.
    fn document_grant(&self, running: &RunningKit, path: &str, own: bool, existing: bool) -> Result<FileStat, KitError> {
        let mut absolute = self.resolve_in(path, own)?;
        if existing && !absolute.is_file() {
            return Err(KitError::InvalidPath(format!("`{path}` does not exist")));
        }
        if !existing && let Some(parent) = absolute.parent().filter(|parent| !parent.exists()) {
            // A new file (Save As) may start its folder.
            self.make_folders(path, parent)?;
            absolute = self.resolve_in(path, own)?;
        }
        let relative = self.relative(&absolute).ok_or_else(|| KitError::NotAllowed(format!("`{path}` is outside the workspace")))?;
        running.files.document(&relative, false, own).map_err(|error| granted_error(&error))
    }

    /// `file.open` of the workspace file `path`, whose handle is `handle`, remembered as that
    /// document's file. A `password` given with the call is the only one tried, and is kept in memory
    /// once it opened an encrypted file. Without one, a file that asks for its password, or that is
    /// not opened by the one its open document has, is opened again with those this process was given:
    /// its own, then the one for every file.
    #[allow(clippy::too_many_arguments)]
    async fn open_handle(
        &self,
        kit: &'static KitDefinition,
        caller: Caller,
        running: Arc<RunningKit>,
        path: &str,
        handle: String,
        create: Option<CreateDocument>,
        password: Option<&Password>,
    ) -> Result<(Arc<RunningKit>, DocumentState), KitError> {
        let wants_password = |opened: &Result<DocumentState, ClientError>| {
            matches!(opened, Err(ClientError::Rpc(error))
                if matches!(error.reason(), Some(ErrorReason::PasswordRequired | ErrorReason::PasswordIncorrect)))
        };
        let mut params = DocumentOpenParams { file: handle.clone(), read_only: None, create, password: password.cloned() };
        let mut opened = running.call::<methods::DocumentOpen>(caller, &params).await;
        if password.is_none() && wants_password(&opened) {
            let given: Vec<Password> = {
                let passwords = self.passwords();
                passwords.files.get(path).into_iter().chain(passwords.any.as_ref()).cloned().collect()
            };
            for given in given {
                params.password = Some(given);
                opened = running.call::<methods::DocumentOpen>(caller, &params).await;
                if !wants_password(&opened) {
                    break;
                }
            }
        }
        let state: DocumentState = opened.map_err(|error| KitError::from_client(kit, error))?;
        if let Some(password) = password.filter(|_| state.encrypted) {
            self.passwords().files.insert(path.to_owned(), password.clone());
        }
        running.files.opened(&running.wire_id(&state.document_id), &handle);
        Ok((running, state))
    }

    /// [`KitManager::open`] with the password of an encrypted file, also of one that is open already: it
    /// has to open the file. It is kept in memory, for when the kit's process starts again; one that does
    /// not open the file is not kept.
    pub async fn open_with_password(&self, caller: Caller, path: &str, password: &str) -> Result<DocumentView, KitError> {
        self.open_in(caller, path, false, Some(&Password::new(password))).await
    }

    /// Opens a workspace file in the kit that handles its extension.
    pub async fn open(&self, caller: Caller, path: &str) -> Result<DocumentView, KitError> {
        self.open_in(caller, path, false, None).await
    }

    /// [`KitManager::open`] for a file Kition keeps itself under `.kition/` (a draft's copies).
    pub(crate) async fn open_own(&self, caller: Caller, path: &str) -> Result<DocumentView, KitError> {
        self.open_in(caller, path, true, None).await
    }

    async fn open_in(&self, caller: Caller, path: &str, own: bool, password: Option<&Password>) -> Result<DocumentView, KitError> {
        let key = self.relative(&self.resolve_in(path, own)?);
        self.in_document(key, self.open_in_inner(caller, path, own, password)).await
    }

    async fn open_in_inner(&self, caller: Caller, path: &str, own: bool, password: Option<&Password>) -> Result<DocumentView, KitError> {
        let path = self.relative(&self.resolve_in(path, own)?).ok_or_else(|| KitError::InvalidPath("the file is not in the workspace".into()))?;
        let path = path.as_str();
        let kit = self.kit_for_path(path).ok_or_else(|| KitError::InvalidPath(format!("no kit opens `{path}`")))?;
        if caller == Caller::Agent && !own {
            self.refuse_to_agent(path)?;
        }
        let running = self.running_at(kit, Some(path)).await?;
        let handle = self.document_grant(&running, path, own, true)?.handle;
        if !own {
            self.take_out_unkept(kit, &running, path).await?;
        }
        let before = self.version_for(&running, path);
        let (running, state) = self.open_handle(kit, caller, running, path, handle, None, password).await?;
        let reread = self.inner.reads.opened(&state.document_id, state.dirty, before, self.version_for(&running, path));
        if !own {
            self.read_document_data(kit, &running, path, &state, reread).await?;
        }
        self.view(kit, &running, caller, state).await
    }

    /// After `file.open` of the workspace file `path` answered `state`: what the document read of
    /// the file's document data (`document_data.rs`). A document the session has no record of (a
    /// fresh open, or one the kit replaced) reads and brings it in. Comments held apart from the
    /// document go back into it. One reused with unsaved work, or with data a save did not keep yet,
    /// keeps its record as it is: nothing is reconciled over its work. One reused clean is read again
    /// when the kit read its file again, or may have (`reread`), and brought in line when the stored
    /// data moved on.
    async fn read_document_data(
        &self,
        kit: &'static KitDefinition,
        running: &Arc<RunningKit>,
        path: &str,
        state: &DocumentState,
        reread: bool,
    ) -> Result<(), KitError> {
        use crate::document_data::{Read, bring_in, stored_generation};
        let incarnation = running.incarnation(&state.document_id);
        let recorded = self.held_data().recorded(&state.document_id, path, &incarnation);
        let Some(recorded) = recorded.filter(|_| !self.held_data().has_taken(path)) else {
            return self.bring_data(kit, running, path, &state.document_id).await;
        };
        if state.dirty || recorded.pending {
            return Ok(());
        }
        let moved = matches!(recorded.read, Read::At(generation) if stored_generation(self, path) != Some(generation));
        if reread || moved {
            bring_in(self, kit, running, path, &state.document_id, !reread).await;
        }
        Ok(())
    }

    /// The document `document_id` of the workspace file `path`, read from the file, gets the comments
    /// held apart from it back, or what is stored of the file.
    async fn bring_data(&self, kit: &'static KitDefinition, running: &RunningKit, path: &str, document_id: &str) -> Result<(), KitError> {
        if self.held_data().has_taken(path) {
            return crate::document_data::bring_back(self, kit, running, path, document_id).await.map_err(KitError::Unavailable);
        }
        crate::document_data::bring_in(self, kit, running, path, document_id, false).await;
        Ok(())
    }

    /// Creates a new document in `folder` (workspace-relative, `""` for the root) with an
    /// unused name from the kit's base name (`Untitled photo`), saves it so it appears in the workspace,
    /// and opens it.
    pub async fn create(&self, caller: Caller, folder: &str, extension: &str, options: Map<String, Value>) -> Result<DocumentView, KitError> {
        let extension = extension.trim_start_matches('.').to_ascii_lowercase();
        let (kit, format) = self
            .definitions()
            .find_map(|kit| kit.creates.iter().find(|(known, _)| *known == extension).map(|(_, format)| (kit, *format)))
            .ok_or_else(|| KitError::InvalidPath(format!("no kit creates .{extension} files")))?;
        let directory = if folder.trim().trim_matches('/').is_empty() { self.workspace()?.to_path_buf() } else { self.resolve(folder)? };
        if !directory.is_dir() {
            return Err(KitError::InvalidPath(format!("`{folder}` is not a workspace folder")));
        }
        let base = kit.base_name;
        let target_path = (1..1000)
            .map(|n| {
                let name = if n == 1 { format!("{base}.{extension}") } else { format!("{base} {n}.{extension}") };
                directory.join(name)
            })
            .find(|path| !path.exists())
            .ok_or_else(|| KitError::InvalidPath("too many untitled files in this folder".into()))?;
        self.create_file(caller, kit, format, &target_path, options).await
    }

    /// Opens a new document of `kit` in `format` at `target_path`, saves it so the file exists,
    /// and answers its view.
    async fn create_file(
        &self,
        caller: Caller,
        kit: &'static KitDefinition,
        format: &str,
        target_path: &Path,
        options: Map<String, Value>,
    ) -> Result<DocumentView, KitError> {
        let path = self.relative(target_path).ok_or_else(|| KitError::InvalidPath("the folder is not in the workspace".into()))?;
        self.in_document(Some(path), self.create_file_inner(caller, kit, format, target_path, options)).await
    }

    async fn create_file_inner(
        &self,
        caller: Caller,
        kit: &'static KitDefinition,
        format: &str,
        target_path: &Path,
        mut options: Map<String, Value>,
    ) -> Result<DocumentView, KitError> {
        let path = self.relative(target_path).ok_or_else(|| KitError::InvalidPath("the folder is not in the workspace".into()))?;
        let source = if kit.id == "kit.photo"
            && let Some(source) = options.remove("source")
        {
            let source = source.as_str().ok_or_else(|| KitError::InvalidPath("source must be a workspace-relative image path".into()))?.trim();
            if Path::new(source).is_absolute() {
                return Err(KitError::NotAllowed("source must be a workspace-relative image path".into()));
            }
            let absolute = self.resolve(source)?;
            if caller == Caller::Agent {
                self.refuse_to_agent(source)?;
            }
            if !absolute.is_file() {
                return Err(KitError::InvalidPath(format!("source image `{source}` does not exist or is not a file")));
            }
            let extension = absolute.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
            if !["png", "jpg", "jpeg"].iter().any(|valid| extension.eq_ignore_ascii_case(valid)) {
                return Err(KitError::InvalidPath("source must name a PNG or JPEG image".into()));
            }
            Some(source.to_owned())
        } else {
            None
        };
        let running = self.running_at(kit, Some(&path)).await?;
        let mut grant = self.document_grant(&running, &path, false, false)?;
        if !grant.rights.contains(&Right::Create) && !target_path.exists() {
            self.let_go_of_deleted(caller, &running, &path, &grant.handle).await?;
            grant = self.document_grant(&running, &path, false, false)?;
        }
        if grant.version.is_some() || !grant.rights.contains(&Right::Create) {
            return Err(KitError::InvalidPath(format!("`{path}` already exists")));
        }
        // The lender resolves a leading slash from the workspace root, including for a nested PSD.
        let source = source
            .map(|source| running.files.resolve(&grant.handle, &format!("/{source}")))
            .transpose()
            .map_err(|error| KitError::InvalidPath(error.to_string()))?;
        let handle = grant.handle;
        let create = CreateDocument { format: format.to_owned(), options: Some(options) };
        let (_, state) = self.open_handle(kit, caller, running, &path, handle, Some(create), None).await?;
        let saved = DocumentRef { document_id: state.document_id.clone() };
        let save = async {
            if let Some(source) = source {
                let params = Map::from_iter([
                    ("path".into(), Value::String(source.handle)),
                    ("name".into(), Value::String(source.name)),
                    ("cover".into(), Value::Bool(true)),
                ]);
                // The host initializes the new image from its checked file grant. Direct calls to
                // file.placeEmbedded stay closed to agents, and undo cannot remove the source.
                self.execute_as(Caller::User, Origin::System, Some("photo-create"), kit.id, &saved.document_id, "file.placeEmbedded", params).await?;
            }
            self.call::<methods::DocumentSave>(kit, caller, &saved).await
        }
        .await;
        let (running, _) = match save {
            Ok(saved) => saved,
            Err(error) => {
                let _ = self.close_inner(kit.id, &saved.document_id, true).await;
                return Err(error);
            }
        };
        self.wrote(&running, &saved.document_id);
        // Before anything asks for the file's id: it is a new document (D13), also when a deleted one
        // had the same content, as two blank files have.
        if let Some(Err(error)) = self.document_store().map(|store| store.assign_new_file_id(&path)) {
            eprintln!("document data: the new document {path} has no id of its own yet: {error}");
        }
        let (_, state) = self.state(kit, caller, &saved.document_id).await?;
        self.view(kit, &running, caller, state).await
    }

    /// Closes what `running` still holds of the deleted file `path`, and gives its `handle` back: a new
    /// file of that name is another document. One with unsaved edits stays, as nothing else has them.
    async fn let_go_of_deleted(&self, caller: Caller, running: &RunningKit, path: &str, handle: &str) -> Result<(), KitError> {
        if let Some((kit, _, state)) = self.held_state(caller, path).await {
            if state.dirty {
                return Err(KitError::InvalidPath(format!(
                    "`{path}` was deleted while its document has unsaved edits here: give the new file another name"
                )));
            }
            self.close_inner(kit.id, &state.document_id, true).await?;
        }
        running.files.release(handle);
        Ok(())
    }

    /// The agent's `<prefix>_create` (KHP A41): a new document at `path`, a workspace path whose
    /// extension the kit `creates`. A new file never replaces one: when `path` exists the next
    /// free name (`Title 2.kslide`) is used. No hidden segment (A29). Answers its view; its
    /// `path` is the file written.
    pub async fn create_at(&self, caller: Caller, path: &str, options: Map<String, Value>) -> Result<DocumentView, KitError> {
        let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        let (kit, format) = self
            .definitions()
            .find_map(|kit| kit.creates.iter().find(|(known, _)| *known == extension).map(|(_, format)| (kit, *format)))
            .ok_or_else(|| KitError::InvalidPath(format!("no kit creates .{extension} files")))?;
        let (target, made) = self.free_target(path)?;
        let mut created = self.create_file(caller, kit, format, &target, options).await;
        if created.is_err()
            && let Some(made) = made
        {
            remove_made_folders(&made);
        }
        if let Ok(view) = &mut created {
            view.warnings.extend(self.passed_over_for_a_draft(path, &target));
        }
        created
    }

    /// Why a new file asked for at `path` is `target`, when `path` was free: a draft of an earlier
    /// file of that name waits for the person.
    fn passed_over_for_a_draft(&self, path: &str, target: &Path) -> Option<String> {
        let wanted = self.resolve(path).ok().filter(|wanted| wanted != target && !wanted.exists())?;
        let (wanted, target) = (self.relative(&wanted)?, self.relative(target)?);
        Some(format!(
            "`{wanted}` is gone and a draft of it is still here, so the new file is `{target}`. The person can discard the draft, or put the file back and merge it."
        ))
    }

    /// [`KitManager::create_at`] from the workspace file `template` (KHP A41 `from`) through the kit's
    /// `template.instantiate`: `kit` makes the document, whatever kit opens the template. Answers the
    /// new document's view, whose warnings say what the template held and the document does not.
    pub(crate) async fn create_from(
        &self,
        caller: Caller,
        kit: &'static KitDefinition,
        path: &str,
        template: &str,
    ) -> Result<DocumentView, KitError> {
        let (target, made) = self.free_target(path)?;
        let created = async {
            let target = self.relative(&target).ok_or_else(|| KitError::InvalidPath("the folder is not in the workspace".into()))?;
            Ok((self.instantiate(caller, Some(kit.id), template, &target, TemplateRequest::default()).await?, target))
        }
        .await;
        let (result, target) = match created {
            Ok(created) => created,
            Err(error) => {
                if let Some(made) = made {
                    remove_made_folders(&made);
                }
                return Err(error);
            }
        };
        // The file is written: a failure to read it back is no failure to make it.
        let mut view = self.open(caller, &target).await.map_err(|error| KitError::Saved(Box::new(error)))?;
        view.warnings.extend(self.resolve(&target).ok().and_then(|target| self.passed_over_for_a_draft(path, &target)));
        view.warnings.extend(result.lossy.into_iter().map(|lossy| lossy.detail));
        if !result.assets.missing.is_empty() {
            view.warnings.push(format!(
                "{} of the template's attachments were not found: the document shows placeholders for them",
                result.assets.missing.len()
            ));
        }
        Ok(view)
    }

    /// Where a new file asked for at `path` goes: `path`, or the next free name when it exists or is
    /// the name of a deleted file whose draft is still here, which the new file would take for its
    /// own; and the folders made for it, to take away when nothing is written.
    fn free_target(&self, path: &str) -> Result<(PathBuf, Option<Vec<PathBuf>>), KitError> {
        let mut wanted = self.resolve(path)?;
        let mut made = None;
        if let Some(parent) = wanted.parent().filter(|parent| !parent.exists()) {
            // A new document may start its folder (`mail/x.ktable` with no `mail/` yet).
            made = Some(self.make_missing_folders(path, parent)?);
            wanted = self.resolve(path)?;
        }
        if !wanted.parent().is_some_and(Path::is_dir) {
            return Err(KitError::InvalidPath(format!("the folder of `{path}` is a file, not a folder")));
        }
        let taken = |candidate: &Path| candidate.exists() || self.relative(candidate).is_some_and(|path| crate::drafts::exists(self, &path));
        let target = if taken(&wanted) {
            let file = wanted.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_owned();
            let (stem, extension) = file.rsplit_once('.').unwrap_or((file.as_str(), ""));
            (2..1000)
                .map(|n| wanted.with_file_name(if extension.is_empty() { format!("{stem} {n}") } else { format!("{stem} {n}.{extension}") }))
                .find(|candidate| !taken(candidate))
                .ok_or_else(|| KitError::InvalidPath(format!("too many files named like `{path}`")))?
        } else {
            wanted
        };
        Ok((target, made))
    }

    /// The document the running kit holds open for the workspace file `path`, as the kit holds it:
    /// unlike [`KitManager::open`], nothing asks the kit to open the file, so a kit that reads a
    /// clean document again when its file changed (kition-headless does) has not done so yet.
    /// `None` when the kit is not running or holds no document of the file.
    pub(crate) async fn held(&self, caller: Caller, path: &str) -> Option<DocumentView> {
        let (kit, running, state) = self.held_state(caller, path).await?;
        self.view(kit, &running, caller, state).await.ok()
    }

    /// [`KitManager::held`]'s kit and document id only (one request, no `view.describe`).
    pub(crate) async fn held_id(&self, caller: Caller, path: &str) -> Option<(&'static str, String)> {
        let (kit, _, state) = self.held_state(caller, path).await?;
        Some((kit.id, state.document_id))
    }

    async fn held_state(&self, caller: Caller, path: &str) -> Option<(&'static KitDefinition, Arc<RunningKit>, DocumentState)> {
        let kit = self.kit_for_path(path)?;
        let holds = |running: &Arc<RunningKit>| running.definition.id == kit.id && running.path.as_deref() == Some(path) && !running.host.is_closed();
        let running = self.processes().await.into_iter().find(holds)?;
        let wanted = self.relative(&self.resolve(path).ok()?)?;
        let list = running.call::<methods::DocumentList>(caller, &Empty {}).await.ok()?;
        let state = list.documents.into_iter().find(|document| running.path_of(&document.document_id).as_deref() == Some(wanted.as_str()))?;
        Some((kit, running, state))
    }

    pub async fn document(&self, caller: Caller, kit_id: &str, document_id: &str) -> Result<DocumentView, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.document_inner(caller, kit_id, document_id)).await
    }

    async fn document_inner(&self, caller: Caller, kit_id: &str, document_id: &str) -> Result<DocumentView, KitError> {
        let kit = self.definition(kit_id)?;
        let inner = document_id;
        let (running, state) = self.state(kit, caller, inner).await?;
        self.view(kit, &running, caller, state).await
    }

    async fn state(&self, kit: &'static KitDefinition, caller: Caller, document_id: &str) -> Result<(Arc<RunningKit>, DocumentState), KitError> {
        let running = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await?;
        let list = running.call::<methods::DocumentList>(caller, &Empty {}).await.map_err(|error| KitError::from_client(kit, error))?;
        let state = list.documents.into_iter().find(|document| document.document_id == document_id).ok_or(KitError::Kit {
            reason: Some(ErrorReason::DocumentNotFound),
            message: "the document is not open".into(),
            errors: Vec::new(),
            step: None,
        })?;
        Ok((running, state))
    }

    pub(crate) async fn view(
        &self,
        kit: &'static KitDefinition,
        running: &RunningKit,
        caller: Caller,
        state: DocumentState,
    ) -> Result<DocumentView, KitError> {
        let described = running
            .call::<methods::ViewDescribe>(caller, &DocumentRef { document_id: state.document_id.clone() })
            .await
            .map_err(|error| KitError::from_client(kit, error))?;
        Ok(DocumentView {
            kit_id: kit.id,
            version: running.version(&state.document_id),
            path: running.path_of(&state.document_id),
            document_id: state.document_id.clone(),
            title: state.title,
            format: state.format,
            read_only: state.read_only,
            dirty: state.dirty,
            can_undo: state.can_undo,
            can_redo: state.can_redo,
            conflict: state.conflict,
            encrypted: state.encrypted,
            summary: described.summary,
            details: described.state,
            warnings: Vec::new(),
        })
    }

    /// A PNG of the document, at most `max_size` pixels on its longer side.
    pub async fn preview(&self, kit_id: &str, document_id: &str, max_size: u32) -> Result<Vec<u8>, KitError> {
        self.preview_of(kit_id, document_id, &PreviewRequest::within(max_size)).await
    }

    /// A PNG of what `request` asks the kit's `view.screenshot` for (Kit Process Protocol section 7; KHP A39), or the
    /// kit's refusal when it cannot draw it (`invalid_params`: a `target`, a scale it would only
    /// enlarge).
    pub async fn preview_of(&self, kit_id: &str, document_id: &str, request: &PreviewRequest) -> Result<Vec<u8>, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.preview_inner(kit_id, document_id, request)).await
    }

    async fn preview_inner(&self, kit_id: &str, document_id: &str, request: &PreviewRequest) -> Result<Vec<u8>, KitError> {
        use base64::Engine as _;
        let kit = self.definition(kit_id)?;
        let params = ViewScreenshotParams {
            document_id: document_id.to_owned(),
            scope: ScreenshotScope::Canvas,
            max_size: Some(request.max_size.clamp(16, 4096)),
            scale: request.scale,
            target: request.target.clone(),
        };
        let (_, image) = self.call::<methods::ViewScreenshot>(kit, Caller::User, &params).await?;
        base64::engine::general_purpose::STANDARD.decode(image.data).map_err(|error| KitError::Kit {
            reason: None,
            message: format!("the kit sent an unreadable image: {error}"),
            errors: Vec::new(),
            step: None,
        })
    }

    /// Commands, optionally limited to those whose id, title, or description contains `query`.
    pub async fn commands(&self, caller: Caller, kit_id: &str, document_id: Option<&str>, query: Option<&str>) -> Result<Vec<CommandView>, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.commands_inner(caller, kit_id, document_id, query)).await
    }

    async fn commands_inner(
        &self,
        caller: Caller,
        kit_id: &str,
        document_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CommandView>, KitError> {
        let kit = self.definition(kit_id)?;
        let inner = document_id;
        let params = CommandsListParams { document_id: inner.map(str::to_owned), groups: None };
        let (_, list) = self.call::<methods::CommandsList>(kit, caller, &params).await?;
        Ok(found(&list.commands, query.unwrap_or_default()))
    }

    pub async fn execute(
        &self,
        caller: Caller,
        kit_id: &str,
        document_id: &str,
        command: &str,
        params: Map<String, Value>,
    ) -> Result<ExecuteView, KitError> {
        let origin = match caller {
            Caller::User => Origin::User,
            Caller::Agent => Origin::Agent,
        };
        self.execute_as(caller, origin, None, kit_id, document_id, command, params).await
    }

    /// [`KitManager::execute_as`], saying whether the command ran when it fails: a read of the
    /// document after a command that ran is no failure of the command.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_checked(
        &self,
        caller: Caller,
        origin: Origin,
        label: Option<&str>,
        kit_id: &str,
        document_id: &str,
        command: &str,
        params: Map<String, Value>,
    ) -> Result<ExecuteView, ExecuteFailure> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.execute_inner(caller, origin, label, kit_id, document_id, command, params)).await
    }

    /// [`KitManager::execute`] with the origin the kit records: `system` is the host changing the
    /// document on the person's behalf (Kit Process Protocol section 6), only on the host connection, by the host
    /// feature `label` (`emailsync`); no undo takes it back.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_as(
        &self,
        caller: Caller,
        origin: Origin,
        label: Option<&str>,
        kit_id: &str,
        document_id: &str,
        command: &str,
        params: Map<String, Value>,
    ) -> Result<ExecuteView, KitError> {
        self.execute_checked(caller, origin, label, kit_id, document_id, command, params).await.map_err(|failure| match failure {
            ExecuteFailure::NotExecuted(error) | ExecuteFailure::Unread { error, .. } => error,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_inner(
        &self,
        caller: Caller,
        origin: Origin,
        label: Option<&str>,
        kit_id: &str,
        document_id: &str,
        command: &str,
        params: Map<String, Value>,
    ) -> Result<ExecuteView, ExecuteFailure> {
        let kit = self.definition(kit_id).map_err(ExecuteFailure::NotExecuted)?;
        let inner = document_id;
        // An agent's command carries the agent's own name to a kit that takes it.
        let label = match (origin, label) {
            (Origin::Agent, None) => match crate::tools::current_agent().filter(|agent| is_origin_label(agent)) {
                Some(agent)
                    if self
                        .running_for(kit, &serde_json::json!({ "documentId": inner }))
                        .await
                        .map_err(ExecuteFailure::NotExecuted)?
                        .agent_labels =>
                {
                    Some(agent)
                }
                _ => None,
            },
            (_, label) => label.map(str::to_owned),
        };
        let request = CommandsExecuteParams { document_id: inner.to_owned(), command: command.to_owned(), params, origin, origin_label: label };
        let (running, executed) = self.call::<methods::CommandsExecute>(kit, caller, &request).await.map_err(ExecuteFailure::NotExecuted)?;
        let document = if executed.result.as_ref().is_some_and(|result| result["closed"] == true) {
            running.files.closed(&running.wire_id(inner));
            self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).remove(inner);
            None
        } else {
            // The command ran from here on: a failed read is not "not executed".
            match self.document(caller, kit_id, document_id).await {
                Ok(document) => Some(document),
                Err(error) => return Err(ExecuteFailure::Unread { changed: executed.changed, result: executed.result, error }),
            }
        };
        Ok(ExecuteView { changed: executed.changed, result: executed.result, document })
    }

    /// Whether the kit hands over the files its commands answer under `outputs` (the feature
    /// `file.takeOutput`, Kit Process Protocol section 5.7).
    pub(crate) async fn hands_over_outputs(&self, kit_id: &str, document_id: &str) -> Result<bool, KitError> {
        let kit = self.definition(kit_id)?;
        Ok(self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await?.outputs)
    }

    /// The next chunk of `output`, a file the document's last command answered under `outputs`
    /// (`file.takeOutput`), in base64. Take an output's chunks in one [`KitManager::in_document`]
    /// with the command: the kit drops what is left when the document's next command runs.
    pub(crate) async fn take_output(&self, kit_id: &str, document_id: &str, output: &str) -> Result<String, KitError> {
        let kit = self.definition(kit_id)?;
        let params = DocumentTakeOutputParams { document_id: document_id.to_owned(), output: output.to_owned(), max: None };
        let (_, taken) = self.call::<methods::DocumentTakeOutput>(kit, Caller::User, &params).await?;
        Ok(taken.data)
    }

    /// The kit's diagnostics on the document (KHP A21, `file.check`):
    /// `{ "diagnostics": [...] }`, or `None` when the running kit predates the method.
    pub async fn check(&self, caller: Caller, kit_id: &str, document_id: &str) -> Result<Option<Value>, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.check_inner(caller, kit_id, document_id, false)).await
    }

    /// The stored values of the document its schema does not allow (KitAgent A21a, `file.check` with
    /// `stored: true`), as diagnostics, without the kit's own check; empty for a kit that cannot
    /// say.
    pub(crate) async fn stored_diagnostics(&self, caller: Caller, kit_id: &str, document_id: &str) -> Vec<Value> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        let answer = self.in_document(key, self.check_inner(caller, kit_id, document_id, true)).await;
        let found = answer.ok().flatten().and_then(|mut answer| answer.get_mut("diagnostics").map(Value::take));
        let found = found.and_then(|found| if let Value::Array(found) = found { Some(found) } else { None }).unwrap_or_default();
        // A kit that does not know `stored` answers its whole check.
        found.into_iter().filter(|found| found["code"].as_str().is_some_and(kition_kit::diagnostics::is_invalid_value)).collect()
    }

    async fn check_inner(&self, caller: Caller, kit_id: &str, document_id: &str, stored: bool) -> Result<Option<Value>, KitError> {
        let kit = self.definition(kit_id)?;
        let mut params = serde_json::json!({ "documentId": document_id });
        if stored {
            params["stored"] = Value::Bool(true);
        }
        let running = self.running_for(kit, &params).await?;
        match running.request(caller, "file.check", params).await {
            Ok(answer) => Ok(Some(answer)),
            Err(ClientError::Rpc(error)) if error.code == -32601 => Ok(None),
            Err(error) => Err(KitError::from_client(kit, error)),
        }
    }

    /// An editor-context request of the Kit Process Protocol (section 7a: `context.get`,
    /// `context.set`, `context.restore`) on an open document; `params` gets the document's id.
    /// `Ok(None)` when the kit has no such request (a kit without the editor-state hooks).
    pub async fn context(
        &self,
        caller: Caller,
        kit_id: &str,
        document_id: &str,
        method: &str,
        params: Map<String, Value>,
    ) -> Result<Option<Value>, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.context_inner(caller, kit_id, document_id, method, params)).await
    }

    async fn context_inner(
        &self,
        caller: Caller,
        kit_id: &str,
        document_id: &str,
        method: &str,
        mut params: Map<String, Value>,
    ) -> Result<Option<Value>, KitError> {
        let kit = self.definition(kit_id)?;
        params.insert("documentId".into(), Value::String(document_id.to_owned()));
        let params = Value::Object(params);
        let running = self.running_for(kit, &params).await.inspect_err(note_failed)?;
        match running.request(caller, method, params).await {
            Ok(answer) => Ok(Some(answer)),
            Err(ClientError::Rpc(error)) if error.code == -32601 => Ok(None),
            Err(error) => Err(request_error(kit, error)),
        }
    }

    /// An object-model request of the Kit Process Protocol (`model.describe`, `model.batch`) on an open
    /// document; `params` gets the document's id. A refused batch is [`KitError::Model`]; a kit
    /// that serves no object model answers [`KitError::Kit`] with no reason (method not found).
    pub async fn model(&self, caller: Caller, kit_id: &str, document_id: &str, method: &str, params: Map<String, Value>) -> Result<Value, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.model_inner(caller, kit_id, document_id, method, params)).await
    }

    async fn model_inner(
        &self,
        caller: Caller,
        kit_id: &str,
        document_id: &str,
        method: &str,
        mut params: Map<String, Value>,
    ) -> Result<Value, KitError> {
        let kit = self.definition(kit_id)?;
        let inner = document_id;
        params.insert("documentId".into(), Value::String(inner.to_owned()));
        let params = Value::Object(params);
        let running = self.running_for(kit, &params).await.inspect_err(note_failed)?;
        match running.request(caller, method, params).await {
            Ok(answer) => {
                if method == "model.describe" {
                    self.remember_described(kit.id, &answer);
                }
                Ok(answer)
            }
            Err(error) => Err(request_error(kit, error)),
        }
    }

    /// Closes the running headless kits' documents of the workspace file `path`, dropping their
    /// unsaved changes: the file changed under them. The kit process started for that file alone
    /// ends too once it holds no document, rather than wait for its idle timeout: a caller that
    /// opens many files (kit-env's work copies) would otherwise hold a process for each.
    pub async fn close_file(&self, path: &str) {
        let key = self.document_key(&serde_json::json!({ "path": path }));
        self.in_document(key.clone(), self.close_file_inner(path, key.as_deref())).await;
    }

    async fn close_file_inner(&self, path: &str, key: Option<&str>) {
        let running = self.processes().await;
        for kit in running {
            let Ok(list) = kit.call::<methods::DocumentList>(Caller::User, &Empty {}).await else {
                continue;
            };
            let mut open = 0;
            for document in list.documents {
                if kit.path_of(&document.document_id).as_deref() == Some(path) {
                    let params = DocumentCloseParams { document_id: document.document_id.clone(), discard_changes: Some(true) };
                    if kit.call::<methods::DocumentClose>(Caller::User, &params).await.is_ok() {
                        kit.files.closed(&kit.wire_id(&document.document_id));
                        self.held_data().close(&document.document_id);
                        self.replaced(&document.document_id);
                        continue;
                    }
                }
                open += 1;
            }
            if open == 0 && key.is_some() && kit.path.as_deref() == key {
                self.retire(&kit).await;
                kit.stop().await;
            }
        }
    }

    /// The workspace files open in the running headless kits, as `(kit id, path)`.
    pub async fn open_files(&self) -> Vec<(&'static str, String)> {
        let mut files = Vec::new();
        for kit in self.processes().await {
            let Ok(list) = self.in_document(kit.path.clone(), kit.call::<methods::DocumentList>(Caller::Agent, &Empty {})).await else {
                continue;
            };
            files.extend(list.documents.iter().filter_map(|document| kit.path_of(&document.document_id)).map(|path| (kit.definition.id, path)));
        }
        files
    }

    /// Saves the document to its file. A read of the document that fails after the file was saved
    /// is an error that says the file was saved ([`KitManager::save_checked`] tells the two apart).
    pub async fn save(&self, caller: Caller, kit_id: &str, document_id: &str) -> Result<DocumentView, KitError> {
        self.save_checked(caller, kit_id, document_id).await.map_err(|failure| match failure {
            SaveFailure::NotSaved(error) => error,
            SaveFailure::Unread(error) => KitError::Saved(Box::new(error)),
        })
    }

    /// [`KitManager::save`], saying whether the file was saved when it fails.
    pub(crate) async fn save_checked(&self, caller: Caller, kit_id: &str, document_id: &str) -> Result<DocumentView, SaveFailure> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.save_inner(caller, kit_id, document_id)).await
    }

    async fn save_inner(&self, caller: Caller, kit_id: &str, document_id: &str) -> Result<DocumentView, SaveFailure> {
        let kit = self.definition(kit_id).map_err(SaveFailure::NotSaved)?;
        let inner = document_id;
        let params = DocumentRef { document_id: inner.to_owned() };
        // The document's data is pending from before the file is written until it is kept, apart
        // from the file's dirtiness: a failure on the way leaves it marked.
        if let Ok(running) = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await
            && let Some(path) = running.path_of(document_id).filter(|path| !path.starts_with(".kition/"))
        {
            self.held_data().mark_pending(document_id, &path, &running.incarnation(document_id));
        }
        let (running, _) = self.call::<methods::DocumentSave>(kit, caller, &params).await.map_err(SaveFailure::NotSaved)?;
        self.wrote(&running, document_id);
        // The file is saved from here on: a failure is no longer "not saved". Its data is kept
        // whether or not the document reads after it.
        // A file Kition keeps itself (a draft's copy under `.kition/`) has no document data.
        let path = running.path_of(document_id).filter(|path| !path.starts_with(".kition/"));
        let mut warnings = Vec::new();
        if let Some(path) = &path {
            warnings.extend(crate::document_data::keep(self, kit, &running, path, document_id).await);
            let _ = self.inner.saves.send(SavedFile { kit_id: kit.id, path: path.clone(), document_id: document_id.to_owned() });
        }
        let mut view = self.document(caller, kit_id, document_id).await.map_err(SaveFailure::Unread)?;
        view.warnings.extend(warnings);
        Ok(view)
    }

    /// Saves the document to the workspace file `path` (a new file, or one it replaces), which it
    /// then lives in; `format` is the file's by default.
    pub async fn save_as(&self, caller: Caller, kit_id: &str, document_id: &str, path: &str, format: Option<&str>) -> Result<DocumentView, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.save_as_inner(caller, kit_id, document_id, path, format)).await
    }

    async fn save_as_inner(
        &self,
        caller: Caller,
        kit_id: &str,
        document_id: &str,
        path: &str,
        format: Option<&str>,
    ) -> Result<DocumentView, KitError> {
        let kit = self.definition(kit_id)?;
        let running = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await?;
        let handle = self.document_grant(&running, path, false, false)?.handle;
        let mut warnings = Vec::new();
        let from = running.path_of(document_id);
        // The comments held apart from the document go with it.
        if let Some(from) = &from {
            warnings.extend(crate::document_data::bring_back(self, kit, &running, from, document_id).await.err());
        }
        let params = DocumentSaveAsParams { document_id: document_id.to_owned(), file: handle.clone(), format: format.map(str::to_owned) };
        let (running, _) = self.call::<methods::DocumentSaveAs>(kit, caller, &params).await?;
        // The target is written from here on: a failure after it says so ([`KitError::Saved`]).
        running.files.opened(&running.wire_id(document_id), &handle);
        if let Some(route) = self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).get_mut(document_id) {
            route.path = Some(path.to_owned());
        }
        self.wrote(&running, document_id);
        // An encrypted document's new file opens with the password of the one it came from.
        if let (Some(from), Some(to)) = (from, running.path_of(document_id)) {
            let mut passwords = self.passwords();
            if let Some(password) = passwords.files.get(&from).cloned() {
                passwords.files.insert(to, password);
            }
        }
        let saved = |error: KitError| KitError::Saved(Box::new(error));
        if let Some(path) = running.path_of(document_id).filter(|path| !path.starts_with(".kition/")) {
            self.held_data().mark_pending(document_id, &path, &running.incarnation(document_id));
            warnings.extend(crate::document_data::keep(self, kit, &running, &path, document_id).await);
            let _ = self.inner.saves.send(SavedFile { kit_id: kit.id, path, document_id: document_id.to_owned() });
        }
        let mut view = self.document(caller, kit_id, document_id).await.map_err(saved)?;
        view.warnings.extend(warnings);
        if view.path != running.path {
            // Retire the old file's worker after Save As. Its source slot can then open the old
            // file independently; this public document id reopens the destination on next use.
            // The document that moved is not kept again here: its file is written and its data was
            // kept above, or not (the save's warning says why); the destination reopens it.
            let (persisted, unkept) = self.persist_drafts(&running).await;
            if let Some((_, error)) = unkept.into_iter().next() {
                return Err(saved(KitError::Unavailable(error)));
            }
            let unsaved = self.save_dirty(&running, &persisted, Some(document_id)).await.map_err(|error| saved(KitError::from_client(kit, error)))?;
            if let Some((_, unsaved)) = unsaved.into_iter().next() {
                return Err(saved(match unsaved {
                    Unsaved::Work(error) => KitError::from_client(kit, error),
                    Unsaved::Comments(why) => KitError::Unavailable(why),
                }));
            }
            running.stop().await;
            self.retire(&running).await;
            if let Some(route) = self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).get_mut(document_id) {
                route.slot = format!("{}:{}", kit.id, view.path.as_deref().unwrap_or_default());
            }
        }
        Ok(view)
    }

    /// `template.instantiate` (Kit Process Protocol section 5.7, `KitTemplates 1.0`): the new
    /// workspace file `path` made from the workspace file `template` by `kit` (by default the kit
    /// that opens the template), with a `create` handle (it never replaces a file) and a `read`
    /// handle on the template and on `assets`. The kit writes the document, or a package of it with
    /// the attachments it refers to; the service then settles it into the workspace
    /// ([`crate::template_store::settle`]): the objects go to `.kition/objects/`, one the store
    /// holds is neither copied nor missing, the file is the plain document, and a kept comments part
    /// of a format whose files hold none is its comments part in the document data.
    pub async fn instantiate(
        &self,
        caller: Caller,
        kit: Option<&str>,
        template: &str,
        path: &str,
        request: TemplateRequest,
    ) -> Result<kition_kit_process_protocol::TemplateInstantiateResult, KitError> {
        let inside = |path: &str| -> Result<String, KitError> {
            self.relative(&self.resolve(path)?).ok_or_else(|| KitError::NotAllowed(format!("`{path}` is outside the workspace")))
        };
        let template = inside(template)?;
        let kit = match kit {
            Some(id) => self.definition(id)?,
            None => self.kit_for_path(&template).ok_or_else(|| KitError::InvalidPath(format!("no kit opens `{template}`: name the kit")))?,
        };
        if !self.resolve(&template)?.is_file() {
            return Err(KitError::InvalidPath(format!("`{template}` does not exist")));
        }
        let target = inside(path)?;
        if self.resolve(&target)?.symlink_metadata().is_ok() {
            return Err(KitError::InvalidPath(format!("`{target}` exists: a new document never replaces a file")));
        }
        // Read from the disk, so an editor that has it open changes nothing.
        if caller == Caller::Agent {
            [Some(template.as_str()), request.assets.as_deref()].into_iter().flatten().try_for_each(|read| self.refuse_to_agent(read))?;
        }
        let running = self.running_at(kit, None).await?;
        // H19: a kit that does not list the feature is not asked; it makes no document from a template.
        if !running.templates {
            return Err(KitError::Kit {
                reason: Some(ErrorReason::TemplateUnsupported),
                message: format!(
                    "{} makes no documents from templates: it does not list the feature {}",
                    kit.name,
                    kition_kit_process_protocol::TEMPLATE_FEATURE
                ),
                errors: Vec::new(),
                step: None,
            });
        }
        let granted = |stat: Result<FileStat, kition_kit_host::files::FileError>| stat.map(|stat| stat.handle).map_err(|error| granted_error(&error));
        let assets = match request.assets.as_deref() {
            Some(assets) => Some(granted(running.files.document(&inside(assets)?, true, false))?),
            None => None,
        };
        let params = kition_kit_process_protocol::TemplateInstantiateParams {
            file: granted(running.files.document(&template, true, false))?,
            target: granted(running.files.export(&target))?,
            properties: request.properties,
            comments: request.comments,
            assets,
        };
        let made = running.call::<methods::TemplateInstantiate>(caller, &params).await.map_err(|error| KitError::from_client(kit, error))?;
        let workspace = self.workspace()?.to_path_buf();
        let target = self.resolve(&target)?;
        crate::template_store::settle(&workspace, &target, self.store_lock().map(|lock| lock.as_ref()), made).map_err(KitError::Unavailable)
    }

    /// The document's file read again, its unsaved edits dropped: how a conflict is resolved in
    /// favour of the file (Kit Process Protocol section 5).
    pub async fn reload(&self, kit_id: &str, document_id: &str) -> Result<DocumentView, KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.reload_inner(kit_id, document_id)).await
    }

    async fn reload_inner(&self, kit_id: &str, document_id: &str) -> Result<DocumentView, KitError> {
        let kit = self.definition(kit_id)?;
        let version = |running: &RunningKit| running.path_of(document_id).and_then(|path| self.version_for(running, &path));
        let file = |running: &RunningKit| running.path_of(document_id).filter(|path| !path.starts_with(".kition/"));
        let held = self.running_for(kit, &serde_json::json!({ "documentId": document_id })).await.ok();
        // The comments a save did not keep beside the file are in this document alone: one that cannot
        // list them is not read again.
        if let Some(running) = &held
            && let Some(path) = file(running)
        {
            crate::document_data::take_out(self, kit, running, &path, document_id).await.map_err(|why| not_reread(&why))?;
        }
        // The document is replaced: what it read does not hold for the one read again.
        self.replaced(document_id);
        let before = held.as_deref().and_then(version);
        let (running, state) = self.call::<methods::DocumentReload>(kit, Caller::User, &DocumentRef { document_id: document_id.to_owned() }).await?;
        self.inner.reads.opened(document_id, state.dirty, before, version(&running));
        if let Some(path) = file(&running) {
            self.bring_data(kit, &running, &path, document_id).await?;
        }
        self.view(kit, &running, Caller::User, state).await
    }

    /// Before `file.open` of the workspace file `path`: a kit reads a clean document of it again there
    /// when the file is not the one it has, and the comments a save did not keep beside the file would go
    /// with the old text. They are held apart from it over the open; a document whose comments cannot be
    /// listed is not opened when it would be read again.
    async fn take_out_unkept(&self, kit: &'static KitDefinition, running: &RunningKit, path: &str) -> Result<(), KitError> {
        let Some(id) = self.held_data().pending_at(path) else { return Ok(()) };
        let Err(why) = crate::document_data::take_out(self, kit, running, path, &id).await else { return Ok(()) };
        if running.files.document_known(path).is_some_and(|known| self.version_for(running, path) == Some(known)) {
            return Ok(());
        }
        let list = running.call::<methods::DocumentList>(Caller::User, &Empty {}).await.map_err(|error| KitError::from_client(kit, error))?;
        if list.documents.iter().any(|document| document.document_id == id && !document.dirty) {
            return Err(not_reread(&why));
        }
        Ok(())
    }

    /// Tells the kits that hold the workspace file `path` open that it changed on disk: a clean
    /// document is read again, one with unsaved edits is marked in conflict.
    pub async fn changed_on_disk(&self, path: &str) {
        let key = self.document_key(&serde_json::json!({ "path": path }));
        self.in_document(key, self.changed_on_disk_inner(path)).await;
    }

    async fn changed_on_disk_inner(&self, path: &str) {
        let running = self.processes().await;
        for kit in running {
            let Ok(list) = kit.call::<methods::DocumentList>(Caller::User, &Empty {}).await else {
                continue;
            };
            for document in list.documents.iter().filter(|document| kit.path_of(&document.document_id).as_deref() == Some(path)) {
                let id = &document.document_id;
                let data = !document.dirty && !path.starts_with(".kition/");
                // A clean document with data a save did not keep (comments only the document data
                // holds) would lose them to the reread: they are held apart from it over the reread;
                // when they cannot be listed, the kit is not told, so the document keeps them.
                if data && let Err(why) = crate::document_data::take_out(self, kit.definition, &kit, path, id).await {
                    eprintln!("[kition] {}: {path} changed on disk; {}", kit.definition.id, not_reread(&why));
                    continue;
                }
                // A clean document is read again from its file whatever changed in it.
                if document.dirty {
                    self.inner.reads.forget(id);
                } else {
                    self.inner.reads.read_again(id, None);
                }
                let _ = kit.host.notify::<methods::DocumentDidChangeOnDisk>(&DocumentRef { document_id: kit.wire_id(id) }).await;
                // A clean document is read again from its file: what it read of the document data
                // does not hold for it, so it reads that again (the kit takes this request after the
                // notification, on the same connection). One with unsaved work keeps its record.
                if data && (self.held_data().has_taken(path) || !self.held_data().pending(id)) {
                    self.held_data().forget(id);
                    if let Err(error) = self.bring_data(kit.definition, &kit, path, id).await {
                        eprintln!("[kition] {}: {path} changed on disk; {error}", kit.definition.id);
                    }
                }
            }
        }
    }

    /// Hears every headless save of a workspace file from now on.
    pub fn subscribe_saves(&self) -> tokio::sync::broadcast::Receiver<SavedFile> {
        self.inner.saves.subscribe()
    }

    pub async fn close(&self, kit_id: &str, document_id: &str, discard_changes: bool) -> Result<(), KitError> {
        let key = self.document_key(&serde_json::json!({ "documentId": document_id }));
        self.in_document(key, self.close_inner(kit_id, document_id, discard_changes)).await
    }

    async fn close_inner(&self, kit_id: &str, document_id: &str, discard_changes: bool) -> Result<(), KitError> {
        let kit = self.definition(kit_id)?;
        let inner = document_id;
        let params = DocumentCloseParams { document_id: inner.to_owned(), discard_changes: Some(discard_changes) };
        let (running, _) = self.call::<methods::DocumentClose>(kit, Caller::User, &params).await?;
        running.files.closed(&running.wire_id(inner));
        self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).remove(inner);
        self.held_data().close(inner);
        self.replaced(inner);
        Ok(())
    }

    /// Writes `bytes` to the workspace file `path`, whole or not at all
    /// ([`kition_kit_host::files::write_whole`]). `write` says what the write may do: a
    /// save replaces only the document it names, which some kit edits, and none that changed since the
    /// version it names or holds other content than it names, as it is asked ([`FileWrite::Save`];
    /// `ErrorReason::FileConflict`); any other write makes a new
    /// file and never replaces one (the in-page editors' `host/write` modes, Kit UI protocol). So
    /// one kit's editor never overwrites another file, its own kind or another kit's. The file a
    /// save replaces is kept unless Kition wrote it (document-data standard, D20). Answers the file as
    /// this call wrote it, whatever another program did with it since.
    pub fn write_file(&self, path: &str, bytes: &[u8], write: FileWrite<'_>) -> Result<std::fs::Metadata, KitError> {
        let edited = self.editor_for_path(path).is_some();
        let target = self.resolve(path)?;
        match write {
            FileWrite::Save { document, .. } => {
                if !edited {
                    return Err(KitError::InvalidPath(format!("no kit edits `{path}`")));
                }
                if self.resolve(document)? != target {
                    return Err(KitError::InvalidPath(format!("`{path}` is not `{document}`, the document this save is for")));
                }
            }
            FileWrite::New => {
                let extension = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
                let export = self.kits().iter().any(|(kit, _)| kit.exports.contains(&extension.as_str()));
                if !edited && !export {
                    return Err(KitError::InvalidPath(format!("no kit edits `{path}`")));
                }
                if target.exists() {
                    return Err(taken(path));
                }
            }
        }
        let missing = || KitError::InvalidPath(format!("the folder of `{path}` does not exist"));
        let parent = target.parent().ok_or_else(missing)?;
        if !parent.is_dir() {
            // A new file may start a folder of its own (an image pasted into a note goes to the
            // note's attachments folder); a save writes over its document where it is.
            match write {
                FileWrite::New => self.make_folders(path, parent)?,
                FileWrite::Save { expected: None, sha256: None, .. } => return Err(missing()),
                // Moved or deleted with its folder: told below, as one gone from it is.
                FileWrite::Save { .. } => {}
            }
        }
        let new = matches!(write, FileWrite::New);
        let still = || match write {
            FileWrite::Save { expected, sha256, .. } => {
                expected.is_none_or(|expected| expected.allows(&target)) && sha256.is_none_or(|sha256| holds(&target, sha256))
            }
            FileWrite::New => true,
        };
        let changed = || KitError::Kit {
            reason: Some(ErrorReason::FileConflict),
            message: format!("`{path}` changed since the editor read it: reload it, or save elsewhere"),
            errors: Vec::new(),
            step: None,
        };
        if !still() {
            return Err(changed());
        }
        let commits = self.inner.originals.as_deref().map(|originals| originals as &dyn kition_kit_host::files::Commits);
        if let Some(commits) = commits.filter(|_| !new) {
            commits.replacing(&target, matches!(write, FileWrite::Save { protects: true, .. }));
        }
        // Asked again once the bytes are on the disk: a large file takes a while.
        let written = kition_kit_host::files::write_whole_if(&target, bytes, new, still).map_err(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists if new => taken(path),
            kind => KitError::Kit {
                reason: Some(ErrorReason::IoError),
                message: format!("could not save `{path}`: {kind}"),
                errors: Vec::new(),
                step: None,
            },
        })?;
        let Some(written) = written else {
            return Err(changed());
        };
        if let Some(commits) = commits {
            if new { commits.made(&target) } else { commits.replaced(&target) }
        }
        Ok(written)
    }

    /// Writes `bytes` as a new workspace file: at `path`, or under the next name no file has and no
    /// draft of a deleted one, also when another write takes a name meanwhile. Answers the path written.
    pub(crate) fn write_new_file(&self, path: &str, bytes: &[u8]) -> Result<String, KitError> {
        let exists = |candidate: &str| self.resolve(candidate).is_ok_and(|real| real.exists());
        let taken = |candidate: &str| exists(candidate) || crate::drafts::exists(self, candidate);
        loop {
            let free = crate::tools::free_name(path, taken);
            match self.write_file(&free, bytes, FileWrite::New) {
                Err(KitError::InvalidPath(_)) if exists(&free) => {}
                written => return written.map(|_| free),
            }
        }
    }

    /// Makes the missing folders of a new file at `path` (`folder`, inside the workspace): never
    /// through a link out of the workspace, and never a hidden folder.
    fn make_folders(&self, path: &str, folder: &Path) -> Result<(), KitError> {
        let workspace = self.workspace()?;
        let invalid = || KitError::InvalidPath(format!("`{path}` is not a workspace path"));
        let mut existing = folder;
        while !existing.exists() {
            existing = existing.parent().ok_or_else(invalid)?;
        }
        let real = std::fs::canonicalize(existing).map_err(|_| invalid())?;
        if !real.starts_with(workspace) || !real.is_dir() {
            return Err(invalid());
        }
        let made = folder.strip_prefix(existing).map_err(|_| invalid())?;
        if made.components().any(|part| part.as_os_str().to_string_lossy().starts_with('.')) {
            return Err(invalid());
        }
        std::fs::create_dir_all(real.join(made)).map_err(|error| KitError::Kit {
            reason: Some(ErrorReason::IoError),
            message: format!("could not make the folder of `{path}`: {}", error.kind()),
            errors: Vec::new(),
            step: None,
        })
    }

    /// [`KitManager::make_folders`], answering the folders it made, outermost first, so a
    /// failed create can take them away again.
    fn make_missing_folders(&self, path: &str, folder: &Path) -> Result<Vec<PathBuf>, KitError> {
        let missing: Vec<PathBuf> = folder.ancestors().take_while(|folder| !folder.exists()).map(Path::to_path_buf).collect();
        self.make_folders(path, folder)?;
        Ok(missing.into_iter().rev().collect())
    }

    /// Asks every running kit to exit, its unsaved work saved first. A document whose file cannot take
    /// it (another program changed it meanwhile) is saved as a new file beside it. The answer is what
    /// was kept nowhere, one line for each: a host says it to the person and ends as failed.
    ///
    /// The calls that still run are waited for first ([`TURNS`]), so what is saved is what a call left,
    /// not what it is doing; one that comes later finds no turn before the host is done.
    pub async fn shutdown(&self) -> Vec<String> {
        let mut stopping: Vec<Arc<RunningKit>> = self.inner.running.lock().await.values().cloned().collect();
        stopping.extend(self.inner.lent.lock().await.values().cloned());
        let mut turns: HashMap<String, crate::control::Ticket> = HashMap::new();
        for kit in &stopping {
            turns.entry(kit.key()).or_insert_with_key(|key| self.inner.documents.reserve(key));
        }
        let until = tokio::time::Instant::now() + TURNS;
        let mut lost = Vec::new();
        for kit in stopping {
            let key = kit.key();
            if let Some(turn) = turns.get_mut(&key)
                && tokio::time::timeout_at(until, turn.enter()).await.is_err()
            {
                eprintln!("[kition] {}: stopping while a call runs on `{key}`", kit.definition.id);
            }
            let kept = Box::pin(self.keep_work(&kit));
            lost.extend(crate::control::DOCUMENT.scope(crate::control::Operation::new(key), kept).await);
            kit.stop().await;
        }
        self.inner.running.lock().await.clear();
        self.inner.lent.lock().await.clear();
        lost.extend(crate::document_data::store_taken(self));
        lost
    }

    /// Saves what a stopping process holds; answers what could be kept nowhere. The process stops
    /// whatever fails, so one failure keeps nothing else from being kept.
    async fn keep_work(&self, kit: &Arc<RunningKit>) -> Vec<String> {
        // The host stopped it before, for a call that was told so.
        if kit.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped {
            return Vec::new();
        }
        let (persisted, unkept) = self.persist_drafts(kit).await;
        let mut lost: Vec<String> = unkept.iter().map(|(_, why)| why.clone()).collect();
        match self.save_dirty(kit, &persisted, None).await {
            Ok(unsaved) => {
                for (document, unsaved) in &unsaved {
                    if !unkept.iter().any(|(id, _)| *id == document.document_id) {
                        lost.extend(self.keep_unsaved(kit, document, unsaved).await);
                    }
                }
            }
            Err(error) => lost.push(format!("what it held unsaved is not known: {error}")),
        }
        for why in &lost {
            eprintln!("[kition] {}: stopping with work that was not kept: {why}", kit.definition.id);
        }
        lost.iter().map(|why| format!("{}: {why}", kit.definition.name)).collect()
    }

    /// What a stopping process could not save of `document` in its own file goes to a new file beside it,
    /// `<name> (unsaved changes).<extension>`. The answer is what is kept nowhere: the text, or the
    /// comments that the file has no place for.
    async fn keep_unsaved(&self, kit: &Arc<RunningKit>, document: &DocumentState, unsaved: &Unsaved) -> Option<String> {
        use crate::document_data::{keep, only_there};
        let id = &document.document_id;
        let Some(path) = kit.path_of(id).filter(|path| !path.starts_with(".kition/")) else {
            return match unsaved {
                Unsaved::Work(error) => Some(format!("the unsaved changes of `{}` were not kept: {error}", document.title)),
                Unsaved::Comments(_) => None,
            };
        };
        if let Unsaved::Comments(why) = unsaved {
            let lost = only_there(self, kit.definition, kit, &path, id).await;
            return lost.then(|| format!("the comments of `{path}` were not kept beside it: {why}"));
        }
        let copy = match self.save_copy(kit, id, &path).await {
            Ok(copy) => copy,
            Err(error) => return Some(format!("the unsaved changes of `{path}` were not kept: {error}")),
        };
        eprintln!("[kition] {}: `{path}` could not be saved, so its unsaved changes are in `{copy}`", kit.definition.id);
        self.held_data().mark_pending(id, &copy, &kit.incarnation(id));
        let why = keep(self, kit.definition, kit, &copy, id).await?;
        let lost = only_there(self, kit.definition, kit, &copy, id).await;
        lost.then(|| format!("the comments of `{path}` were not kept with its unsaved changes, which are in `{copy}`: {why}"))
    }

    /// Saves the document `document_id` of `path` as a new file beside it: under the first name no file
    /// has, also when another program takes one meanwhile. Answers its path.
    async fn save_copy(&self, kit: &Arc<RunningKit>, document_id: &str, path: &str) -> Result<String, KitError> {
        // The comments held apart from the document go with it.
        let _ = crate::document_data::bring_back(self, kit.definition, kit, path, document_id).await;
        let (folder, name) = path.rsplit_once('/').map_or(("", path), |(folder, name)| (folder, name));
        let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
        for number in 1..100 {
            let count = if number == 1 { String::new() } else { format!(" {number}") };
            let name = format!("{stem} (unsaved changes{count}).{extension}");
            let copy = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            match self.resolve(&copy)?.symlink_metadata() {
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(KitError::Kit {
                        reason: Some(ErrorReason::IoError),
                        message: format!("could not look for `{copy}`: {}", error.kind()),
                        errors: Vec::new(),
                        step: None,
                    });
                }
            }
            match self.save_as_new(kit, document_id, &copy).await {
                Ok(()) => return Ok(copy),
                Err(KitError::Kit { reason: Some(ErrorReason::FileConflict), .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Err(KitError::Unavailable(format!("`{path}` has too many files of unsaved changes beside it")))
    }

    /// `file.saveAs` to the new file `path`, which replaces none: a file that is there now, or comes
    /// there before the kit commits, is a `file_conflict`.
    async fn save_as_new(&self, kit: &Arc<RunningKit>, document_id: &str, path: &str) -> Result<(), KitError> {
        let grant = self.document_grant(kit, path, false, false)?;
        if grant.version.is_some() || !grant.rights.contains(&Right::Create) {
            return Err(KitError::Kit {
                reason: Some(ErrorReason::FileConflict),
                message: format!("`{path}` exists"),
                errors: Vec::new(),
                step: None,
            });
        }
        let params = DocumentSaveAsParams { document_id: document_id.to_owned(), file: grant.handle.clone(), format: None };
        kit.call::<methods::DocumentSaveAs>(Caller::User, &params).await.map_err(|error| KitError::from_client(kit.definition, error))?;
        kit.files.opened(&kit.wire_id(document_id), &grant.handle);
        Ok(())
    }

    /// Saves the process's dirty documents to their files and keeps their document data, as a save
    /// does (`document_data::keep`): shared by idle reclaim, shutdown and the retirement after Save
    /// As. A clean document whose data a save did not keep is kept now too. The answer is what is not
    /// kept, of every document: a dirty one with no file of its own that was not stored, a save that
    /// failed, data that was not kept. Idle reclaim then keeps the process (and its unsaved work)
    /// running. `moved` is the document a Save As just wrote elsewhere, which is left as that save left
    /// it.
    async fn save_dirty(
        &self,
        kit: &Arc<RunningKit>,
        persisted: &[String],
        moved: Option<&str>,
    ) -> Result<Vec<(DocumentState, Unsaved)>, ClientError> {
        let list: DocumentListResult = serde_json::from_value(kit.exchange(Caller::User, "file.list", serde_json::json!({})).await?)?;
        let mut unsaved = Vec::new();
        for document in list.documents.into_iter().filter(|document| moved != Some(document.document_id.as_str())) {
            if let Err(error) = self.save_one_dirty(kit, &document, persisted).await {
                unsaved.push((document, error));
            }
        }
        Ok(unsaved)
    }

    /// [`KitManager::save_dirty`] for one document of the process.
    async fn save_one_dirty(&self, kit: &Arc<RunningKit>, document: &DocumentState, persisted: &[String]) -> Result<(), Unsaved> {
        let pending = self.held_data().pending(&document.document_id);
        if !document.dirty && !pending {
            return Ok(());
        }
        // KDM state drafts are persisted by drafts::persist before this routine is called.
        if kit.files.handle_of(&kit.wire_id(&document.document_id)).is_none() {
            if document.dirty && !persisted.contains(&document.document_id) {
                return Err(Unsaved::Work(ClientError::Rpc(kition_kit_process_protocol::RpcError::kit_detail(
                    ErrorReason::DocumentDirty,
                    "a dirty document has no persisted backing",
                ))));
            }
            return Ok(());
        }
        let path = kit.path_of(&document.document_id).filter(|path| !path.starts_with(".kition/"));
        if document.dirty {
            if let Some(path) = &path {
                self.held_data().mark_pending(&document.document_id, path, &kit.incarnation(&document.document_id));
            }
            let save = serde_json::json!({ "documentId": document.document_id });
            kit.exchange(Caller::User, "file.save", save).await.map_err(Unsaved::Work)?;
            self.wrote(kit, &document.document_id);
        }
        if let Some(path) = path {
            let unkept = crate::document_data::keep(self, kit.definition, kit, &path, &document.document_id).await;
            if document.dirty {
                let _ = kit.saves.send(SavedFile { kit_id: kit.definition.id, path, document_id: document.document_id.clone() });
            }
            if let Some(why) = unkept {
                return Err(Unsaved::Comments(why));
            }
        }
        Ok(())
    }

    /// Stores the KDM state drafts the process holds: the ones with nothing left to store, and the
    /// others with why not. A draft another process merged or discarded has nothing to store.
    async fn persist_drafts(&self, kit: &RunningKit) -> (Vec<String>, Vec<(String, String)>) {
        let mut persisted = Vec::new();
        let mut unkept = Vec::new();
        let drafts: Vec<(String, String)> =
            self.inner.draft_documents.lock().await.iter().map(|(path, held)| (path.clone(), held.id.clone())).collect();
        for (path, id) in drafts {
            let belongs = self.inner.routes.lock().unwrap_or_else(PoisonError::into_inner).get(&id).is_some_and(|route| route.slot == kit.slot);
            if !belongs {
                continue;
            }
            if !crate::drafts::is_gone(self, &path)
                && let Err(error) = crate::drafts::flush(self, kit.definition, &path, &id).await
            {
                unkept.push((id, format!("the draft of `{path}` was not kept: {}", error.message)));
                continue;
            }
            persisted.push(id);
        }
        (persisted, unkept)
    }

    async fn reclaim(&self, kit: &Arc<RunningKit>) {
        let due = || {
            let activity = kit.activity.lock().unwrap_or_else(PoisonError::into_inner);
            let reviewed = || self.inner.reviews.lock().unwrap_or_else(PoisonError::into_inner).get(kit.definition.id).is_none_or(|left| *left == 0);
            !activity.stopped
                && (crate::control::idle_due(activity.active, activity.last.elapsed(), kit.limits.idle_timeout)
                    || kit.lent && activity.active == 0 && reviewed())
        };
        if !due() {
            return;
        }
        // Use the same document admission gate as calls, so reclaim cannot split a transaction.
        let key = kit.key();
        let mut ticket = self.inner.documents.reserve(&key);
        ticket.enter().await;
        if !due() {
            return;
        }
        let saved = crate::control::DOCUMENT
            .scope(crate::control::Operation::new(key), async {
                let (persisted, unkept) = self.persist_drafts(kit).await;
                self.save_dirty(kit, &persisted, None).await.is_ok_and(|unsaved| unsaved.is_empty()) && unkept.is_empty()
            })
            .await;
        if !saved {
            kit.activity.lock().unwrap_or_else(PoisonError::into_inner).last = std::time::Instant::now();
            return;
        }
        {
            let mut activity = kit.activity.lock().unwrap_or_else(PoisonError::into_inner);
            if activity.active != 0 {
                return;
            }
            activity.stopped = true;
        }
        kit.stop().await;
        self.retire(kit).await;
    }

    /// Resolves a workspace-relative path without letting it leave the workspace.
    /// A workspace path from a person or an agent, as a file system path. It is refused, the same
    /// way whether the file exists or not (KHP A29), when it leaves the workspace (`..`, an
    /// absolute path, or a symbolic link out) or has a hidden segment (`.git/`, `.env`, Kition's
    /// own `.kition/`): [`KitError::NotAllowed`].
    pub fn resolve(&self, path: &str) -> Result<PathBuf, KitError> {
        self.resolve_in(path, false)
    }

    /// [`KitManager::resolve`] for a path Kition makes itself, which may be under `.kition/`
    /// (drafts).
    pub(crate) fn resolve_own(&self, path: &str) -> Result<PathBuf, KitError> {
        self.resolve_in(path, true)
    }

    fn resolve_in(&self, path: &str, own: bool) -> Result<PathBuf, KitError> {
        let workspace = self.workspace()?;
        let outside = || KitError::NotAllowed(format!("`{path}` is outside the workspace"));
        let given = path.trim();
        // The spaces around a path are not part of it, so a file whose own path begins or ends with one
        // cannot be named: never its neighbour in its place.
        if given.len() != path.len() && !given.is_empty() && std::fs::symlink_metadata(workspace.join(path)).is_ok() && !cfg!(windows) {
            return Err(KitError::InvalidPath(format!("the path `{path}` begins or ends with a space: rename the file or folder without it first")));
        }
        // An absolute path is a workspace path only when it lies in the workspace.
        let relative = if Path::new(given).is_absolute() {
            let absolute = Path::new(given);
            let existing = absolute.ancestors().find(|ancestor| ancestor.exists()).ok_or_else(outside)?;
            let real = std::fs::canonicalize(existing).map_err(|_| outside())?;
            let rest = absolute.strip_prefix(existing).map_err(|_| outside())?;
            let inside = real.strip_prefix(workspace).map_err(|_| outside())?;
            // Joining nothing to the path of a file that exists would end it with a separator.
            let inside = if rest.as_os_str().is_empty() { inside.to_path_buf() } else { inside.join(rest) };
            inside.to_str().ok_or_else(outside)?.replace(std::path::MAIN_SEPARATOR, "/")
        } else {
            given.to_owned()
        };
        let trimmed = relative.as_str();
        if trimmed.is_empty() || trimmed.contains('\\') {
            return Err(KitError::InvalidPath(format!("`{path}` is not a workspace path")));
        }
        let mut absolute = workspace.to_path_buf();
        for part in trimmed.split('/') {
            if part.is_empty() || part == "." || part == ".." || Path::new(part).is_absolute() {
                return Err(outside());
            }
            if part.starts_with('.') && !own {
                return Err(KitError::NotAllowed(format!("`{path}` names a hidden file or folder")));
            }
            absolute.push(part);
        }
        // Where the path really leads: its nearest existing folder, resolved, so a link out of
        // the workspace is refused for a new file too, and a link into a hidden folder (the
        // host's own `.kition/`) is refused as the hidden path itself would be.
        let hidden = |real: &Path| {
            !own && real
                .strip_prefix(workspace)
                .is_ok_and(|inside| inside.components().any(|part| part.as_os_str().to_string_lossy().starts_with('.')))
        };
        let existing = absolute.ancestors().find(|ancestor| ancestor.exists()).unwrap_or(workspace);
        match std::fs::canonicalize(existing) {
            Ok(real) if real.starts_with(workspace) && !hidden(&real) => Ok(match std::fs::canonicalize(&absolute) {
                Ok(real) => real,
                Err(_) => absolute,
            }),
            Ok(real) if real.starts_with(workspace) => Err(KitError::NotAllowed(format!("`{path}` leads to a hidden file or folder"))),
            _ => Err(outside()),
        }
    }

    /// The workspace path of the file `given` names: as given when it is relative, and an absolute
    /// path inside the workspace made relative to it. `None` for a path [`KitManager::resolve`]
    /// refuses and for a host's file handle.
    pub(crate) fn workspace_path(&self, given: &str) -> Option<String> {
        if kition_kit::host::is_handle(given) {
            return None;
        }
        let file = self.resolve(given).ok()?;
        if Path::new(given.trim()).is_absolute() { self.relative(&file) } else { Some(given.trim().to_owned()) }
    }

    /// An absolute path inside the workspace as a workspace path, `/`-separated.
    fn relative(&self, path: &Path) -> Option<String> {
        let workspace = self.inner.workspace.as_deref()?;
        let real = std::fs::canonicalize(path).ok().or_else(|| Some(std::fs::canonicalize(path.parent()?).ok()?.join(path.file_name()?)))?;
        let relative = real.strip_prefix(workspace).ok()?;
        let parts: Option<Vec<&str>> = relative
            .components()
            .map(|component| match component {
                Component::Normal(part) => part.to_str(),
                _ => None,
            })
            .collect();
        Some(parts?.join("/"))
    }
}

/// A document whose comments no save kept, and which could not list them (`why`).
fn not_reread(why: &str) -> KitError {
    KitError::Unavailable(format!(
        "the document is not read again from its file, as that would drop the comments a save did not keep beside it ({why}); save it, or close it to let them go"
    ))
}

/// Takes away the folders a failed create made (outermost first in `made`), innermost first,
/// each only while it is still empty.
fn remove_made_folders(made: &[PathBuf]) {
    for folder in made.iter().rev() {
        if std::fs::remove_dir(folder).is_err() {
            return;
        }
    }
}

fn watch_idle(manager: std::sync::Weak<Inner>, watched: std::sync::Weak<RunningKit>) {
    // A named, type-erased task boundary keeps lifecycle maintenance separate from the async
    // launch future (maintenance itself can issue a request that restarts a process).
    let future: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> = Box::pin(async move {
        loop {
            let interval = watched
                .upgrade()
                .map(|kit| kit.limits.idle_timeout.min(std::time::Duration::from_secs(1)))
                .unwrap_or(std::time::Duration::from_secs(1));
            tokio::time::sleep(interval).await;
            let (Some(inner), Some(kit)) = (manager.upgrade(), watched.upgrade()) else { break };
            if kit.host.is_closed() || kit.activity.lock().unwrap_or_else(PoisonError::into_inner).stopped {
                break;
            }
            KitManager { inner }.reclaim(&kit).await;
        }
    });
    tokio::spawn(future);
}

async fn watch_notifications(host: Arc<KitClient>, versions: Versions) {
    while let Some(notification) = host.next_notification().await {
        if notification.method != methods::DocumentDidChangeState::NAME {
            continue;
        }
        let Some(id) = notification.params.as_ref().and_then(|params| params.get("documentId")).and_then(Value::as_str) else {
            continue;
        };
        *versions.lock().unwrap_or_else(PoisonError::into_inner).entry(id.to_owned()).or_default() += 1;
    }
}

/// How much of `query` is spelled in `text`: the share of the query's three-letter pieces
/// (`mp4` → ` mp`, `mp4`, `p4 `) that occur in `text`, 0 to 1.
fn spelling(query: &str, text: &str) -> f64 {
    let pieces = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .flat_map(|word| {
                let padded: Vec<char> = format!(" {word} ").chars().collect();
                padded.windows(3).map(|w| w.iter().collect::<String>()).collect::<Vec<_>>()
            })
            .collect()
    };
    let wanted = pieces(query);
    if wanted.is_empty() {
        return 0.0;
    }
    let have = pieces(text);
    wanted.iter().filter(|piece| have.contains(piece)).count() as f64 / wanted.len() as f64
}

/// The searches a query of `<prefix>_commands` makes: one for each phrase between commas, semicolons
/// and line ends, and where a phrase writes several command ids (`text.insert text.delete`), one for
/// each id and one for its other words. A model asks for all it is about to use in one call.
pub(crate) fn searches(query: &str) -> Vec<String> {
    let id = |word: &&str| word.split_once('.').is_some_and(|(group, name)| [group, name].iter().all(|part| part.starts_with(char::is_alphabetic)));
    let mut out: Vec<String> = Vec::new();
    for phrase in query.split([',', ';', '\n']).map(str::trim).filter(|phrase| !phrase.is_empty()) {
        let (ids, words): (Vec<&str>, Vec<&str>) = phrase.split_whitespace().partition(id);
        if ids.len() < 2 {
            out.push(phrase.to_owned());
        } else {
            out.extend(ids.into_iter().map(str::to_owned));
            out.extend((!words.is_empty()).then(|| words.join(" ")));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|search| seen.insert(search.clone()));
    out
}

/// What `query` finds in `commands`, a kit's whole list (its program's, or its open editor's), the best
/// first; all of them for an empty one.
pub(crate) fn found(commands: &[CommandInfo], query: &str) -> Vec<CommandView> {
    let searches = searches(query);
    let mut answers: Vec<Vec<CommandView>> = searches.iter().map(|search| ranked(commands, search)).collect();
    if answers.len() <= 1 {
        return answers.pop().unwrap_or_else(|| ranked(commands, ""));
    }
    // Several searches in one query: the best of each, then the second of each, once each; of a
    // command's id, that command alone.
    for (search, answer) in searches.iter().zip(&mut answers) {
        if answer.iter().any(|command| command.id == *search) {
            answer.retain(|command| command.id == *search);
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for place in 0..answers.iter().map(Vec::len).max().unwrap_or(0) {
        for answer in &answers {
            if let Some(command) = answer.get(place).filter(|command| seen.insert(command.id.clone())) {
                found.push(CommandView { closest: false, ..command.clone() });
            }
        }
    }
    found
}

/// The commands a search finds, the best first.
fn ranked(commands: &[CommandInfo], query: &str) -> Vec<CommandView> {
    // Ranked, not all-words: each command scores the words of the query it contains (in its
    // id, title, description or menu, with a few synonyms and plurals); the best come first.
    // A query no command shares a word with still answers the closest commands, never none.
    let terms: Vec<Vec<String>> = query.split_whitespace().map(|term| search_variants(&term.to_lowercase())).collect();
    // Keywords (the effect names effect.apply takes, …) count as the description does.
    let fields: Vec<(String, String, String)> = commands
        .iter()
        .map(|command| {
            (
                command.id.to_lowercase(),
                command.title.to_lowercase(),
                format!("{} {:?} {}", command.description.as_deref().unwrap_or_default(), command.menu, command.keywords.join(" | ")).to_lowercase(),
            )
        })
        .collect();
    let has = |(id, title, rest): &(String, String, String), v: &str| id.contains(v) || title.contains(v) || rest.contains(v);
    let n = fields.len() as f64;
    let weights: Vec<f64> = terms
        .iter()
        .map(|variants| {
            let df = fields.iter().filter(|f| variants.iter().any(|v| has(f, v))).count() as f64;
            ((n + 1.0) / (df + 1.0)).ln() + 0.1
        })
        .collect();
    let mut scored: Vec<(f64, _, bool)> = commands
        .iter()
        .zip(fields.iter())
        .map(|(command, (id, title, rest))| {
            let all_words = !terms.is_empty()
                && terms
                    .iter()
                    .all(|variants| variants.iter().any(|v| id.contains(v.as_str()) || title.contains(v.as_str()) || rest.contains(v.as_str())));
            let score: f64 = terms
                .iter()
                .zip(&weights)
                .map(|(variants, weight)| {
                    let field = if variants.iter().any(|v| id.contains(v.as_str())) {
                        3.0
                    } else if variants.iter().any(|v| title.contains(v.as_str())) {
                        2.0
                    } else if variants.iter().any(|v| rest.contains(v.as_str())) {
                        1.0
                    } else if variants.iter().filter_map(|v| v.get(..4)).any(|stem| id.contains(stem) || title.contains(stem)) {
                        0.5
                    } else {
                        0.0
                    };
                    field * weight
                })
                .sum();
            (score, command, all_words)
        })
        .collect();
    let matched = terms.is_empty() || scored.iter().any(|(score, _, _)| *score > 0.0);
    if matched {
        if !terms.is_empty() {
            scored.retain(|(score, _, _)| *score > 0.0);
        }
    } else {
        // No command shares a word with the query: rank by spelling (the share of the query's
        // three-letter pieces found in the command's id and title), so the answer is the
        // closest commands, never the list's first ones (search never returns empty).
        let query = query.to_lowercase();
        for (score, command, _) in &mut scored {
            *score = spelling(&query, &format!("{} {}", command.id, command.title).to_lowercase());
        }
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .map(|(_, command, all_words)| CommandView {
            all_words,
            // The keywords the query names, so the agent sees what matched (an effect's name).
            // Those with the most of the query's words first (`gaussian blur` names Gaussian
            // Blur before the other blurs), then in the kit's order.
            matched: {
                let mut hits: Vec<(usize, &String)> = command
                    .keywords
                    .iter()
                    .map(|keyword| {
                        let keyword_lower = keyword.to_lowercase();
                        (terms.iter().filter(|variants| variants.iter().any(|v| keyword_lower.contains(v.as_str()))).count(), keyword)
                    })
                    .filter(|(words, _)| *words > 0)
                    .collect();
                hits.sort_by_key(|hit| std::cmp::Reverse(hit.0));
                hits.into_iter().take(8).map(|(_, keyword)| keyword.clone()).collect()
            },
            id: command.id.clone(),
            title: command.title.clone(),
            description: command.description.clone(),
            group: command.group.clone(),
            params: command.params.clone(),
            output: command.output.clone(),
            mutates: command.mutates,
            enabled: command.enabled,
            menu: command.menu.clone(),
            shortcut: command.shortcut.clone(),
            closest: !matched,
        })
        .collect()
}

/// A query word and the words it may be written as in a command (plural, synonyms).
fn search_variants(term: &str) -> Vec<String> {
    let mut out = vec![term.to_owned()];
    if term.len() > 3 && term.ends_with('s') {
        out.push(term[..term.len() - 1].to_owned());
    }
    let synonyms: &[(&str, &[&str])] = &[
        ("colour", &["color"]),
        ("color", &["colour", "fill"]),
        ("reorder", &["move", "order"]),
        ("remove", &["delete"]),
        ("erase", &["delete"]),
        ("copy", &["duplicate"]),
        ("enter", &["edit"]),
        ("change", &["set", "edit"]),
        ("modify", &["set", "edit"]),
        ("replace", &["set"]),
        ("values", &["data", "series"]),
        ("value", &["data", "series"]),
        ("resize", &["size", "bounds"]),
        ("position", &["move", "bounds"]),
        ("typeface", &["font"]),
        ("bigger", &["grow", "size"]),
    ];
    for (word, alts) in synonyms {
        if term == *word {
            out.extend(alts.iter().map(|a| (*a).to_owned()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// The fields that hold times are worked out once for a description, and again for another one.
    #[test]
    fn a_descriptions_time_fields_are_worked_out_once() {
        let manifest = serde_json::json!({ "id": "kit.timedonce", "name": "Timed", "version": "0.1.0", "formats": [{ "role": "edit", "extensions": ["timedonce"] }], "agent": { "prefix": "timedonce" } });
        let kit = super::KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let kits = super::KitManager::new(None, vec![(kit, None)]);
        let model = |field: &str| serde_json::json!({ "types": { "Clip": { "fields": { field: { "kind": "json", "type": "kdm.Tick" } } } } });
        assert!(kits.timed_fields("kit.timedonce").is_empty());
        kits.remember_described("kit.timedonce", &model("start"));
        let first = kits.timed_fields("kit.timedonce");
        assert!(first["Clip"].contains_key("start"), "{first:?}");
        kits.remember_described("kit.timedonce", &model("start"));
        assert!(std::sync::Arc::ptr_eq(&first, &kits.timed_fields("kit.timedonce")));
        kits.remember_described("kit.timedonce", &model("end"));
        assert!(kits.timed_fields("kit.timedonce")["Clip"].contains_key("end"));
    }

    #[test]
    fn a_query_makes_a_search_of_each_phrase_and_of_each_id() {
        let searches = |query: &str| super::searches(query);
        assert_eq!(searches("replace text"), ["replace text"]);
        assert_eq!(searches("text.insert"), ["text.insert"]);
        assert_eq!(searches("text.insert delete range"), ["text.insert delete range"], "one id is a word of its phrase");
        assert_eq!(searches("text.insert text.delete text.insert"), ["text.insert", "text.delete"]);
        assert_eq!(searches("table.row paragraph.set delete"), ["table.row", "paragraph.set", "delete"]);
        assert_eq!(searches("delete paragraph, insert paragraph,"), ["delete paragraph", "insert paragraph"]);
        assert_eq!(searches("version 1.5 of 2.0"), ["version 1.5 of 2.0"]);
        assert!(searches(" ").is_empty());
    }

    /// `regressions/issue-search-in-any-script`: a word is no text of one byte a character.
    #[test]
    fn a_word_in_any_script_is_searched_for() {
        let command = serde_json::json!({ "id": "format.set", "title": "Set Format", "group": "", "params": {}, "mutates": true, "enabled": true });
        let commands = [serde_json::from_value(command).unwrap_or_else(|error| panic!("{error}"))];
        let found = |word: &str| super::ranked(&commands, word).len();
        for word in ["格式", "格", "ячейка", "é", "🙂🙂", "formé"] {
            assert_eq!(found(word), found("zzzz"), "{word}");
        }
    }

    #[test]
    fn spelling_ranks_the_commands_a_query_spells_closest() {
        assert_eq!(super::spelling("mp4", "renderqueue.add add to render queue"), 0.0);
        assert!(super::spelling("renderqeue", "renderqueue.add add to render queue") > super::spelling("renderqeue", "layer.newtext new text layer"));
        assert_eq!(super::spelling("", "anything"), 0.0);
        assert_eq!(super::spelling("text", "layer.newtext text"), 1.0);
    }

    /// regressions/issue-space-around-name: a file whose name ends with a space was read and written as
    /// its neighbour without it.
    #[cfg(unix)]
    #[test]
    fn a_file_with_a_space_around_its_name_is_never_its_neighbour() {
        let workspace = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(workspace.path()).unwrap();
        let kits = super::KitManager::new(Some(root.clone()), Vec::new());
        std::fs::write(root.join("Plan.md"), "without").unwrap();
        // The spaces an agent leaves around a path are not part of it.
        assert_eq!(kits.resolve(" Plan.md ").unwrap(), root.join("Plan.md"));
        std::fs::write(root.join("Plan.md "), "with").unwrap();
        assert!(matches!(kits.resolve("Plan.md "), Err(super::KitError::InvalidPath(_))));
        assert_eq!(kits.resolve("Plan.md").unwrap(), root.join("Plan.md"));
        std::fs::create_dir(root.join(" Notes")).unwrap();
        std::fs::write(root.join(" Notes/a.md"), "a").unwrap();
        assert!(matches!(kits.resolve(" Notes/a.md"), Err(super::KitError::InvalidPath(_))));
    }
}
