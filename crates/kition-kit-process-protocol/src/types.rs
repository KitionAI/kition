// Copied from kition-sdk crates/kition-kit-process-protocol/src/types.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Parameter and result shapes, one per `$defs` entry in
//! `contracts/kit/kit-process-protocol.schema.json`.
//!
//! Deserialization ignores unknown fields so that clients accept additive
//! changes within a protocol version (section 12).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::jsonrpc::RequestId;
use crate::launch::Surface;

/// The empty object used by methods without parameters or results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empty {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub token: String,
    pub role: Role,
    pub client: ClientInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
    /// Host only: the services the host serves to the kit on this connection (section 5.1),
    /// among them [`HOST_SERVICE_FILES`], always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_services: Vec<String>,
    /// Protocol features the client asks for on this connection (section 4), among them
    /// [`TIME_SECONDS_FEATURE`] and [`ANSWER_PARTS_FEATURE`]. A kit answers the ones it grants in `capabilities.features` and
    /// ignores the others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

/// The feature a client asks for at `kit.initialize` (`features`) to read and write every time
/// on its connection as a JSON number of seconds, while the kit declares and stores ticks
/// (`unit: tick`, `kdm.Tick`): the kit converts at the connection ([`crate::seconds`] with the
/// `seconds` feature). A kit that grants it lists it in that connection's `capabilities.features`.
pub const TIME_SECONDS_FEATURE: &str = "time.seconds";

/// The feature a client asks for at `kit.initialize` (`features`) to get an answer longer than a
/// message in parts (`kit.answerPart`, [`crate::answer_parts`]) instead of an error. A kit that
/// grants it lists it in that connection's `capabilities.features`.
pub const ANSWER_PARTS_FEATURE: &str = "answer.parts";

