// Copied from kition-sdk crates/kition-kit/src/session/mod.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Engine contract 2: a kit keeps its document as a KDM state ([`crate::kdm`]).
//!
//! The engine implements [`KitModel`]: its materialised view of the document, loaded from a
//! KDM state and patched from the objects that changed. [`KitSession`] owns everything else: the
//! KDM state, per-person undo, the change exchange, the post-merge repair, and the blobs. Commands
//! become transactions ([`KitSession::execute`]); the view follows from the KDM state, never the
//! other way round. [`export_kit_session!`](crate::export_kit_session) adds the contract 2 members
//! to the class [`export_kit_document!`](crate::export_kit_document) made.

use std::collections::{BTreeSet, HashMap};
use std::hash::Hash;
use std::sync::Arc;

use kition_kdm::live_port::LiveRequest;
use kition_kdm::{ActorId, KdmError, KdmState, ObjectId, Origin, Schema, Tx, UndoOutcome, UndoScope, Version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub mod model;
mod saved;
mod state;
mod text;
mod web;

pub use saved::SavedState;
pub use state::{State, keep_comments, state, take_file, take_file_keeping_comments, write_state};
pub use text::{DIFF_BUDGET, TextEdit, TextRun, diff_text, write_marks, write_rich_text, write_text};
pub use web::KitSessionDocument;
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub use web::NoKdmStatePort;
#[doc(hidden)]
pub use web::{
    __author_schema_version, __can_redo, __can_undo, __changes_since, __compare_changes, __execute_as, __execute_published, __export_changes,
    __import_changes, __invalid_values, __live_receive, __merge_changes, __model_batch, __model_describe, __model_reply, __reconcile_comments,
    __redo, __remote_axis_moves, __restore_state, __schema_version, __set_comment_name, __set_comment_role, __snapshot, __undo, __version,
};

/// A failure of a kit session: the KDM's, or the kit's own message.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum KitError {
    #[error(transparent)]
    Kdm(#[from] KdmError),
    #[error("{0}")]
    Kit(String),
}

impl KitError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::Kit(message.into())
    }
}

impl From<String> for KitError {
    fn from(message: String) -> Self {
        Self::Kit(message)
    }
}

impl From<&str> for KitError {
    fn from(message: &str) -> Self {
        Self::Kit(message.to_owned())
    }
}

/// Contract 1 reports errors as plain messages.
impl From<KitError> for String {
    fn from(error: KitError) -> Self {
        error.to_string()
    }
}

pub type Result<T, E = KitError> = std::result::Result<T, E>;

/// The exact bytes to submit together with their kit-defined structural edits.
#[derive(Debug, PartialEq, Eq)]
pub struct LiveExport {
    pub changes: Vec<u8>,
    pub axis_moves: Vec<crate::axis::AxisMove>,
}

impl LiveExport {
    pub fn from_changes<D: crate::KitDocument>(changes: Vec<u8>) -> Result<Self> {
        let axis_moves = if changes.is_empty() { Vec::new() } else { D::live_axis_moves(&changes)? };
        for movement in &axis_moves {
            movement.validate()?;
        }
        Ok(Self { changes, axis_moves })
    }

    #[cfg(target_arch = "wasm32")]
    #[doc(hidden)]
    pub fn into_js(self) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsError> {
        use js_sys::{JSON, Object, Reflect, Uint8Array};
        use wasm_bindgen::{JsError, JsValue};
        let batch = Object::new();
        let error = |_| JsError::new("could not encode live export");
        Reflect::set(&batch, &"changes".into(), &Uint8Array::from(self.changes.as_slice())).map_err(error)?;
        if !self.axis_moves.is_empty() {
            let json = serde_json::to_string(&self.axis_moves).map_err(|e| JsError::new(&e.to_string()))?;
            Reflect::set(&batch, &"axisMoves".into(), &JSON::parse(&json).map_err(error)?).map_err(error)?;
        }
        Ok(JsValue::from(batch))
    }
}

/// Where a session reads blob bytes by hash (the hash an asset reference names,
/// [`kition_kdm::asset::AssetRef::hash`]).
pub trait BlobSource {
    fn get(&self, hash: &str) -> Option<Arc<[u8]>>;
}

/// A blob store that also takes new blobs.
pub trait BlobSink: BlobSource {
    /// Stores `bytes` under their SHA-256 (lowercase hex) and answers the asset reference a `blob`
    /// field holds (`KitModel` M30), with their size.
    fn put(&mut self, bytes: &[u8], mime: &str) -> kition_kdm::asset::AssetRef;
}

/// Blobs in memory, for tests and for hosts that hand a document its blobs up front.
#[derive(Clone, Debug, Default)]
pub struct MemoryBlobs(pub HashMap<String, Arc<[u8]>>);

impl BlobSource for MemoryBlobs {
    fn get(&self, hash: &str) -> Option<Arc<[u8]>> {
        self.0.get(hash).cloned()
    }
}

impl BlobSink for MemoryBlobs {
    fn put(&mut self, bytes: &[u8], mime: &str) -> kition_kdm::asset::AssetRef {
        let hash = sha256_hex(bytes);
        self.0.entry(hash.clone()).or_insert_with(|| Arc::from(bytes));
        kition_kdm::asset::AssetRef::new(&hash, mime).with_size(bytes.len() as u64)
    }
}