/// The host serves `storage.*` to the kit (`KitFiles 1.1` FA12); every host does.
pub const HOST_SERVICE_FILES: &str = "storage";
/// The host prints (`storage.print`).
pub const HOST_SERVICE_FILES_PRINT: &str = "storage.print";
/// The host lends the fonts installed where it runs (`fonts.list`, `fonts.match`, `fonts.read`;
/// section 5.1a). A kit never reads a font folder itself (engine contract E22).
pub const HOST_SERVICE_FONTS: &str = "fonts";
/// The host gets the files of the kit's lock that are not on the machine (`resources.fetch`;
/// section 5.1b). A kit never downloads one itself.
pub const HOST_SERVICE_RESOURCES: &str = "resources";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitInfo {
    pub id: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formats {
    pub open: Vec<String>,
    pub save: Vec<String>,
    pub export: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub surfaces: Vec<Surface>,
    pub formats: Formats,
    /// Optional protocol features, for example `view.describe`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// Optional platform capabilities of the executable, as the manifest's
    /// `headless.capabilities` lists them, for example [`DOCUMENT_TEXT_CAPABILITY`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

/// The capability of a kit that answers `file.text` (`KitText 1.0`).
pub const DOCUMENT_TEXT_CAPABILITY: &str = "document-text";

/// The `limit` of a `file.text` request without one, in Unicode scalar values.
pub const DOCUMENT_TEXT_LIMIT: u64 = 1_048_576;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol_version: u32,
    pub kit: KitInfo,
    pub capabilities: Capabilities,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPreferencesParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelRequestParams {
    pub id: RequestId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentState {
    pub document_id: String,
    /// The file's display name, its last segment only (`KitFiles 1.1` FA3).
    pub name: String,
    pub title: String,
    pub format: String,
    pub read_only: bool,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The file changed since the kit read it while the document has unsaved edits: the next
    /// `file.save` fails `file_conflict` (section 5). `file.reload`, `saveAs` or a close
    /// without saving resolves it.
    pub conflict: bool,
    /// The file the next save writes opens only with a password ([`DocumentOpenParams::password`]):
    /// a host keeps nothing beside it that holds its content (document data D21). Left out when
    /// `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub encrypted: bool,
}

/// The password of an encrypted file. It is a credential: `Debug` does not show it, no error,
/// receipt or log line holds it, and nobody writes it to a file (sections 5 and 9).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Password(String);

/// By hand, because the usual error repeats the value it refuses.
impl<'de> Deserialize<'de> for Password {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self).map_err(|_| serde::de::Error::custom("a password is a string"))
    }
}

impl Password {
    pub fn new(password: impl Into<String>) -> Self {
        Self(password.into())
    }

    /// The password itself, for the engine that opens the file with it.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreateDocument {
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentOpenParams {
    /// A file handle: `read`, plus `write` unless `read_only`; with `create`, a handle whose
    /// file does not exist yet, with `create` (and `write` for the saves after the first).
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create: Option<CreateDocument>,
    /// The password of an encrypted file. A host opens a file without one first; the kit answers
    /// `password_required`, and the host opens it again with what the person gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<Password>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentListResult {
    pub documents: Vec<DocumentState>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRef {
    pub document_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSaveAsParams {
    pub document_id: String,
    /// A `create` or `write` handle; the document then lives in its file.
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentExportParams {
    pub document_id: String,
    /// A `create` handle: an export never replaces a file.
    pub file: String,
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Map<String, Value>>,
}

/// `file.identity` (section 5.6, feature [`DOCUMENT_IDENTITY_FEATURE`]): the file of a `read`
/// handle, read without opening it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentIdentityParams {
    pub file: String,
}

/// The KDM internal id (KDM `DocId`, KitModel M7) the file carries, or `None` (`null`) when it
/// carries none: the kit's files embed no KDM state, or this one has none yet. It only tells which
/// document a change belongs to; it is not the file's identity (the host gives that, its `fileId`:
/// document-data standard D17), and a host never keys document data or links by it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentIdentityResult {
    #[serde(rename = "docId")]
    pub doc_id: Option<String>,
}

/// `file.fork` (section 5.6): the file of the `read` handle `file` as a new document, written
/// to the `create` handle `target` (a fork never replaces a file).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentForkParams {
    pub file: String,
    pub target: String,
}

/// What `file.fork` wrote: the new document's KDM internal id (the kit made it; not a file
/// identity, D17), or `None` (`null`) when the file carries no KDM internal id and was written
/// unchanged; the target's display name and the version its commit answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentForkResult {
    #[serde(rename = "docId")]
    pub doc_id: Option<String>,
    pub name: String,
    pub version: String,
}

/// The feature a kit lists in `capabilities.features` (and its manifest's `headless.features`)
/// when it answers `file.identity` and `file.fork` (section 5.6).
pub const DOCUMENT_IDENTITY_FEATURE: &str = "file.identity";

/// `file.takeOutput` (section 5.7): the next chunk of a file a command answered under `outputs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentTakeOutputParams {
    pub document_id: String,
    /// The output's `id`, as the command answered it.
    pub output: String,
    /// The most bytes to answer: [`FILE_CHUNK`] when absent, and never more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u64>,
}

/// The chunk, base64: the caller takes chunks until it has the output's `size`; the kit then
/// forgets the output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentTakeOutputResult {
    pub data: String,
}

/// The feature a kit lists in `capabilities.features` (and its manifest's `headless.features`)
/// when it hands over the files a command answers under `outputs` (`file.takeOutput`, section 5.7).
pub const TAKE_OUTPUT_FEATURE: &str = "file.takeOutput";

/// What `file.save`, `file.saveAs` and `file.export` wrote: the file's display name
/// and the version its commit answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentWritten {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentCloseParams {
    pub document_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard_changes: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDidSaveParams {
    pub document_id: String,
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandInfo {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub group: String,
    /// JSON Schema (draft 2020-12) for `command.execute` params.
    pub params: Value,
    /// JSON Schema (draft 2020-12) for the command's result, when the kit says (KHP A1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    pub mutates: bool,
    pub enabled: bool,
    /// Where the command sits in the kit's menus, for example `["Layer", "New"]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub menu: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    /// Words a command search finds it by that its id, title and description do not say (the
    /// effect names `effect.apply` takes); searched, not shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandsListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandsListResult {
    pub commands: Vec<CommandInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    User,
    Agent,
    /// A change the host makes on the person's behalf (`link.retarget` after a rename); only
    /// from the host connection.
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandsExecuteParams {
    pub document_id: String,
    pub command: String,
    pub params: Map<String, Value>,
    pub origin: Origin,
    /// With origin `system`: the host feature that writes (`emailsync`), for the document's
    /// history; [`SYSTEM_LABEL`] when absent. With origin `agent`, to a kit that lists
    /// [`AGENT_LABEL_FEATURE`]: the agent's own name on the host (`claude-code-x3k9`), which the kit
    /// records with the change and writes as the display name of the agent's comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_label: Option<String>,
}

/// The label of a `system` change whose host names no feature.
pub const SYSTEM_LABEL: &str = "host";

/// The protocol feature (`kit.initialize` `capabilities.features`) of a kit that takes
/// `originLabel` with origin `agent`: the agent's own name. A host sends it only to such a kit.
pub const AGENT_LABEL_FEATURE: &str = "command.agentLabel";

/// Whether `label` may name a host feature: 1 to 64 ASCII letters, digits, `-`, `_` and `.`.
pub fn is_origin_label(label: &str) -> bool {
    !label.is_empty() && label.len() <= 64 && label.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandsExecuteResult {
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandsDidChangeEnabledParams {
    pub document_id: String,
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}

/// A PNG image with base64 `data`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub data: String,
}

impl Image {
    pub const PNG: &'static str = "image/png";

    pub fn png(width: u32, height: u32, base64_data: String) -> Self {
        Self { mime_type: Self::PNG.to_owned(), width, height, data: base64_data }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotScope {
    Canvas,
}

/// `view.screenshot` (section 7, KHP A39): the image of `target` (the whole document when absent)
/// at `scale`, at most `max_size` pixels on its longer side. A kit refuses with `invalid_params`
/// what it cannot draw instead of answering another image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewScreenshotParams {
    pub document_id: String,
    pub scope: ScreenshotScope,
    /// The most pixels on the longer side, 16 to 4096; 1024 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
    /// Device pixels per document unit, above 0 and at most 2; 1 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// What to draw (KHP A24): a diagnostic's target, plus `time` for timeline kits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewDescribeResult {
    pub summary: String,
    pub state: Map<String, Value>,
}

/// `file.text` (`KitText 1.0`): the document's words, read-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentTextParams {
    pub document_id: String,
    /// The most Unicode scalar values to answer; [`DOCUMENT_TEXT_LIMIT`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentTextResult {
    /// Plain text in reading order, blocks separated by newlines, at most `limit` characters.
    pub text: String,
    /// Whether the document has more words than `text` holds.
    pub truncated: bool,
    /// Labelled ranges of `text` (pages, slides, layers), counted in Unicode scalar values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<TextPart>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPart {
    pub label: String,
    pub start: u64,
    /// Exclusive.
    pub end: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgressParams {
    /// The id of the request this progress belongs to.
    pub token: RequestId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fraction: Option<f64>,
    pub done: bool,
}

/// The next part of an answer longer than a message ([`ANSWER_PARTS_FEATURE`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerPartParams {
    /// The id of the request it answers.
    pub id: RequestId,
    /// The next piece of the answer's text, at most [`FILE_CHUNK`] bytes.
    pub text: String,
    /// The answer is whole with this part.
    pub done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogParams {
    pub level: LogLevel,
    pub message: String,
}

/// The rights a file handle carries (`KitFiles 1.1` FA2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileRight {
    Read,
    Create,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    File,
    Folder,
}

/// A handle's stat (`KitFiles 1.1` FA3): never a path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub handle: String,
    /// The last path segment only; untrusted text for the kit.
    pub name: String,
    pub kind: FileKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// The host's opaque version stamp; `None` for a file not committed yet.
    pub version: Option<String>,
    pub rights: Vec<FileRight>,
}

/// The most bytes one `storage.read` answers or one `storage.write` carries (section 2).
pub const FILE_CHUNK: usize = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    pub handle: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReadParams {
    pub handle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// At most [`FILE_CHUNK`]; the host may answer fewer bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReadResult {
    /// Base64.
    pub data: String,
    pub version: String,
    /// The whole file's size.
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListResult {
    pub files: Vec<FileStat>,
}

/// One chunk of a staged write (`KitFiles 1.1` FA9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWriteParams {
    pub handle: String,
    /// Base64, at most [`FILE_CHUNK`] bytes.
    pub data: String,
    /// The bytes staged so far.
    pub offset: u64,
    /// Commits the staged bytes atomically.
    #[serde(default, rename = "final", skip_serializing_if = "Option::is_none")]
    pub last: Option<bool>,
    /// On the final chunk of a replacing write: the version the kit read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// On the final chunk: the bytes open only with a password, and the file they replace, as far as
    /// the kit knows, does not. The host keeps no copy of that file, which anybody could read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protects: Option<bool>,
}

/// `{}`, or the committed version after the final chunk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWriteResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesCreateParams {
    pub suggested_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// A folder handle with `create`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Creates beside this document's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
}

/// `storage.resolve`: a `read` handle for a file the document refers to (a lent file, E5). The
/// document is named by its id, or by its file's handle while it is still opening.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesResolveParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The path as the document stores it.
    pub link: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReleaseParams {
    pub handles: Vec<String>,
}
/// A ranged read authorized by the `history` capability on a guard callback.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryBlobReadParams {
    pub token: String,
    pub hash: String,
    pub offset: usize,
    pub length: usize,
}