/// The asset references (`kdm.AssetRef`, M30) `state` holds anywhere, each hash once, in the order
/// they are first met: `state` is the state a KDM state holds as JSON ([`KdmState::state_json`]).
#[must_use]
pub fn referenced_assets(state: &Value) -> Vec<kition_kdm::asset::AssetRef> {
    fn walk(value: &Value, seen: &mut BTreeSet<String>, out: &mut Vec<kition_kdm::asset::AssetRef>) {
        if kition_kdm::asset::is_asset_ref_value(value)
            && let Ok(asset) = serde_json::from_value::<kition_kdm::asset::AssetRef>(value.clone())
            && let Some(hash) = asset.hash()
        {
            if seen.insert(hash.to_owned()) {
                out.push(asset);
            }
            return;
        }
        match value {
            Value::Array(items) => items.iter().for_each(|item| walk(item, seen, out)),
            Value::Object(members) => members.values().for_each(|member| walk(member, seen, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(state, &mut BTreeSet::new(), &mut out);
    out
}

/// The blobs `state` references ([`referenced_assets`]) that `source` holds, in the kits' blob
/// encoding, `(64-char hex SHA-256, u64 LE length, bytes) * N` ([`KdmStatePort::model_open_kdm_state`]):
/// what a copy of the document opened from its snapshot needs beside it. A blob `source` lacks is
/// left out.
#[must_use]
pub fn encode_referenced_blobs(source: &dyn BlobSource, state: &Value) -> Vec<u8> {
    let mut encoded = Vec::new();
    for asset in referenced_assets(state) {
        let Some(hash) = asset.hash() else { continue };
        let Some(bytes) = source.get(hash) else { continue };
        encoded.extend_from_slice(hash.as_bytes());
        encoded.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        encoded.extend_from_slice(&bytes);
    }
    encoded
}

/// SHA-256 as lowercase hex, the hash an asset reference names.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What a change made stale on screen. Rects are `[x0, y0, x1, y1]` in document pixels, the area
/// convention of [`crate::KitDocument::render_area`]. As JSON: `{"kind":"none"}`,
/// `{"kind":"full"}`, or `{"kind":"rects","rects":[[x0,y0,x1,y1],...]}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "rects", rename_all = "camelCase")]
pub enum Damage {
    #[default]
    None,
    Full,
    Rects(Vec<[i32; 4]>),
}

impl Damage {
    /// Both damages: `Full` absorbs everything, rects add up.
    #[must_use]
    pub fn merge(self, other: Damage) -> Damage {
        match (self, other) {
            (Damage::Full, _) | (_, Damage::Full) => Damage::Full,
            (Damage::None, other) | (other, Damage::None) => other,
            (Damage::Rects(mut rects), Damage::Rects(more)) => {
                rects.extend(more);
                Damage::Rects(rects)
            }
        }
    }
}

/// A kit's engine under contract 2: its view of a KDM document.
pub trait KitModel: Sized {
    /// The kit's schema (`model/schema.json`).
    fn schema() -> Arc<Schema>;
    /// The view of the whole document.
    fn load(kdm_state: &KdmState, blobs: &dyn BlobSource) -> Result<Self>;
    /// Patches the view after `changed` objects changed (created, edited, or deleted) in
    /// `kdm_state`, rather than rebuilding it (E11). If it fails, the session reloads the view.
    fn apply(&mut self, kdm_state: &KdmState, changed: &BTreeSet<ObjectId>, blobs: &dyn BlobSource) -> Result<Damage>;
    /// Deterministic repair after a merge (E14), such as dropping list entries of deleted
    /// objects; answers whether it wrote anything. It reads and writes through `tx` and has no
    /// `self`: the view is stale until the change and the repair are applied to it together. After
    /// a draft's merge or a restore it runs inside that change, so its writes are part of the same
    /// undo step (data model 6.6, D9); after an import, an undo or a redo, in the session's own
    /// `system` transaction. Every KDM state runs it, so it must give the same writes for the same
    /// state.
    fn validate(tx: &mut Tx<'_>, changed: &BTreeSet<ObjectId>) -> Result<bool>;
    /// A new document from a file (E13); bulk content goes in `KdmState::create_with` (P2).
    fn import(name: &str, bytes: &[u8], blobs: &mut dyn BlobSink, actor: ActorId) -> Result<KdmState>;
    /// The document as file bytes in `name`'s format.
    fn export(&self, kdm_state: &KdmState, name: &str, blobs: &dyn BlobSource) -> Result<Vec<u8>>;
}

/// One open document under contract 2: the KDM state, the kit's view of it, and its blobs.
pub struct KitSession<M: KitModel> {
    kdm_state: KdmState,
    model: M,
    blobs: Box<dyn BlobSink + Send>,
    /// What the person this session serves may do with comments ([`crate::comments::Role`]):
    /// `edit` until the host says otherwise ([`KitSession::set_comment_role`]).
    comment_role: crate::comments::Role,
    /// The display name of the person this session serves (`document.comments.name`), by which a
    /// comment whose author is only a name is theirs ([`KitSession::set_comment_name`]).
    comment_name: Option<String>,
}

/// The kit's repair ([`KitModel::validate`]) as a merge runs it in its transaction
/// (`KdmState::merge_changes_repaired`): a kit error that is not the KDM's is kept in `kit_error`,
/// for the caller to answer in place of the merge's refusal.
fn repair<M: KitModel>(kit_error: &mut Option<KitError>) -> impl FnOnce(&mut Tx<'_>, &BTreeSet<ObjectId>) -> kition_kdm::Result<()> + '_ {
    move |tx, changed| {
        M::validate(tx, changed).map(drop).map_err(|error| match error {
            KitError::Kdm(error) => error,
            other => {
                *kit_error = Some(other);
                KdmError::Engine("the kit's repair of the merge failed".into())
            }
        })
    }
}

impl<M: KitModel> KitSession<M> {
    /// Opens a snapshot (or a full change export) as a KDM state of `actor`.
    pub fn open_snapshot(bytes: &[u8], blobs: Box<dyn BlobSink + Send>, actor: ActorId) -> Result<Self> {
        let kdm_state = KdmState::load(M::schema(), bytes, actor)?;
        Self::attach(kdm_state, blobs)
    }

    /// A new document from a file, through [`KitModel::import`].
    pub fn import(name: &str, bytes: &[u8], mut blobs: Box<dyn BlobSink + Send>, actor: ActorId) -> Result<Self> {
        let kdm_state = M::import(name, bytes, blobs.as_mut(), actor)?;
        Self::attach(kdm_state, blobs)
    }

    /// A session over a KDM state the kit made itself (a new, empty document).
    pub fn from_kdm_state(kdm_state: KdmState, blobs: Box<dyn BlobSink + Send>) -> Result<Self> {
        Self::attach(kdm_state, blobs)
    }

    fn attach(mut kdm_state: KdmState, blobs: Box<dyn BlobSink + Send>) -> Result<Self> {
        kdm_state.take_changed();
        let model = M::load(&kdm_state, blobs.as_ref())?;
        Ok(Self { kdm_state, model, blobs, comment_role: crate::comments::Role::Edit, comment_name: None })
    }

    /// Runs one transaction with `origin` (E12). `f` reads the view and writes the transaction;
    /// if it fails, nothing changes. Then the changed objects are applied to the view. Answers
    /// `f`'s result and the damage.
    pub fn execute<R>(&mut self, origin: &Origin, f: impl FnOnce(&M, &mut Tx<'_>) -> Result<R>) -> Result<(R, Damage)> {
        let model = &self.model;
        let value = transact(&mut self.kdm_state, origin, |tx| f(model, tx))?;
        let changed = self.kdm_state.take_changed();
        Ok((value, self.refresh(&changed)?))
    }

    /// Applies a validated file difference to the existing KDM state as an import transaction.
    /// The kit resolves imported identities and writes only changed values in `reconcile`.
    /// Both undo histories stay attached; outside writes are never new undo steps.
    pub fn reread(&mut self, reconcile: impl FnOnce(&M, &mut Tx<'_>) -> Result<()>) -> Result<Damage> {
        self.execute(&Origin::new(kition_kdm::OriginKind::Import, "file reread"), reconcile).map(|(_, damage)| damage)
    }

    /// Writes one transaction without applying it to the view: for bridges that already changed
    /// their own view and turn that change into a transaction. Undo and imports still patch the
    /// view from the KDM state.
    pub fn record<R>(&mut self, origin: &Origin, f: impl FnOnce(&mut Tx<'_>) -> Result<R>) -> Result<R> {
        let value = transact(&mut self.kdm_state, origin, f)?;
        self.kdm_state.take_changed();
        Ok(value)
    }

    /// Undoes this KDM state's last person or agent transaction (never imports or repairs).
    /// Answers whether there was one, and the damage. Then repairs the result like
    /// [`KitSession::import_changes`]: an undo can bring back state that later edits made invalid.
    pub fn undo(&mut self) -> Result<(bool, Damage)> {
        let done = self.kdm_state.undo()?.is_done();
        Ok((done, self.settle()?))
    }

    /// Repairs the result like [`KitSession::undo`].
    pub fn redo(&mut self) -> Result<(bool, Damage)> {
        let done = self.kdm_state.redo()?.is_done();
        Ok((done, self.settle()?))
    }

    /// Undoes the last transaction of `scope` (KitModel M12a): an agent's undo takes back only the
    /// agent's steps, and the person's (`undo`) only the person's. Repairs the result like
    /// [`KitSession::undo`].
    pub fn undo_in(&mut self, scope: UndoScope) -> Result<(bool, Damage)> {
        let (outcome, damage) = self.undo_in_outcome(scope)?;
        Ok((outcome.is_done(), damage))
    }

    /// Redoes the last undone transaction of `scope`, like [`KitSession::undo_in`].
    pub fn redo_in(&mut self, scope: UndoScope) -> Result<(bool, Damage)> {
        let (outcome, damage) = self.redo_in_outcome(scope)?;
        Ok((outcome.is_done(), damage))
    }

    /// [`KitSession::undo_in`] answering which steps the undo took off the stack
    /// ([`UndoOutcome`]: the steps passed over, top first, and the one taken back) instead of
    /// whether it took one. A kit that keeps its own labels or entries beside the KDM state's
    /// history drops one for each step the outcome names ([`UndoOutcome::steps`]): an undo that
    /// passes over a step with nothing left to change takes two off the stack.
    pub fn undo_in_outcome(&mut self, scope: UndoScope) -> Result<(UndoOutcome, Damage)> {
        let outcome = self.kdm_state.undo_in(scope)?;
        Ok((outcome, self.settle()?))
    }

    /// [`KitSession::redo_in`] answering which steps it took, like [`KitSession::undo_in_outcome`].
    pub fn redo_in_outcome(&mut self, scope: UndoScope) -> Result<(UndoOutcome, Damage)> {
        let outcome = self.kdm_state.redo_in(scope)?;
        Ok((outcome, self.settle()?))
    }

    /// [`KdmState::undo_step`]: the number of the last undo step of `scope`, 0 for none. A kit whose
    /// undo history this is answers `Some` of the person's as [`crate::KitDocument::undo_step`].
    pub fn undo_step(&self, scope: UndoScope) -> u64 {
        self.kdm_state.undo_step(scope)
    }

    /// [`KdmState::undo_steps`]: the numbers of the undo steps `scope` holds, the oldest first. A kit
    /// that keeps an undo label of its own per step reads it after [`KitSession::accept_live`].
    pub fn undo_steps(&self, scope: UndoScope) -> Vec<Vec<u64>> {
        self.kdm_state.undo_steps(scope)
    }

    /// [`KdmState::take_back_step`]: takes back the last step of `scope` when it is `step`, without
    /// leaving it to redo. Answers whether it did, and the damage; repairs the result like
    /// [`KitSession::undo`]. A kit that keeps an undo label per step drops that step's.
    pub fn take_back_step(&mut self, scope: UndoScope, step: u64) -> Result<(bool, Damage)> {
        if !self.kdm_state.take_back_step(scope, step)? {
            return Ok((false, Damage::None));
        }
        Ok((true, self.settle()?))
    }

    /// [`KdmState::undo_depth`]: how many undo steps `scope` holds. A kit that keeps an undo label
    /// of its own per step keeps this many (a `model/batch` is one step, its commands included).
    pub fn undo_depth(&self, scope: UndoScope) -> usize {
        self.kdm_state.undo_depth(scope)
    }

    /// [`KdmState::set_undo_limit`]: how many undo steps each scope keeps, 100 until it is set.
    pub fn set_undo_limit(&mut self, steps: usize) {
        self.kdm_state.set_undo_limit(steps);
    }

    /// [`KdmState::redo_depth`].
    pub fn redo_depth(&self, scope: UndoScope) -> usize {
        self.kdm_state.redo_depth(scope)
    }

    /// [`KdmState::in_undo_group`]: whether an undo group (a `model/batch`) is open, so a command
    /// run now joins the group's step instead of adding one.
    pub fn in_undo_group(&self) -> bool {
        self.kdm_state.in_undo_group()
    }

    pub fn can_undo_in(&self, scope: UndoScope) -> bool {
        self.kdm_state.can_undo_in(scope)
    }

    pub fn can_redo_in(&self, scope: UndoScope) -> bool {
        self.kdm_state.can_redo_in(scope)
    }

    pub fn undo_touches_in(&self, scope: UndoScope) -> Vec<kition_kdm::UndoTouch> {
        self.kdm_state.undo_touches_in(scope)
    }

    pub fn redo_touches_in(&self, scope: UndoScope) -> Vec<kition_kdm::UndoTouch> {
        self.kdm_state.redo_touches_in(scope)
    }

    pub fn can_undo(&self) -> bool {
        self.kdm_state.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.kdm_state.can_redo()
    }

    /// The transactions until [`KitSession::end_undo_group`] undo as one step.
    pub fn begin_undo_group(&mut self) -> Result<()> {
        Ok(self.kdm_state.begin_undo_group()?)
    }

    pub fn end_undo_group(&mut self) {
        self.kdm_state.end_undo_group();
    }

    /// Takes the open undo group back as if it had never been opened
    /// ([`KdmState::cancel_undo_group`]), for several transactions that are one edit and one of
    /// which was refused: nothing of it can be redone, and what could be redone before still can.
    pub fn cancel_undo_group(&mut self) -> Result<Damage> {
        self.kdm_state.cancel_undo_group()?;
        let changed = self.kdm_state.take_changed();
        self.refresh(&changed)
    }

    pub fn version(&self) -> Version {
        self.kdm_state.version()
    }

    pub fn export_changes(&self, since: &Version) -> Result<Vec<u8>> {
        Ok(self.kdm_state.export_changes(since)?)
    }

    /// Imports remote or stored changes, repairs the merged state with [`KitModel::validate`] in
    /// a `system` transaction labelled `repair`, and applies both to the view.
    pub fn import_changes(&mut self, bytes: &[u8]) -> Result<Damage> {
        if let Some(request) = LiveRequest::from_import(bytes) {
            return self.apply_live(request);
        }
        self.kdm_state.import_changes(bytes)?;
        self.settle()
    }

    /// Reads the object ids touched by each ordered batch following this session's version.
    pub fn touched_objects(&self, batches: &[Vec<u8>]) -> Result<Vec<BTreeSet<ObjectId>>> {
        Ok(self.kdm_state.touched_objects(batches)?)
    }

    pub fn start_live(&mut self, seq: u64) -> Result<()> {
        Ok(self.kdm_state.start_live(seq)?)
    }

    pub fn export_live(&self) -> Result<Vec<u8>> {
        Ok(self.kdm_state.export_live()?)
    }

    /// The port uses zero bytes to signal an empty suffix.
    pub fn export_live_batch<D: KitSessionDocument<Model = M>>(&self) -> Result<LiveExport> {
        let changes = LiveRequest::Export.through(|key| self.export_changes(&Version::decode(key)?), |e| KitError::new(e))?;
        LiveExport::from_changes::<D>(changes)
    }

    pub fn accept_live(&mut self, seq: u64, changes: &[u8]) -> Result<()> {
        Ok(self.kdm_state.accept_live(seq, changes)?)
    }

    pub fn receive_live(&mut self, seq: u64, changes: &[u8]) -> Result<Damage> {
        self.apply_live(LiveRequest::Receive(seq, changes.to_vec(), None))
    }

    fn apply_live(&mut self, request: LiveRequest) -> Result<Damage> {
        let mut kit_error = None;
        let result = request.apply(&mut self.kdm_state, |tx, changed| repair::<M>(&mut kit_error)(tx, changed));
        kit_result(result, kit_error)?;
        let changed = self.kdm_state.take_changed();
        self.refresh(&changed)
    }

    /// A draft of the document (standard 2.0 A12), or a copy for a premise plan
    /// ([`crate::KitDocument::fork_for_premises`]): a session on a fork of this one's KDM state,
    /// with its own actor and a copy of its blobs. `blobs` gets every blob the fork's state
    /// references that it lacks and this session holds ([`referenced_assets`]), before the fork's
    /// view is loaded: a kit passes an empty store and the copy still has its pictures.
    pub fn fork(&self, actor: ActorId, mut blobs: Box<dyn BlobSink + Send>) -> Result<Self> {
        let kdm_state = self.kdm_state.fork(actor)?;
        for asset in referenced_assets(&kdm_state.state_json()?) {
            let Some(hash) = asset.hash() else { continue };
            if blobs.get(hash).is_none()
                && let Some(bytes) = self.blobs.get(hash)
            {
                blobs.put(&bytes[..], &asset.mime);
            }
        }
        Self::attach(kdm_state, blobs)
    }

    /// Takes a draft's changes (its changes since it was forked) into this document as one
    /// transaction with `origin` (`KdmState::merge_changes_repaired`): one undo step, the edits made
    /// here since the fork kept. The kit's repair ([`KitModel::validate`]) of the merged state is
    /// part of that change and that step (data model 6.6, D9): one undo gives back the exact state
    /// before the merge, one redo the exact repaired state. A repair that fails refuses the merge,
    /// which changes nothing. Applies the result to the view. Add the draft's blobs first.
    ///
    /// Answers the undo scope the step was recorded in with the damage: the person's, also for an
    /// agent's `origin` (KitModel M12a: the person accepted the draft), `None` when no step was
    /// recorded. A kit that keeps undo labels or a history of its own records the step there, and
    /// only when the scope is `Some`. A merge the repair takes back entirely (the draft's only
    /// change a parent the document deleted since, which the repair clears) changes nothing: no
    /// change, the version stays, no step, `None` and [`Damage::None`].
    pub fn merge_changes(&mut self, bytes: &[u8], origin: &Origin) -> Result<(Option<UndoScope>, Damage)> {
        let mut kit_error = None;
        let merged = self.kdm_state.merge_changes_repaired(bytes, origin, repair::<M>(&mut kit_error));
        let merged = kit_error.map_or(Ok(()), Err).and(merged.map_err(KitError::from))?;
        let changed = self.kdm_state.take_changed();
        Ok((merged.scope, self.refresh(&changed)?))
    }

    /// [`KitSession::merge_changes`], then `follow`: writes the kit computes from its view of the
    /// merged state (the view is refreshed first), which [`KitModel::validate`] cannot compute
    /// because it sees only the transaction (an engine's renumbering, a projection its reloaded
    /// view settles, text reflowed). They join the merge's undo step
    /// ([`KitSession::execute_in_step`]), so one undo gives back the exact state before the merge
    /// and one redo the merged state with them. `follow` runs only when the merge changed
    /// something; after a merge with a `system` or `import` origin (no step) it is a transaction
    /// of that origin. Answers the scope of the step (`None` also when `follow` took back all
    /// the merge did: then no step is left) and both damages.
    pub fn merge_changes_with(
        &mut self,
        bytes: &[u8],
        origin: &Origin,
        follow: impl FnOnce(&M, &mut Tx<'_>) -> Result<()>,
    ) -> Result<(Option<UndoScope>, Damage)> {
        let before = self.kdm_state.version();
        let (scope, damage) = self.merge_changes(bytes, origin)?;
        if self.kdm_state.version() == before {
            return Ok((scope, damage));
        }
        let (scope, more) = match scope {
            Some(scope) => {
                let ((), scope, more) = self.execute_in_step(scope, origin, follow)?;
                (scope, more)
            }
            None => {
                let ((), more) = self.execute(origin, follow)?;
                (None, more)
            }
        };
        Ok((scope, damage.merge(more)))
    }

    /// Runs one transaction with `origin` that joins the top undo step of `scope`
    /// (`KdmState::transact_in_step`): for writes a kit computes from its view right after a
    /// merge or a restore that recorded that step, so one undo takes back both. The step must
    /// hold the KDM state's newest change, else it is refused and nothing changes. Applies the
    /// changes to the view like [`KitSession::execute`]. Answers `f`'s result, the scope the step
    /// is in (`None` when the step, with these writes, changes nothing anymore and was dropped)
    /// and the damage.
    pub fn execute_in_step<R>(
        &mut self,
        scope: UndoScope,
        origin: &Origin,
        f: impl FnOnce(&M, &mut Tx<'_>) -> Result<R>,
    ) -> Result<(R, Option<UndoScope>, Damage)> {
        let model = &self.model;
        let mut kit_error = None;
        let result = self.kdm_state.transact_in_step(scope, origin, kit_closure(&mut kit_error, |tx| f(model, tx)));
        let (value, scope) = kit_result(result, kit_error)?;
        let changed = self.kdm_state.take_changed();
        Ok((value, scope, self.refresh(&changed)?))
    }

    /// [`KitSession::execute_in_step`] without applying the changes to the view, like
    /// [`KitSession::record`]: for bridges whose own view already holds the writes.
    pub fn record_in_step<R>(
        &mut self,
        scope: UndoScope,
        origin: &Origin,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R>,
    ) -> Result<(R, Option<UndoScope>)> {
        let mut kit_error = None;
        let result = self.kdm_state.transact_in_step(scope, origin, kit_closure(&mut kit_error, f));
        let answer = kit_result(result, kit_error)?;
        self.kdm_state.take_changed();
        Ok(answer)
    }

    /// What merging a draft's changes would change in the document now, the kit's repair
    /// ([`KitModel::validate`]) included as [`KitSession::merge_changes`] runs it
    /// (`KdmState::compare_changes_repaired`), so a draft's preview is what accepting it gives;
    /// nothing changes. Refuses what the merge refuses. The repair runs on a copy for every
    /// comparison: a repair that reads only the objects it is given costs what they cost.
    pub fn compare_changes(&self, bytes: &[u8]) -> Result<kition_kdm::diff::StateDiff> {
        let mut kit_error = None;
        let compared = self.kdm_state.compare_changes_repaired(bytes, repair::<M>(&mut kit_error));
        kit_error.map_or(Ok(()), Err).and(compared.map_err(KitError::from))
    }

    /// The canonical state merging a draft's changes would give, the kit's repair included
    /// (`KdmState::merged_state_repaired`, see [`KitSession::compare_changes`]); nothing changes.
    pub fn merged_state(&self, bytes: &[u8]) -> Result<Value> {
        let mut kit_error = None;
        let merged = self.kdm_state.merged_state_repaired(bytes, repair::<M>(&mut kit_error));
        kit_error.map_or(Ok(()), Err).and(merged.map_err(KitError::from))
    }

    /// Writes the state `snapshot` holds (a snapshot or content of this document, as a host's
    /// checkpoint keeps it) over the document as one transaction with `origin` ([`write_state`],
    /// keyed by object id), the kit's repair ([`KitModel::validate`]) of the restored state in it:
    /// one undo step of the person for a person's origin, whose undo gives back the exact state
    /// before. Nothing changes (no change, no step, the version stays) when the states are equal,
    /// and when the repair takes back all the restore wrote (a stored state whose only difference
    /// is a parent the document deleted since, which the repair clears)
    /// (`KdmState::transact_unless_unchanged`). Refuses ([`KdmError::WrongDocument`]) another
    /// document's.
    pub fn restore_state(&mut self, snapshot: &[u8], origin: &Origin) -> Result<Damage> {
        let schema = M::schema();
        let loaded = KdmState::load(Arc::clone(&schema), snapshot, self.kdm_state.actor())?;
        if loaded.doc_id() != self.kdm_state.doc_id() {
            return Err(KdmError::WrongDocument { expected: self.kdm_state.doc_id().to_string(), found: loaded.doc_id().to_string() }.into());
        }
        let (now, then) = (state(&self.kdm_state)?, state(&loaded)?);
        if now == then {
            return Ok(Damage::None);
        }
        // The kit's repair of the restored state is part of the restore's one change and undo step.
        let changed: BTreeSet<ObjectId> =
            now.keys().chain(then.keys()).filter(|id| now.get(*id) != then.get(*id)).map(ObjectId::from_string).collect();
        let mut kit_error = None;
        let result = self.kdm_state.transact_unless_unchanged(
            origin,
            kit_closure(&mut kit_error, |tx| {
                write_state(tx, &schema, &now, &then)?;
                M::validate(tx, &changed).map(drop)
            }),
        );
        kit_result(result, kit_error)?;
        let changed = self.kdm_state.take_changed();
        self.refresh(&changed)
    }

    /// Brings the document's comment threads in line with the comments part `part`
    /// ([`crate::comments::reconciled`]: the part wins for `home`, it only fills in user ids for
    /// `mirror`), as one `system` change labelled `comments`, which no undo takes back. Nothing
    /// changes when they already agree. A kit's editor calls it once the document opened, with the
    /// part the host stored beside the KDM state (`reconcileComments`, which
    /// [`export_kit_session!`](crate::export_kit_session) provides).
    pub fn reconcile_comments(&mut self, part: &kition_kdm::comments_part::KitionComments) -> Result<Damage> {
        let before = state(&self.kdm_state)?;
        let schema = M::schema();
        let after = crate::comments::reconciled(&before, &schema, part)?;
        if before == after {
            return Ok(Damage::None);
        }
        self.execute(&Origin::system("comments"), |_, tx| write_state(tx, &schema, &before, &after)).map(|(_, damage)| damage)
    }

    /// What the person this session serves may do with comments: `edit` (the default), `comment` or
    /// `view`, as the host's permission says (the editor sets it from `document.readOnly` and
    /// `document.comments.canComment`, `setCommentRole`, which
    /// [`export_kit_session!`](crate::export_kit_session) provides).
    pub fn set_comment_role(&mut self, role: crate::comments::Role) {
        self.comment_role = role;
    }

    /// The display name of the person this session serves (the host's `document.comments.name`; the
    /// editor sets it with `setCommentName`, which [`export_kit_session!`](crate::export_kit_session)
    /// provides): a comment whose author is only a name (read from a file that keeps names, not user
    /// ids) is theirs when it is this name ([`crate::comments::is_own`]). Empty clears it.
    pub fn set_comment_name(&mut self, name: &str) {
        self.comment_name = (!name.trim().is_empty()).then(|| name.to_owned());
    }

    /// The name [`KitSession::set_comment_name`] set.
    pub fn comment_name(&self) -> Option<&str> {
        self.comment_name.as_deref()
    }

    /// The role [`KitSession::set_comment_role`] set.
    pub fn comment_role(&self) -> crate::comments::Role {
        self.comment_role
    }

    /// The caller of a shared comment command ([`crate::comments::write`]) run with `origin`, now,
    /// with this session's comment role and, for a person (or an `ai/run` step the editor runs for
    /// them), the person's name: what a kit passes so the one permission rule holds
    /// ([`crate::comments::Caller::serving`]).
    pub fn comment_caller(&self, origin: &Origin) -> crate::comments::Caller {
        crate::comments::Caller::serving(origin, self.comment_role, self.comment_name.as_deref())
    }

    /// The document's state with its version ([`KdmState::snapshot`]): for the host's store,
    /// drafts and new KDM states, never for a person's file.
    pub fn snapshot(&self) -> Result<Vec<u8>> {
        Ok(self.kdm_state.snapshot()?)
    }

    /// The document's content for a person's file ([`KdmState::content_snapshot`]): the state, no
    /// history, the same bytes for the same state.
    pub fn content_snapshot(&self) -> Result<Vec<u8>> {
        Ok(self.kdm_state.content_snapshot()?)
    }

    pub fn state_hash(&self) -> Result<String> {
        Ok(self.kdm_state.state_hash()?)
    }

    /// The document as file bytes, through [`KitModel::export`].
    pub fn export(&self, name: &str) -> Result<Vec<u8>> {
        self.model.export(&self.kdm_state, name, self.blobs.as_ref())
    }

    pub fn model(&self) -> &M {
        &self.model
    }

    /// For view-only state (selection, scroll); document state changes through transactions.
    pub fn model_mut(&mut self) -> &mut M {
        &mut self.model
    }

    pub fn kdm_state(&self) -> &KdmState {
        &self.kdm_state
    }

    pub fn blobs(&self) -> &dyn BlobSink {
        self.blobs.as_ref()
    }

    pub fn blobs_mut(&mut self) -> &mut dyn BlobSink {
        self.blobs.as_mut()
    }

    /// After an import, undo, or redo: runs [`KitModel::validate`] over what changed in a
    /// `system` transaction labelled `repair` (not an undo step), then applies both to the view.
    /// The view is applied even if the repair fails, so it always matches the KDM state.
    fn settle(&mut self) -> Result<Damage> {
        let mut changed = self.kdm_state.take_changed();
        let repaired =
            if changed.is_empty() { Ok(false) } else { transact(&mut self.kdm_state, &Origin::system("repair"), |tx| M::validate(tx, &changed)) };
        changed.extend(self.kdm_state.take_changed());
        let damage = self.refresh(&changed)?;
        repaired?;
        Ok(damage)
    }

    /// Applies `changed` to the view; if that fails, reloads the view so it still matches.
    fn refresh(&mut self, changed: &BTreeSet<ObjectId>) -> Result<Damage> {
        if changed.is_empty() {
            return Ok(Damage::None);
        }
        match self.model.apply(&self.kdm_state, changed, self.blobs.as_ref()) {
            Ok(damage) => Ok(damage),
            Err(_) => {
                self.model = M::load(&self.kdm_state, self.blobs.as_ref())?;
                Ok(Damage::Full)
            }
        }
    }
}

/// The undo scope an `edit.undo` or `edit.redo` works in (KitModel M12a): the one its `scope`
/// parameter names (`"person"` or `"agent"`), else its origin's (`agent` for an agent's step,
/// `person` for the person's and for scripts). A `scope` that names neither is an error.
pub fn history_scope(params: &Value, origin: &Origin) -> Result<UndoScope> {
    match params.get("scope") {
        None | Some(Value::Null) => Ok(UndoScope::of(origin.kind).unwrap_or(UndoScope::Person)),
        Some(Value::String(scope)) => {
            UndoScope::parse(scope).ok_or_else(|| KitError::Kit(format!("invalid-params: scope is \"person\" or \"agent\", not {scope:?}")))
        }
        Some(other) => Err(KitError::Kit(format!("invalid-params: scope is \"person\" or \"agent\", not {other}"))),
    }
}

/// [`KdmState::transact`] with a closure that fails with a [`KitError`]: the KDM's closure must
/// fail with a [`KdmError`], so a kit's own error is kept aside and returned instead.
fn transact<R>(kdm_state: &mut KdmState, origin: &Origin, f: impl FnOnce(&mut Tx<'_>) -> Result<R>) -> Result<R> {
    let mut kit_error = None;
    let result = kdm_state.transact(origin, |tx| {
        f(tx).map_err(|error| match error {
            KitError::Kdm(error) => error,
            other => {
                kit_error = Some(other);
                KdmError::Engine("the kit refused the transaction".into())
            }
        })
    });
    match (result, kit_error) {
        (_, Some(error)) => Err(error),
        (result, None) => Ok(result?),
    }
}

/// `f` as the KDM's transaction closure: a kit error that is not the KDM's is kept in `kit_error`
/// ([`kit_result`] answers it in place of the KDM's refusal).
fn kit_closure<'e, R>(
    kit_error: &'e mut Option<KitError>,
    f: impl FnOnce(&mut Tx<'_>) -> Result<R> + 'e,
) -> impl FnOnce(&mut Tx<'_>) -> kition_kdm::Result<R> + 'e {
    move |tx| {
        f(tx).map_err(|error| match error {
            KitError::Kdm(error) => error,
            other => {
                *kit_error = Some(other);
                KdmError::Engine("the kit refused the transaction".into())
            }
        })
    }
}

/// The answer of a transaction run with [`kit_closure`]: the kit's own error first.
fn kit_result<T>(result: kition_kdm::Result<T>, kit_error: Option<KitError>) -> Result<T> {
    match (result, kit_error) {
        (_, Some(error)) => Err(error),
        (result, None) => Ok(result?),
    }
}

/// Object ids to a kit's own local ids (layer indices, handles) and back. The kit rebuilds it
/// when it loads its view.
#[derive(Clone, Debug)]
pub struct IdMap<L> {
    local: HashMap<ObjectId, L>,
    object: HashMap<L, ObjectId>,
}

impl<L> Default for IdMap<L> {
    fn default() -> Self {
        Self { local: HashMap::new(), object: HashMap::new() }
    }
}

impl<L: Copy + Eq + Hash> IdMap<L> {
    /// Maps `id` to `local`, replacing either's earlier mapping.
    pub fn insert(&mut self, id: ObjectId, local: L) {
        self.remove(&id);
        if let Some(old) = self.object.remove(&local) {
            self.local.remove(&old);
        }
        self.object.insert(local, id.clone());
        self.local.insert(id, local);
    }

    pub fn local(&self, id: &ObjectId) -> Option<L> {
        self.local.get(id).copied()
    }

    pub fn object(&self, local: L) -> Option<&ObjectId> {
        self.object.get(&local)
    }

    /// Forgets `id`; answers its local id.
    pub fn remove(&mut self, id: &ObjectId) -> Option<L> {
        let local = self.local.remove(id)?;
        self.object.remove(&local);
        Some(local)
    }

    /// Forgets `local`; answers its object id.
    pub fn remove_local(&mut self, local: L) -> Option<ObjectId> {
        let id = self.object.remove(&local)?;
        self.local.remove(&id);
        Some(id)
    }

    pub fn clear(&mut self) {
        self.local.clear();
        self.object.clear();
    }

    pub fn len(&self) -> usize {
        self.local.len()
    }

    pub fn is_empty(&self) -> bool {
        self.local.is_empty()
    }
}

/// A JSON value's text, for the contract 2 answers.
fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| Value::Null.to_string())
}

/// [`crate::KitDocument::fork_file`] for a kit whose files embed the document's KDM state
/// (`KitTemplates 1.0` TI1): `find` answers the KDM state's bytes in `file` (or `None`), `replace`
/// answers `file` holding the given content in its place, the same functions the kit's headless
/// `EmbeddedKdmState` calls. The copy is [`kition_kdm::file_fork::fork_file`], the code headless
/// `file.fork` runs, so a page and the headless executable fork alike.
pub fn fork_embedded<E: std::fmt::Display>(
    file: &[u8],
    schema: Arc<Schema>,
    find: impl FnOnce(&[u8]) -> Result<Option<Vec<u8>>, E>,
    replace: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, String> {
    kition_kdm::file_fork::fork_file(file, schema, find, replace).map(|(bytes, _)| bytes).map_err(|error| error.to_string())
}

/// `file` without the comment threads its embedded KDM state holds (`KitTemplates 1.0` TI5), for a
/// kit whose files embed the document's KDM state: `find` and `replace` are the container
/// functions [`fork_embedded`] takes. Every `CommentThread` is deleted with its `Comment`s (the
/// shared comment types, `kition_kdm::comment`); the document id and every other object stay. A
/// file that holds no KDM state, or no comment, comes back unchanged. The code is
/// [`kition_kdm::file_fork::drop_comments`].
pub fn drop_embedded_comments<E: std::fmt::Display>(
    file: &[u8],
    schema: Arc<Schema>,
    find: impl FnOnce(&[u8]) -> Result<Option<Vec<u8>>, E>,
    replace: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, String> {
    kition_kdm::file_fork::drop_comments(file, schema, find, replace).map_err(|error| error.to_string())
}

/// [`crate::KitDocument::instantiate_format`] for a kit whose files embed the document's KDM state
/// and keep their comments in it, with no template format and no times, revision or document
/// properties in its files (`KitTemplates 1.0` TF2, TI5): with `comments: "drop"` (the default) the
/// file without its comment threads ([`drop_embedded_comments`]), with `keep` the bytes as they
/// are; in both the template's own format, with no loss and no property written. `find` and
/// `replace` are the container functions [`fork_embedded`] takes. A template format
/// (`params.instantiates_as`) is `template_unsupported`: a kit with one writes its own
/// `instantiate_format`. A KDM state that does not read is `template_invalid`.
///
/// ```ignore
/// fn instantiate_format(bytes: &[u8], format: &str, params: &InstantiateFormatParams) -> Result<InstantiatedFormat, TemplateError> {
///     kition_kit::session::instantiate_embedded(bytes, format, params, MyModel::schema(), my_find, my_replace)
/// }
/// ```
pub fn instantiate_embedded<E: std::fmt::Display>(
    bytes: &[u8],
    format: &str,
    params: &crate::template::InstantiateFormatParams,
    schema: Arc<Schema>,
    find: impl FnOnce(&[u8]) -> Result<Option<Vec<u8>>, E>,
    replace: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>, E>,
) -> Result<crate::template::InstantiatedFormat, crate::template::TemplateError> {
    use crate::template::{InstantiatedFormat, TemplateComments, TemplateError};
    if let Some(document) = &params.instantiates_as {
        return Err(TemplateError::unsupported(format!(
            "{format} instantiates as {document}, and this kit's instantiate_format converts no template format"
        )));
    }
    match params.comments {
        TemplateComments::Keep => Ok(InstantiatedFormat::unchanged(bytes, format)),
        TemplateComments::Drop => {
            let bytes = drop_embedded_comments(bytes, schema, find, replace).map_err(TemplateError::invalid)?;
            Ok(InstantiatedFormat::unchanged(&bytes, format))
        }
    }
}