/// One font family a document uses, as it names it (`fonts.match`; engine contract E9b): the
/// name as stored, and the weight and slant it asks for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontUse {
    pub font_family: String,
    /// 100 to 900 (400 regular, 700 bold); any weight when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    /// Upright or italic; both when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
}

impl FontUse {
    /// Any face of `font_family`.
    pub fn family(font_family: impl Into<String>) -> Self {
        Self { font_family: font_family.into(), weight: None, italic: None }
    }
}

/// `fonts.match`: the faces the host lends for the families a document uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontsMatchParams {
    pub font_families: Vec<FontUse>,
}

/// One face the host lends: read its file with `fonts.read`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LentFace {
    /// Names the font file for `fonts.read` on this connection; opaque, never a path.
    pub font: String,
    /// The face's family as the font names it.
    pub font_family: String,
    pub weight: u16,
    pub italic: bool,
    /// The face's index in a collection (`.ttc`); 0 in a single font file.
    pub index: u32,
    /// The font file's length in bytes.
    pub byte_length: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontsMatchResult {
    pub faces: Vec<LentFace>,
}

/// `fonts.read`: bytes of a font file `fonts.match` answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontsReadParams {
    pub font: String,
    pub offset: u64,
    /// At most [`FILE_CHUNK`]; the host may answer fewer bytes.
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontsReadResult {
    /// Base64.
    pub data: String,
}

/// `resources.fetch`: files of the kit's `resources.lock.json` it needs, by their paths there. The
/// host answers at once; one it does not have is on its way from then on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcesFetchParams {
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcesFetchResult {
    /// One for each path, in the order asked.
    pub files: Vec<ResourceFile>,
}

/// Where a file of the kit's lock stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceFile {
    pub path: String,
    pub status: ResourceStatus,
    /// Why it cannot be had now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceStatus {
    /// It is in the folder the kit reads.
    Here,
    /// It is on its way: ask again a little later.
    Coming,
    /// It cannot be had now; asking again tries again.
    Unavailable,
    /// The kit's lock does not list it.
    Unlisted,
}

/// One family the host can lend (`fonts.list`): what a font picker offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", into = "FontFamilyAnswer")]
pub struct FontFamilyEntry {
    pub font_family: String,
    /// The family's names in other languages, every one the font gives it ("宋體-簡" and "宋体-简"
    /// for Songti SC): a document may name it by any of them.
    #[serde(default)]
    pub local_names: Vec<String>,
}

/// [`FontFamilyEntry`] as a kit is told it: also with the first name alone, which is all that a kit
/// built before `localNames` reads.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FontFamilyAnswer {
    font_family: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    local_names: Vec<String>,
}

impl From<FontFamilyEntry> for FontFamilyAnswer {
    fn from(FontFamilyEntry { font_family, local_names }: FontFamilyEntry) -> Self {
        Self { font_family, local_name: local_names.first().cloned(), local_names }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontsListResult {
    pub font_families: Vec<FontFamilyEntry>,
}
