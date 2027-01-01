// Copied from kition-sdk crates/kition-kdm/src/kdm_state.rs by scripts/sync-kit-host.mjs; change it there, not here.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::mem;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::content::{self, ContentVersion};
use crate::ids::new_lineage;
use crate::merge::MergeConflict;
use crate::read;
use crate::settled::settled;
use crate::store::op::{Change, Op, inverse, inverse_all};
use crate::store::scalar::Scalar;
use crate::store::transform::{edits_any, exclude, inverse_with_places, sequences_of, through};
use crate::store::{Field, Store};
use crate::tool_ids::ToolIds;
use crate::{ActorId, Changes, DocId, KDM_VERSION, KdmError, NodeRef, ObjectId, Origin, OriginKind, Result, Schema, TextRun, Tx, UndoScope};

mod invalid;
mod live;
mod touched;
pub use invalid::{InvalidValue, InvalidValues};
use live::Live;

/// The undo steps a scope keeps unless the kit says otherwise ([`KdmState::set_undo_limit`]); the
/// oldest beyond go.
const UNDO_LIMIT: usize = 100;

/// The changes a KDM state keeps in its log (plan 2026-11-24, section 1.7), and the bytes they may
/// hold: the oldest go first beyond either.
const LOG_CHANGES: usize = 10_000;
const LOG_BYTES: usize = 64 << 20;

/// A KDM state's version (plan 2026-11-24, section 1.3): its line of changes (`lineage`) and how
/// many changes of that line its state holds (`seq`). Two KDM states at one version hold one state.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version(Option<([u8; 16], u64)>);

impl Version {
    pub(crate) fn ticket() -> Self {
        Self::at(new_lineage(), 0)
    }

    /// The version before everything: every version includes it.
    pub fn empty() -> Self {
        Self(None)
    }

    /// The version's bytes: none for the empty version, else the 16 bytes of the lineage and
    /// `seq` as 8 bytes big-endian. Equal versions are equal bytes.
    pub fn encode(&self) -> Vec<u8> {
        match &self.0 {
            None => Vec::new(),
            Some((lineage, seq)) => [lineage.as_slice(), &seq.to_be_bytes()].concat(),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() {
            return Ok(Self::empty());
        }
        let bad = || KdmError::Encoding(format!("a version is 0 or 24 bytes, not {}", bytes.len()));
        let (lineage, seq) = bytes.split_first_chunk::<16>().ok_or_else(bad)?;
        let seq: [u8; 8] = seq.try_into().map_err(|_| bad())?;
        Ok(Self(Some((*lineage, u64::from_be_bytes(seq)))))
    }

    /// Whether this version holds every change `other` holds: `other` is empty, or on the same
    /// line and not after this one.
    pub fn includes(&self, other: &Version) -> bool {
        match (&self.0, &other.0) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some((mine, seq)), Some((theirs, other_seq))) => mine == theirs && seq >= other_seq,
        }
    }

    fn at(lineage: [u8; 16], seq: u64) -> Self {
        Self(Some((lineage, seq)))
    }
}

/// One node of a tree field, as [`KdmState::tree`] lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub node: NodeRef,
    /// The object the node names.
    pub object: ObjectId,
    /// `None` for a root.
    pub parent: Option<NodeRef>,
}

/// Objects and fields written by one undo step. `fields: None` holds the whole object
/// (creation or deletion); an empty set holds its existence and placement only.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UndoTouch {
    pub id: String,
    pub fields: Option<BTreeSet<String>>,
}

/// Merges `more` into `into`, which holds one touch per object sorted by id (and still does
/// afterwards): a touch of an object `into` holds adds its fields, or holds the whole object
/// (`fields: None`) when either does.
pub(crate) fn merge_undo_touches(into: &mut Vec<UndoTouch>, more: &[UndoTouch]) {
    fn add(held: &mut UndoTouch, touch: &UndoTouch) {
        match (&mut held.fields, &touch.fields) {
            (Some(fields), Some(more)) => fields.extend(more.iter().cloned()),
            _ => held.fields = None,
        }
    }
    let mut adding: Vec<&UndoTouch> = more.iter().collect();
    adding.sort_by(|a, b| a.id.cmp(&b.id));
    let mut held = mem::take(into).into_iter().peekable();
    let mut merged: Vec<UndoTouch> = Vec::with_capacity(held.len() + adding.len());
    for touch in adding {
        merged.extend(std::iter::from_fn(|| held.next_if(|next| next.id < touch.id)));
        match merged.last_mut() {
            Some(last) if last.id == touch.id => add(last, touch),
            _ => match held.next_if(|next| next.id == touch.id) {
                Some(mut next) => {
                    add(&mut next, touch);
                    merged.push(next);
                }
                None => merged.push(touch.clone()),
            },
        }
    }
    merged.extend(held);
    *into = merged;
}

/// What one [`KdmState::undo_in`] or [`KdmState::redo_in`] (and [`KdmState::undo`], [`KdmState::redo`])
/// took off its stack, top first, each step by its write footprint ([`KdmState::undo_touches_in`]).
///
/// In ordinary editing, a step with nothing left to change (its objects gone since, or its own changes cancelling
/// out) is **passed over**: it leaves the stack and changes nothing, and the call goes on to the
/// step below it. When one is taken back (`taken`), the steps passed over on the way join it: the
/// one redo (or undo) step the call leaves brings back all of them together. When none is (the
/// stack was empty, or held only steps to pass over), `taken` is `None`, the steps passed over
/// are gone from the stack all the same, and nothing changed: so [`KdmState::can_undo_in`] is
/// true before such a call and false after it, and the call answers that it did nothing.
/// In live editing the call consumes a single step, even when that step has no surviving effect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoOutcome {
    /// The steps passed over, top first.
    pub passed: Vec<Vec<UndoTouch>>,
    /// The step taken back, or `None` when none was.
    pub taken: Option<Vec<UndoTouch>>,
}

impl UndoOutcome {
    /// Whether a step was taken back.
    pub fn is_done(&self) -> bool {
        self.taken.is_some()
    }

    /// How many steps the call took off its stack: those passed over and the one taken back.
    pub fn steps(&self) -> usize {
        self.passed.len() + usize::from(self.taken.is_some())
    }
}

/// What one [`KdmState::merge_changes`] took into the document: the objects that changed, and the
/// undo scope its one step was recorded in (KitModel M12a).
///
/// A merged draft is a step of the **person** who accepts it, even when an agent made the draft
/// and the merge is recorded with the agent's origin: the person approved it. A kit that keeps an
/// undo history of its own beside the KDM state's records the step in `scope`, never in the scope
/// of the origin's kind. `scope` is `None` when no step was recorded: the draft changed nothing,
/// or the origin is `system` or `import`.
///
/// A merge whose operations and the kit's repair together leave the document as it was (an
/// agent's draft that only parents a shape to one the person deleted meanwhile, the repair
/// clearing the dangling parent) changes nothing: no change is logged, the version stays, no undo
/// step is recorded, and `objects` is empty and `scope` `None`, as for an empty draft. So
/// [`KdmState::undo_depth`] is what it was, and the person's next undo takes back their own step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftMerge {
    /// The objects that changed.
    pub objects: BTreeSet<ObjectId>,
    /// The undo scope the merge's step was recorded in: [`UndoScope::Person`], or `None` for none.
    pub scope: Option<UndoScope>,
}

/// The operations of one change as the log and the undo history hold them: shared, and, for an
/// undo or redo that took back a change exactly, that change's operations read backwards.
#[derive(Clone, Debug)]
struct Ops {
    ops: Arc<Vec<Op>>,
    /// The change is the inverse of `ops`.
    inverted: bool,
}

impl Ops {
    fn plain(ops: Vec<Op>) -> Self {
        Self { ops: Arc::new(ops), inverted: false }
    }

    /// The change's operations, in the order they applied.
    fn forward(&self) -> Vec<Op> {
        if self.inverted { inverse_all(self.ops.iter()) } else { self.ops.as_ref().clone() }
    }

    /// The change's operations, in the order they applied, each naming the positions it frees or
    /// takes (an exact undo's read with [`inverse_with_places`]): a draft's merge compares and
    /// carries the draft's operations over them.
    fn forward_placed(&self) -> Vec<Op> {
        if self.inverted { inverse_with_places(self.ops.iter()) } else { self.ops.as_ref().clone() }
    }

    /// The operations that take the change back.
    fn backward(&self) -> Vec<Op> {
        if self.inverted { self.ops.as_ref().clone() } else { inverse_all(self.ops.iter()) }
    }

    /// [`Ops::backward`], where a mark names what the change wrote too (`was`), as a register's
    /// and a map key's write does.
    fn backward_naming_marks(&self) -> Vec<Op> {
        if self.inverted {
            return self.backward();
        }
        self.ops
            .iter()
            .rev()
            .flat_map(|op| {
                let mut back = inverse(op);
                if let Op::TextMark { value: wrote, .. } = op {
                    for mark in &mut back {
                        if let Op::TextMark { start, end, was, .. } = mark {
                            *was = vec![(*start, *end, wrote.clone())];
                        }
                    }
                }
                back
            })
            .collect()
    }

    fn inverse(&self) -> Self {
        Self { ops: Arc::clone(&self.ops), inverted: !self.inverted }
    }

    fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Whether the change makes an object, anew or back.
    fn makes_objects(&self) -> bool {
        self.ops.iter().any(|op| if self.inverted { matches!(op, Op::Delete { .. }) } else { matches!(op, Op::Create { .. }) })
    }

    /// What [`Ops::forward`] makes, deletes and puts in lists, in its order, without copying it.
    fn steps(&self) -> impl Iterator<Item = ObjectStep<'_>> {
        let (count, inverted) = (self.ops.len(), self.inverted);
        (0..count).filter_map(move |at| match (self.ops.get(if inverted { count - 1 - at } else { at })?, inverted) {
            (Op::Create { id, .. }, false) | (Op::Delete { id, .. }, true) => Some(ObjectStep::Made(id)),
            (Op::Create { id, .. }, true) | (Op::Delete { id, .. }, false) => Some(ObjectStep::Deleted(id)),
            (Op::ListInsert { item, .. }, false) | (Op::ListRemove { item: Some(item), .. }, true) | (Op::ListMove { item: Some(item), .. }, _) => {
                Some(ObjectStep::Placed(item))
            }
            _ => None,
        })
    }

    /// The operations of [`Ops::forward`] that edit the positions of `fields`, for a transform:
    /// an undo's read with every position it frees or takes ([`inverse_with_places`]).
    fn forward_in(&self, fields: &HashSet<(&ObjectId, &str)>) -> Vec<Op> {
        if self.inverted {
            inverse_with_places(self.ops.iter()).into_iter().filter(|op| edits_any(op, fields)).collect()
        } else {
            self.ops.iter().filter(|op| edits_any(op, fields)).cloned().collect()
        }
    }
}

/// What an operation does to an object as a whole, or to its place in a list.
enum ObjectStep<'a> {
    Made(&'a ObjectId),
    Deleted(&'a ObjectId),
    /// Put in a list, or moved in one.
    Placed(&'a ObjectId),
}

/// One change of the log.
#[derive(Clone, Debug)]
struct Entry {
    seq: u64,
    actor: ActorId,
    origin: Origin,
    schema_version: u32,
    ops: Ops,
    /// For an undo or a redo: the changes (by `seq`) it took back. Composed with them it changes
    /// nothing, so a later undo is carried over neither ([`KdmState::carried_over`]).
    cancels: Vec<u64>,
    /// Whether it gave up the step `cancels` names ([`KdmState::take_back_step`]). While it is
    /// pending in live editing it is made again over each agreed batch, not carried over it.
    taken_back: bool,
    /// About the memory it holds, for the log's limit.
    size: usize,
}

/// The changes of this session, oldest first (plan 2026-11-24, section 1.7).
#[derive(Clone, Debug, Default)]
struct Log {
    /// The version's `seq` before the first entry.
    base: u64,
    entries: VecDeque<Entry>,
    bytes: usize,
    /// Earliest record needed by a live export or a rebase in progress.
    retain_from: Option<u64>,
    /// The lowest change that a pending taking back names ([`Entry::taken_back`]): each agreed batch
    /// reads it again, also when the server agreed to it long before.
    named: Option<u64>,
    /// Whether nothing is dropped, for the open undo group: the group may be taken back whole, and
    /// with it come the steps its first transactions took off the histories
    /// ([`KdmState::cancel_undo_group`]), which need the changes before it.
    held: bool,
}

impl Log {
    fn starting_at(base: u64) -> Self {
        Self { base, entries: VecDeque::new(), bytes: 0, retain_from: None, named: None, held: false }
    }

    fn push(&mut self, entry: Entry) {
        self.bytes += entry.size;
        self.entries.push_back(entry);
        self.trim();
    }

    fn trim(&mut self) {
        if self.held {
            return;
        }
        let needed = self.retain_from.into_iter().chain(self.named).min();
        while self.entries.len() > LOG_CHANGES || (self.bytes > LOG_BYTES && self.entries.len() > 1) {
            if needed.is_some_and(|seq| self.entries.front().is_some_and(|entry| entry.seq >= seq)) {
                break;
            }
            let Some(first) = self.entries.pop_front() else { break };
            self.bytes -= first.size;
            self.base = first.seq;
        }
    }

    /// Keeps what the takings back after `agreed`, which are pending, name, and no more than that.
    fn keep_named_after(&mut self, agreed: u64) {
        self.named = self.after(agreed).filter(|entry| entry.taken_back).flat_map(|entry| entry.cancels.iter().copied()).min();
    }

    /// Whether the log holds every change after `seq`.
    fn covers(&self, seq: u64) -> bool {
        seq >= self.base
    }

    fn after(&self, seq: u64) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |entry| entry.seq > seq)
    }

    fn get(&self, seq: u64) -> Option<&Entry> {
        seq.checked_sub(self.base + 1).and_then(|at| usize::try_from(at).ok()).and_then(|at| self.entries.get(at)).filter(|entry| entry.seq == seq)
    }

    /// Drops the entries after `seq`.
    fn truncate(&mut self, seq: u64) {
        while self.entries.back().is_some_and(|entry| entry.seq > seq) {
            if let Some(last) = self.entries.pop_back() {
                self.bytes -= last.size;
            }
        }
    }
}

/// About the memory a change's operations hold.
fn size_of_ops(ops: &[Op]) -> usize {
    ops.iter()
        .map(|op| {
            192 + match op {
                Op::TextInsert { text, .. } => text.len(),
                Op::TextDelete { was, .. } => was.iter().map(|run| run.insert.len() + 32).sum(),
                Op::Create { object, .. } => 64 * object.fields().count(),
                Op::Delete { was: Some(object), .. } => 64 * object.fields().count(),
                _ => 0,
            }
        })
        .sum()
}

/// One copy of one document.
pub struct KdmState {
    store: Store,
    schema: Arc<Schema>,
    actor: ActorId,
    lineage: [u8; 16],
    seq: u64,
    log: Log,
    undo: Histories,
    live: Option<Live>,
    /// Set between [`KdmState::begin_undo_group`] and [`KdmState::end_undo_group`].
    grouping: bool,
    /// The number of the last change before the open undo group, while nothing came in from
    /// elsewhere since: what [`KdmState::cancel_undo_group`] goes back to.
    group_start: Option<u64>,
    changed: Changes,
    /// The newest schema version a change this KDM state applied was written under (rule M5a).
    author_schema: Option<u32>,
    /// The tool ids of the current state, once read ([`KdmState::tool_ids`]); every change of the
    /// state drops them ([`KdmState::state_changed`]).
    tool_ids: std::sync::Mutex<Option<Arc<ToolIds>>>,
    /// The fields holding a value the schema does not allow, once read ([`KdmState::invalid_values`]).
    invalid: std::sync::Mutex<Option<invalid::Held>>,
    /// The objects of the schema's root type ([`KdmState::root_id`]), kept as changes create and
    /// delete them.
    roots: BTreeSet<ObjectId>,
}

impl KdmState {
    /// A new, empty document. Only one KDM state creates a document; others [`KdmState::load`] it.
    pub fn create(schema: Arc<Schema>, doc_id: DocId, actor: ActorId) -> Result<Self> {
        Self::create_with(schema, doc_id, actor, &Origin::system("create"), |_| Ok(())).map(|(kdm_state, ())| kdm_state)
    }

    /// A new document whose initial content `build` writes before the change log and undo
    /// history start: file imports and other bulk builds.
    pub fn create_with<R>(
        schema: Arc<Schema>,
        doc_id: DocId,
        actor: ActorId,
        origin: &Origin,
        build: impl FnOnce(&mut Tx<'_>) -> Result<R>,
    ) -> Result<(Self, R)> {
        let mut store = Store::new(doc_id, schema.kit.clone(), u64::from(schema.schema_version));
        let (value, ops) = {
            let mut tx = Tx::new(&store, &schema);
            let value = build(&mut tx)?;
            (value, tx.finish())
        };
        if ops.iter().any(|op| matches!(op, Op::SchemaVersion { .. })) && origin.kind != OriginKind::System {
            return Err(raise_refused(origin));
        }
        store.apply_all(ops, &schema).map_err(applying_failed)?;
        let author = schema.schema_version;
        let mut kdm_state = Self::attach(store, schema, actor, new_lineage(), 0);
        kdm_state.author_schema = Some(author);
        Ok((kdm_state, value))
    }

    fn attach(store: Store, schema: Arc<Schema>, actor: ActorId, lineage: [u8; 16], seq: u64) -> Self {
        let roots = roots_of(&store, &schema);
        Self {
            store,
            schema,
            actor,
            lineage,
            seq,
            log: Log::starting_at(seq),
            undo: Histories::default(),
            live: None,
            grouping: false,
            group_start: None,
            changed: Changes::default(),
            author_schema: None,
            tool_ids: std::sync::Mutex::new(None),
            invalid: std::sync::Mutex::new(None),
            roots,
        }
    }

    /// Follows the objects of the root type through operations that applied (`forward`) or whose
    /// inverses applied.
    fn track_roots(&mut self, ops: &[Op], forward: bool) {
        let root = self.schema.root.as_str();
        for op in ops {
            match (op, forward) {
                (Op::Create { id, object, .. }, true) | (Op::Delete { id, was: Some(object), .. }, false) => {
                    if &**object.ty() == root {
                        self.roots.insert(id.clone());
                    }
                }
                (Op::Delete { id, .. }, true) | (Op::Create { id, .. }, false) => {
                    self.roots.remove(id);
                }
                _ => {}
            }
        }
    }

    /// The document's root object: the first object (by id) of the schema's root type, without a
    /// walk of the document.
    pub fn root_id(&self) -> Option<ObjectId> {
        self.roots.first().cloned()
    }

    /// The tool ids of the objects `ids`, read only at them ([`ToolIds::of_objects`]) when that is
    /// exact, else the whole document's ([`KdmState::tool_ids`]): what a call naming a few objects
    /// (an agent's reply, the root of `model/describe`) costs is those objects.
    pub fn tool_ids_of(&self, ids: &BTreeSet<ObjectId>) -> Arc<ToolIds> {
        let store = &self.store;
        let schema = &self.schema;
        let read = ToolIds::of_objects(schema, ids, &|id| store.object(id).map(|object| object.ty().to_string()), &|id, field| {
            read::register(store, schema, id, field).unwrap_or(Value::Null)
        });
        read.map_or_else(|| self.tool_ids(), Arc::new)
    }

    /// Drops what was read from the state before it changed (the tool ids).
    fn state_changed(&mut self) {
        *self.tool_ids.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The tool ids of the current state ([`ToolIds::of_kdm_state`]), read once per state: calls
    /// with no change between them answer one table without reading the document again (an
    /// engine names every agent reply with them, `modelReply`).
    pub fn tool_ids(&self) -> Arc<ToolIds> {
        let mut held = self.tool_ids.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ids) = held.as_ref() {
            return Arc::clone(ids);
        }
        let ids = Arc::new(ToolIds::of_kdm_state(self));
        *held = Some(Arc::clone(&ids));
        ids
    }

    /// Opens the content of a person's file (`content.json`) as a writable KDM state of `actor`, on
    /// a new line of changes: what a kit calls wherever it reads a file. Refuses what
    /// [`KdmState::load`] refuses, and ([`KdmError::HostSnapshot`]) a host's snapshot: a file holds
    /// no version (data model 7.4, C10), and one read as a snapshot would keep another session's
    /// line of changes and may name objects it does not hold (C13). A document of another kit or
    /// of a newer schema is refused as that, whether or not it holds a version.
    pub fn load_content(schema: Arc<Schema>, bytes: &[u8], actor: ActorId) -> Result<Self> {
        let content = content::decode(content::read(bytes, "KDM content", &schema)?)?;
        Self::check_document(&schema, &content)?;
        if content.version.is_some() {
            return Err(KdmError::HostSnapshot);
        }
        let store = Self::checked_store(&schema, content)?;
        Ok(Self::attach(store, schema, actor, new_lineage(), 0))
    }

    /// Opens a state a host stored or a session handed over as a writable KDM state of `actor`: a
    /// snapshot, at the version it holds, or content, on a new line of changes. Never for the bytes
    /// of a person's file, where a snapshot is a fault ([`KdmState::load_content`]). Refuses
    /// ([`KdmError::Schema`]) a document of another kit or of another KDM version,
    /// ([`KdmError::NewerSchema`]) one whose minimum schema version (rule M20) is newer than
    /// `schema`'s, and ([`KdmError::Encoding`]) bytes that are not content.
    pub fn load(schema: Arc<Schema>, bytes: &[u8], actor: ActorId) -> Result<Self> {
        let read = content::read(bytes, "KDM content", &schema)?;
        Self::loaded(schema, read, actor)
    }

    /// [`KdmState::load`] of the bytes `reader` yields, read in chunks as the parser needs them: a
    /// large stored state streamed from the host's store is never held whole beside the store it
    /// fills. Not for a person's file, as `load` is not ([`KdmState::load_content`]). Answers and
    /// refuses what `load` does for the same bytes (an error reading them is
    /// [`KdmError::Encoding`]).
    pub fn load_from(schema: Arc<Schema>, reader: impl std::io::Read, actor: ActorId) -> Result<Self> {
        let read = content::read_from(reader, "KDM content", &schema)?;
        Self::loaded(schema, read, actor)
    }

    /// The KDM state of what [`content::read`] read.
    fn loaded(schema: Arc<Schema>, read: content::Read, actor: ActorId) -> Result<Self> {
        if read.top.as_ref().is_some_and(|top| top.contains_key("changes")) {
            return Err(KdmError::Encoding("not a snapshot: these are changes only (load a snapshot or content)".into()));
        }
        let content = content::decode(read)?;
        let version = content.version;
        let store = Self::checked_store(&schema, content)?;
        let (lineage, seq, author) = match version {
            Some(version) => (version.lineage, version.seq, version.author_schema_version.and_then(|author| u32::try_from(author).ok())),
            None => (new_lineage(), 0, None),
        };
        let mut kdm_state = Self::attach(store, schema, actor, lineage, seq);
        kdm_state.author_schema = author;
        Ok(kdm_state)
    }

    /// Refuses `content` of another kit, or of a newer schema than `schema`.
    fn check_document(schema: &Schema, content: &content::Content) -> Result<()> {
        if content.kit != schema.kit {
            return Err(KdmError::Schema(format!("the document belongs to \"{}\", not `{}`", content.kit, schema.kit)));
        }
        if content.schema_version > u64::from(schema.schema_version) {
            return Err(KdmError::NewerSchema { found: content.schema_version, reads: schema.schema_version });
        }
        Ok(())
    }

    /// The store of `content`, checked against `schema`.
    fn checked_store(schema: &Schema, content: content::Content) -> Result<Store> {
        Self::check_document(schema, &content)?;
        let store = Store::from_content(content)?;
        read::check_projected_storage(&store, schema)?;
        Ok(store)
    }

    pub fn doc_id(&self) -> DocId {
        self.store.doc_id
    }

    pub fn actor(&self) -> ActorId {
        self.actor
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn version(&self) -> Version {
        Version::at(self.lineage, self.seq)
    }

    /// The document's minimum schema version (rule M20): the version it was created with, or the
    /// largest one a transaction raised it to ([`Tx::raise_schema_version`]).
    pub fn min_schema_version(&self) -> u32 {
        u32::try_from(self.store.schema_version).unwrap_or(u32::MAX)
    }

    /// The newest schema version a change this KDM state applied in this session was written under
    /// (rule M5a: every change records its author's schema version), or `None` before any. A
    /// version above this KDM state's schema means someone edits the document with a newer kit.
    pub fn author_schema_version(&self) -> Option<u32> {
        self.author_schema
    }

    /// Runs `f` as one transaction: one change, one undo step (of its origin's scope, M12a), one
    /// origin. Operations are staged while `f` runs and applied only if it succeeds: if `f` fails,
    /// the document, its version, and its exports are unchanged and the error is returned.
    pub fn transact<R>(&mut self, origin: &Origin, f: impl FnOnce(&mut Tx<'_>) -> Result<R>) -> Result<R> {
        let schema = Arc::clone(&self.schema);
        let (value, ops) = {
            let mut tx = Tx::new(&self.store, &schema).live(self.live.is_some());
            let value = f(&mut tx)?;
            (value, tx.finish())
        };
        if ops.is_empty() {
            return Ok(value);
        }
        if ops.iter().any(|op| matches!(op, Op::SchemaVersion { .. })) && origin.kind != OriginKind::System {
            return Err(raise_refused(origin));
        }
        let applied = self.store.apply_all(ops, &schema).map_err(applying_failed)?;
        let touches = UndoScope::of(origin.kind).map(|_| touches_of(&applied));
        self.changed.extend(changes_of(&applied));
        let ops = Ops::plain(applied);
        let seq = self.commit(origin, ops.clone(), self.schema.schema_version, Vec::new());
        if let (Some(scope), Some(touches)) = (UndoScope::of(origin.kind), touches) {
            self.undo.record(scope, seq, ops, touches, self.grouping);
        }
        Ok(value)
    }

    /// Logs an applied change as the next one (an undo or a redo with the changes it `cancels`);
    /// answers its `seq`.
    fn commit(&mut self, origin: &Origin, ops: Ops, schema_version: u32, cancels: Vec<u64>) -> u64 {
        self.state_changed();
        self.track_roots(&ops.ops, !ops.inverted);
        if self.live.is_some_and(|live| live.agreed == self.seq) {
            self.lineage = new_lineage();
        }
        self.seq += 1;
        let size = if ops.inverted { 96 } else { 96 + size_of_ops(&ops.ops) };
        self.author_schema = self.author_schema.max(Some(schema_version));
        let base = self.log.base;
        let size = size + 8 * cancels.len();
        self.log.push(Entry { seq: self.seq, actor: self.actor, origin: origin.clone(), schema_version, ops, cancels, taken_back: false, size });
        if self.log.base != base {
            self.undo.drop_before(self.log.base);
        }
        self.seq
    }

    pub fn exists(&self, id: &ObjectId) -> bool {
        self.store.contains(id)
    }

    pub fn object_type(&self, id: &ObjectId) -> Result<String> {
        read::object_type(&self.store, id)
    }

    pub fn get(&self, id: &ObjectId, field: &str) -> Result<Value> {
        read::register(&self.store, &self.schema, id, field)
    }

    pub fn text(&self, id: &ObjectId, field: &str) -> Result<String> {
        Ok(read::text(&self.store, &self.schema, id, field)?.map(|text| text.string()).unwrap_or_default())
    }

    /// A text field as runs of characters with equal marks (rule M19), in order: adjacent runs
    /// differ in their marks, no run is empty, and only the field's declared marks appear. A field
    /// that declares no marks reads as one unmarked run (none when empty). Positions are counted
    /// in Unicode scalar values (`insert.chars().count()`).
    pub fn text_delta(&self, id: &ObjectId, field: &str) -> Result<Vec<TextRun>> {
        read::text_runs(&self.store, &self.schema, id, field)
    }

    pub fn list(&self, id: &ObjectId, field: &str) -> Result<Vec<ObjectId>> {
        Ok(read::list(&self.store, &self.schema, id, field)?.to_vec())
    }

    /// One key of a map field, or `null`.
    pub fn map_get(&self, id: &ObjectId, field: &str, key: &str) -> Result<Value> {
        Ok(read::map(&self.store, &self.schema, id, field)?.and_then(|entries| entries.get_text(key)).map_or(Value::Null, Scalar::to_value))
    }

    /// A map field's keys and values, sorted by key (code point order, as in the canonical state).
    pub fn map_entries(&self, id: &ObjectId, field: &str) -> Result<Vec<(String, Value)>> {
        Ok(read::map(&self.store, &self.schema, id, field)?
            .map(|entries| entries.iter().map(|(key, value)| (key.to_text(), value.to_value())).collect())
            .unwrap_or_default())
    }

    /// The tree's nodes in pre-order (each parent before its children, siblings in order). A node
    /// naming an object the document does not hold is skipped with its subtree, as in
    /// [`KdmState::state_json`].
    pub fn tree(&self, id: &ObjectId, field: &str) -> Result<Vec<TreeEntry>> {
        let mut out = Vec::new();
        let Some(tree) = read::tree(&self.store, &self.schema, id, field)? else { return Ok(out) };
        let mut stack: Vec<(&ObjectId, Option<NodeRef>)> = tree.children(None).iter().rev().map(|node| (node, None)).collect();
        while let Some((node, parent)) = stack.pop() {
            if !self.store.contains(node) {
                continue;
            }
            let handle = NodeRef(node.clone());
            stack.extend(tree.children(Some(node)).iter().rev().map(|child| (child, Some(handle.clone()))));
            out.push(TreeEntry { node: handle, object: node.clone(), parent });
        }
        Ok(out)
    }

    /// Ids of the objects of type `ty`, sorted. One pass over the objects.
    pub fn objects_of_type(&self, ty: &str) -> Vec<ObjectId> {
        read::objects_of_type(&self.store, ty)
    }

    /// Every object's id by its type, in one pass: [`KdmState::objects_of_type`] for all types.
    pub(crate) fn objects_by_type(&self) -> std::collections::HashMap<String, Vec<ObjectId>> {
        read::objects_by_type(&self.store)
    }

    /// The changes a KDM state at `since` lacks (plan 2026-11-24, section 1.4): none when `since`
    /// is this version or ahead of it on its line; the changes after it, in order, when `since` is
    /// on this KDM state's line and in its log; otherwise a snapshot ([`KdmState::snapshot`]). The bytes carry the document's
    /// id; see [`KdmState::import_changes`].
    pub fn export_changes(&self, since: &Version) -> Result<Vec<u8>> {
        use crate::live_port::LiveRequest;
        match LiveRequest::exporting(since) {
            Some(LiveRequest::Export) => {
                return if self.live.is_some_and(|live| live.agreed == self.seq) { Ok(Vec::new()) } else { self.export_live() };
            }
            Some(LiveRequest::TouchedObjects(batches)) => {
                let sets = self.touched_objects(&batches)?;
                let ids: Vec<Vec<&str>> = sets.iter().map(|set| set.iter().map(ObjectId::as_str).collect()).collect();
                return serde_json::to_vec(&ids).map_err(|e| KdmError::Encoding(e.to_string()));
            }
            Some(LiveRequest::InvalidValues(limit)) => {
                return serde_json::to_vec(&self.invalid_values(limit)).map_err(|e| KdmError::Encoding(e.to_string()));
            }
            _ => {}
        }
        match &since.0 {
            Some((lineage, seq)) if *lineage == self.lineage && *seq <= self.seq && self.log.covers(*seq) => self.changes_bytes(*seq),
            // Ahead on this line: this KDM state has nothing that one lacks.
            Some((lineage, seq)) if *lineage == self.lineage && *seq > self.seq => self.changes_bytes(self.seq),
            _ => self.snapshot(),
        }
    }

    /// The changes after `seq` (in the log) as bytes.
    fn changes_bytes(&self, seq: u64) -> Result<Vec<u8>> {
        self.change_range(seq, self.seq, self.lineage)
    }

    fn change_range(&self, seq: u64, end: u64, lineage: [u8; 16]) -> Result<Vec<u8>> {
        let changes: Vec<Value> = self
            .log
            .after(seq)
            .take_while(|entry| entry.seq <= end)
            .map(|entry| {
                Change {
                    seq: entry.seq,
                    actor: entry.actor,
                    origin: entry.origin.clone(),
                    schema_version: entry.schema_version,
                    ops: entry.ops.forward(),
                }
                .to_json()
            })
            .collect();
        let after_actor = self.log.get(seq).map_or(Value::Null, |entry| Value::String(format!("{:016x}", entry.actor.get())));
        let bytes = serde_json::to_vec(&json!({
            "kdm": KDM_VERSION,
            "docId": self.store.doc_id.to_string(),
            "lineage": Uuid::from_bytes(lineage).to_string(),
            "after": { "seq": seq, "actor": after_actor },
            "changes": changes,
        }))
        .map_err(|error| KdmError::Encoding(error.to_string()))?;
        Ok(bytes)
    }

    /// Applies another KDM state's changes or snapshot (plan 2026-11-24, section 1.4) and answers
    /// the objects whose state changed.
    ///
    /// Changes: those this KDM state has already are skipped, so importing twice is harmless; the
    /// first new one must follow this KDM state's version, else [`KdmError::Stale`] and nothing
    /// changes, as when an operation's precondition does not hold. Each operation is checked
    /// against the schema as a transaction's is (a field used as another kind, a value a
    /// transaction refuses, an item of another type): a refusal is the transaction's error
    /// ([`KdmError::InvalidValue`]) and the whole import is refused. A snapshot replaces the state
    /// when it is on this KDM state's line and not behind it (or when this KDM state has applied no
    /// change yet), else [`KdmError::Stale`]. Bytes that are neither are [`KdmError::Encoding`];
    /// another document's are [`KdmError::WrongDocument`]; changes that raise the minimum schema
    /// version above this KDM state's schema are [`KdmError::NewerSchema`]. A refused import changes
    /// nothing.
    pub fn import_changes(&mut self, bytes: &[u8]) -> Result<BTreeSet<ObjectId>> {
        if let Some(request) = crate::live_port::LiveRequest::from_import(bytes) {
            return request.apply(self, |_, _| Ok(()));
        }
        // A snapshot's objects are read straight into store objects (never a JSON tree of them).
        let schema = Arc::clone(&self.schema);
        let read = content::read(bytes, "KDM changes", &schema)?;
        let top = read.top.as_ref();
        let doc_id =
            top.and_then(|top| top.get("docId")).and_then(Value::as_str).ok_or_else(|| KdmError::Encoding("not KDM changes: no `docId`".into()))?;
        let doc_id = DocId::parse(doc_id)?;
        if doc_id != self.store.doc_id {
            return Err(KdmError::WrongDocument { expected: self.store.doc_id.to_string(), found: doc_id.to_string() });
        }
        if top.is_some_and(|top| top.contains_key("changes")) {
            let content::Read { top, .. } = read;
            let before = self.seq;
            let changed = self.import_change_list(&Value::Object(top.unwrap_or_default()))?;
            if self.seq > before && self.live.is_some_and(|live| live.agreed == before) {
                self.lineage = new_lineage();
            }
            return Ok(changed);
        }
        if read.objects.is_some() {
            if self.live.is_some() {
                return Err(KdmError::Stale("a live session starts from its save point".into()));
            }
            return self.import_snapshot(read);
        }
        Err(KdmError::Encoding("not KDM changes: neither changes nor a snapshot".into()))
    }

    fn import_change_list(&mut self, value: &Value) -> Result<BTreeSet<ObjectId>> {
        let bad = |what: &str| KdmError::Encoding(format!("not KDM changes: no valid `{what}`"));
        let lineage = value.get("lineage").and_then(Value::as_str).and_then(|text| Uuid::parse_str(text).ok()).ok_or_else(|| bad("lineage"))?;
        if *lineage.as_bytes() != self.lineage {
            return Err(KdmError::Stale(OTHER_LINE.into()));
        }
        let after = value.get("after").and_then(|after| after.get("seq")).and_then(Value::as_u64).ok_or_else(|| bad("after"))?;
        if after > self.seq {
            return Err(KdmError::Stale(format!("the changes follow version {after}; this KDM state is at {}", self.seq)));
        }
        let after_actor =
            value.get("after").and_then(|after| after.get("actor")).and_then(Value::as_str).and_then(|hex| u64::from_str_radix(hex, 16).ok());
        if let (Some(theirs), Some(mine)) = (after_actor, self.log.get(after))
            && theirs != mine.actor.get()
        {
            return Err(KdmError::Stale(DIVERGED.into()));
        }
        let list = value.get("changes").and_then(Value::as_array).ok_or_else(|| bad("changes"))?;
        let changes = list.iter().map(|change| Change::from_json(change, &self.schema)).collect::<Result<Vec<_>>>()?;
        let start = self.seq;
        let author = self.author_schema;
        let mut changed = Changes::default();
        let mut failure = None;
        for change in changes {
            if change.seq <= self.seq {
                // Held already, unless this KDM state's change of that number is another one.
                if self.log.get(change.seq).is_some_and(|mine| mine.actor != change.actor) {
                    failure = Some(KdmError::Stale(DIVERGED.into()));
                    break;
                }
                continue;
            }
            if change.seq != self.seq + 1 {
                failure = Some(KdmError::Stale(format!("change {} does not follow version {}", change.seq, self.seq)));
                break;
            }
            match self.store.apply_all_checked(change.ops, &self.schema) {
                Ok(applied) => {
                    self.state_changed();
                    self.track_roots(&applied, true);
                    changed.extend(changes_of(&applied));
                    self.seq = change.seq;
                    let ops = Ops::plain(applied);
                    let size = 96 + size_of_ops(&ops.ops);
                    self.author_schema = self.author_schema.max(Some(change.schema_version));
                    let base = self.log.base;
                    self.log.push(Entry {
                        seq: change.seq,
                        actor: change.actor,
                        origin: change.origin,
                        schema_version: change.schema_version,
                        ops,
                        cancels: Vec::new(),
                        taken_back: false,
                        size,
                    });
                    if self.log.base != base {
                        self.undo.drop_before(self.log.base);
                    }
                }
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        if failure.is_none() && self.store.schema_version > u64::from(self.schema.schema_version) {
            failure = Some(KdmError::NewerSchema { found: self.store.schema_version, reads: self.schema.schema_version });
        }
        if failure.is_none()
            && let Err(error) = read::check_projected_storage(&self.store, &self.schema)
        {
            failure = Some(error);
        }
        if let Some(error) = failure {
            self.rewind(start)?;
            self.author_schema = author;
            return Err(error);
        }
        if self.seq != start {
            // The open group can no longer be taken back whole, so nothing is kept for that.
            self.group_start = None;
            self.log.held = false;
            self.log.trim();
            self.undo.drop_before(self.log.base);
        }
        let objects = changed.objects().clone();
        self.changed.extend(changed);
        Ok(objects)
    }

    /// Takes back the changes logged after `seq`, newest first (an import that failed part way).
    fn rewind(&mut self, seq: u64) -> Result<()> {
        let undone: Vec<Op> = self.log.after(seq).collect::<Vec<_>>().into_iter().rev().flat_map(|entry| entry.ops.backward()).collect();
        for op in undone {
            let done = self.store.apply(op, &self.schema).map_err(applying_failed)?;
            self.track_roots(std::slice::from_ref(&done), true);
        }
        self.log.truncate(seq);
        self.seq = seq;
        self.state_changed();
        // A state read after `seq` is on changes that are gone: another may take its number.
        let invalid = self.invalid.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        *invalid = invalid.take().filter(|held| held.seq <= seq);
        Ok(())
    }

    /// Takes back the changes this KDM state logged after `version`, newest first: its state,
    /// version and log become what they were at `version`, and the undo and redo steps of those
    /// changes go. For a KDM state whose changes were refused where they were sent (a scratch
    /// KDM state whose change the engine did not take): its log up to `version` stays, so
    /// [`KdmState::changes_since`] an earlier version still answers, as it would not on a KDM state
    /// loaded again. In live editing that is any version since what the server agreed to, also the
    /// one before the first change that waits, which is on the server's line. Refuses
    /// ([`KdmError::HistoryMissing`]) a version on another line, ahead of this KDM state, or older
    /// than its log; then nothing changes. Answers the objects whose state changed.
    pub fn take_back_to(&mut self, version: &Version) -> Result<BTreeSet<ObjectId>> {
        let Some((lineage, seq)) = version.0 else { return Err(KdmError::HistoryMissing(VERSION_NOT_HELD.into())) };
        let agreed = self.live.is_some_and(|live| lineage == live.lineage && seq == live.agreed);
        if !agreed && (lineage != self.lineage || seq > self.seq || self.live.is_some_and(|live| seq < live.agreed)) {
            return Err(KdmError::HistoryMissing(VERSION_NOT_HELD.into()));
        }
        if !self.log.covers(seq) {
            return Err(KdmError::HistoryMissing(BEFORE_LOG.into()));
        }
        let objects = self.take_back(seq)?;
        self.end_undo_group();
        Ok(objects)
    }

    /// Takes back the changes logged after `seq`, which the log holds, with their undo and redo
    /// steps; answers the objects whose state changed.
    fn take_back(&mut self, seq: u64) -> Result<BTreeSet<ObjectId>> {
        let objects = changes_of(&self.log.after(seq).flat_map(|entry| entry.ops.forward()).collect::<Vec<_>>()).objects().clone();
        self.rewind(seq)?;
        if let Some(live) = self.live
            && seq == live.agreed
        {
            self.lineage = live.lineage;
        }
        self.undo.drop_after(seq);
        self.changed.extend(Changes::from(objects.clone()));
        Ok(objects)
    }

    fn import_snapshot(&mut self, read: content::Read) -> Result<BTreeSet<ObjectId>> {
        let content = content::decode(read)?;
        let Some(version) = content.version else { return Err(KdmError::Stale("content without a version continues no line of changes".into())) };
        let fresh = self.seq == 0 && self.log.entries.is_empty();
        if !(fresh || (version.lineage == self.lineage && version.seq >= self.seq)) {
            return Err(KdmError::Stale(format!("the snapshot is not ahead of this KDM state on its line (it is at {})", version.seq)));
        }
        if version.lineage == self.lineage && version.seq == self.seq {
            return Ok(BTreeSet::new());
        }
        let store = Self::checked_store(&self.schema, content)?;
        let mut changed = BTreeSet::new();
        for (id, object) in self.store.objects() {
            if store.object(id) != Some(object) {
                changed.insert(id.clone());
            }
        }
        for (id, _) in store.objects() {
            if !self.store.contains(id) {
                changed.insert(id.clone());
            }
        }
        self.store = store;
        self.state_changed();
        *self.invalid.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.roots = roots_of(&self.store, &self.schema);
        self.author_schema = self.author_schema.max(version.author_schema_version.and_then(|author| u32::try_from(author).ok()));
        self.lineage = version.lineage;
        self.seq = version.seq;
        self.log = Log::starting_at(version.seq);
        self.undo.clear();
        self.end_undo_group();
        self.changed.extend(Changes::from(changed.clone()));
        Ok(changed)
    }

    /// The objects changed since the last call (of this or [`KdmState::take_changes`]), by local
    /// transactions, undo and redo, or imports.
    pub fn take_changed(&mut self) -> BTreeSet<ObjectId> {
        mem::take(&mut self.changed).into_objects()
    }

    /// [`KdmState::take_changed`] with the map keys written, and their values now, in objects whose
    /// only changes were writes to map keys: a projection reads nothing back for them.
    pub fn take_changes(&mut self) -> Changes {
        mem::take(&mut self.changed)
    }

    /// The document's state with its version (data model 7.4, rule C10): for the host's store,
    /// drafts, pages and new KDM states. Never written into a person's file
    /// ([`KdmState::content_snapshot`] is).
    pub fn snapshot(&self) -> Result<Vec<u8>> {
        let version = ContentVersion { lineage: self.lineage, seq: self.seq, author_schema_version: self.author_schema.map(u64::from) };
        content::write(&self.store, Some(version))
    }

    /// The document's **content**: what a kit writes into a person's file (data model 7.4). It
    /// depends on the state alone: a document saved again unchanged is the same bytes, and so is
    /// the same state saved by anyone.
    pub fn content_snapshot(&self) -> Result<Vec<u8>> {
        content::write(&self.store, None)
    }

    /// Undoes the person's last transaction on this KDM state (the `person` scope, M12a). Changes
    /// from other scopes and imports are kept, including later changes to the same object and to
    /// the same field: a register written since by someone else keeps that value (M12), and text
    /// and list positions follow the changes made since. The objects it changes are reported by
    /// [`KdmState::take_changed`]. The answer says which steps the call took ([`UndoOutcome`]).
    pub fn undo(&mut self) -> Result<UndoOutcome> {
        self.undo_or_redo(UndoScope::Person, true)
    }

    /// Redoes the person's last undone transaction, keeping later changes like [`KdmState::undo`].
    pub fn redo(&mut self) -> Result<UndoOutcome> {
        self.undo_or_redo(UndoScope::Person, false)
    }

    /// Undoes the last transaction of `scope` on this KDM state, like [`KdmState::undo`] for the person.
    pub fn undo_in(&mut self, scope: UndoScope) -> Result<UndoOutcome> {
        self.undo_or_redo(scope, true)
    }

    /// Redoes the last undone transaction of `scope`, like [`KdmState::redo`] for the person.
    pub fn redo_in(&mut self, scope: UndoScope) -> Result<UndoOutcome> {
        self.undo_or_redo(scope, false)
    }

    /// The number of `scope`'s last undo step, for [`KdmState::take_back_step`]; 0 when there is
    /// none. Every step gets a number of its own when it is made (a redo makes one too), higher
    /// than those before it and never given again by this KDM state. A transaction that joins a
    /// step ([`KdmState::begin_undo_group`], [`KdmState::transact_in_step`]) leaves its number, and
    /// so does everything that is no step of the scope: an import, a batch received or agreed to in
    /// live editing, a step of the other scope.
    pub fn undo_step(&self, scope: UndoScope) -> u64 {
        self.undo.get(scope).undo.last().map_or(0, Step::number)
    }

    /// The undo steps `scope` holds, the oldest first, each by the numbers it was made with
    /// ([`KdmState::undo_step`]): one, or several when a batch that live editing agreed to made them
    /// one ([`KdmState::accept_live`]). A group whose transactions were agreed to in two batches is
    /// two steps of the same number. A kit that keeps an undo label of its own per step notes the
    /// step's number with it, and puts its labels together, and apart, by this after such a batch.
    pub fn undo_steps(&self, scope: UndoScope) -> Vec<Vec<u64>> {
        self.undo.get(scope).undo.iter().map(Step::numbers).collect()
    }

    /// Takes back the step `step` of `scope` ([`KdmState::undo_step`]), keeping the changes made
    /// since, and forgets it: it is not left to redo. For an edit whose next value takes its place,
    /// such as a preview's, or that is given up. Answers whether it did: `false`, with nothing
    /// changed, when `step` is not the scope's last one any more, or when live editing no longer
    /// holds what the step wrote over.
    ///
    /// It takes back that step alone. An undo passes over a step with nothing left to change (its
    /// object deleted since) and goes on to the one below it; this one ends there, and the step is
    /// gone. And steps that one agreed batch of live editing made into one ([`KdmState::accept_live`])
    /// are parted again for it.
    ///
    /// The document is then as if the step had not been: in live editing too a register, a map key
    /// or a character's mark that someone else wrote since keeps that value, and one whose agreed
    /// value came under the step shows it, where an undo puts back what the author saw (rules L8
    /// and L11). Only a time the step wrote to a bookkeeping field stays while others edit (L5).
    pub fn take_back_step(&mut self, scope: UndoScope, step: u64) -> Result<bool> {
        if step == 0 || self.undo_step(scope) != step {
            return Ok(false);
        }
        let parts: Vec<(u64, Ops)> = self
            .undo
            .get(scope)
            .undo
            .iter()
            .flat_map(|held| &held.parts)
            .filter(|part| part.step == step)
            .map(|part| (part.seq, part.ops.clone()))
            .collect();
        // In live editing the history holds what the author saw, and the log what was agreed.
        let own = match self.logged(parts.iter().map(|(seq, _)| *seq)) {
            Some(own) => own,
            None if self.live.is_none() => parts,
            None => return Ok(false),
        };
        self.end_undo_group();
        // More than one entry of the stack only for a group the server agreed to in part.
        while self.undo_step(scope) == step {
            let history = self.undo.of(scope);
            history.part_off(step);
            history.pop(true);
        }
        let (applied, kept) = self.take_out_of_state(&own);
        self.changed.extend(kept);
        self.changed.extend(changes_of(&applied));
        if !applied.is_empty() {
            let kind = if scope == UndoScope::Agent { OriginKind::Agent } else { OriginKind::Person };
            let origin = Origin::new(kind, "kdm").with_label("undo");
            let cancels: Vec<u64> = own.iter().map(|(seq, _)| *seq).collect();
            if self.live.is_some() {
                self.log.named = self.log.named.into_iter().chain(cancels.iter().copied()).min();
            }
            self.commit(&origin, Ops::plain(applied), self.schema.schema_version, cancels);
            if let Some(entry) = self.log.entries.back_mut() {
                entry.taken_back = true;
            }
        }
        Ok(true)
    }

    /// The changes `seqs` with their operations as the log has them; `None` when it holds not all.
    fn logged(&self, seqs: impl Iterator<Item = u64>) -> Option<Vec<(u64, Ops)>> {
        seqs.map(|seq| self.log.get(seq).map(|entry| (seq, entry.ops.clone()))).collect()
    }

    /// Takes the changes `own` (in the log's order, with their operations) out of the state: their
    /// inverses, last first, carried over the changes made since and fitted to the state as an
    /// undo's are ([`KdmState::undo_or_redo`]), but only where what they wrote still stands. An object
    /// deleted since is not listed again. While others edit, no bookkeeping time goes back (L5), and
    /// what others put under a node the changes made stays as a root (L6). Answers the operations
    /// applied, for the caller to log, and what kept a later value. A comment thread somebody else
    /// wrote in since stays, with what they wrote (M23).
    fn take_out_of_state(&mut self, own: &[(u64, Ops)]) -> (Vec<Op>, Changes) {
        use crate::store::transform::{Tie, through_with};
        let schema = Arc::clone(&self.schema);
        let tie = if self.live.is_some() { Tie::Live } else { Tie::Undo };
        let mut applied: Vec<Op> = Vec::new();
        let mut kept = Changes::default();
        let mut cancelled: Vec<u64> = Vec::new();
        for (seq, ops) in own.iter().rev() {
            let backward = ops.backward_naming_marks();
            let later = self.carried_over(*seq, &backward, &cancelled);
            let (carried, _) = through_with(backward, &later, tie);
            let mut deleted: Option<HashSet<ObjectId>> = None;
            let replied = self.store.threads_others_wrote_in(&carried);
            for op in carried {
                if op.deletes_one_of(&replied) {
                    continue;
                }
                if self.live.is_some() && self.promote_live_children(&op, &mut applied).is_err() {
                    continue;
                }
                // An operation with nothing left to act on (its object gone) is skipped.
                let Some(fitted) = self.store.fit(op) else { continue };
                // A list may name an object that never was (rule M4a), and does again.
                if let Op::ListInsert { item, .. } = &fitted
                    && !self.store.contains(item)
                    && deleted.get_or_insert_with(|| self.deleted_since(*seq)).contains(item)
                {
                    continue;
                }
                if self.live.is_some() && crate::stamp::goes_back(&self.store, &schema, &fitted) {
                    continue;
                }
                for op in self.where_it_stands(fitted, &mut kept).0 {
                    applied.extend(self.store.apply(op, &schema).ok());
                }
            }
            cancelled.push(*seq);
        }
        (applied, kept)
    }

    /// The objects deleted after the change `seq`, and not given back since. An object made after it
    /// and taken back is not one of them: that leaves the object as it was before the making, deleted
    /// or never made.
    fn deleted_since(&self, seq: u64) -> HashSet<ObjectId> {
        let mut deleted: HashSet<ObjectId> = HashSet::new();
        // For each making that nothing took back so far, whether the object was deleted before it.
        let mut makings: HashMap<ObjectId, Vec<bool>> = HashMap::new();
        for op in self.log.after(seq).flat_map(|entry| entry.ops.forward()) {
            match op {
                Op::Create { id, undo, .. } => {
                    let was = deleted.remove(&id);
                    if !undo {
                        makings.entry(id).or_default().push(was);
                    }
                }
                Op::Delete { id, undo, .. } => {
                    // A making taken back that is not among these is from before `seq`.
                    if !undo || makings.get_mut(&id).and_then(Vec::pop).unwrap_or(true) {
                        deleted.insert(id);
                    }
                }
                _ => {}
            }
        }
        deleted
    }

    /// What an operation taking a change back writes when it keeps what was written since: all of
    /// it where the change's own value still stands, a mark on the characters that still hold it.
    /// `op` is one of [`Ops::backward_naming_marks`], fitted. What it leaves is noted in `kept`;
    /// answers whether that is nothing.
    fn where_it_stands(&self, op: Op, kept: &mut Changes) -> (Vec<Op>, bool) {
        let pieces = match &op {
            Op::TextMark { id, field, start, end, key, was, .. } => match self.store.field(id, field) {
                Some(Field::Text(text)) => Some(text.holding(*start, *end, key, was)).filter(|pieces| *pieces != [(*start, *end)]),
                _ => None,
            },
            _ if self.holds_what_it_replaces(&op) => None,
            _ => Some(Vec::new()),
        };
        let Some(pieces) = pieces else { return (vec![op], true) };
        self.note_kept(&op, kept);
        let marks = match op {
            Op::TextMark { id, field, key, value, .. } => pieces
                .into_iter()
                .map(|(start, end)| Op::TextMark {
                    id: id.clone(),
                    field: field.clone(),
                    start,
                    end,
                    key: key.clone(),
                    value: value.clone(),
                    was: Vec::new(),
                })
                .collect(),
            _ => Vec::new(),
        };
        (marks, false)
    }

    /// Notes in `kept` what `op` is not to write over, with the value it keeps, which is what the
    /// KDM state holds.
    fn note_kept(&self, op: &Op, kept: &mut Changes) {
        match op {
            Op::MapSet { id, field, key, .. } => {
                let now = match self.store.field(id, field) {
                    Some(Field::Map(entries)) => entries.get_text(key).map(Scalar::to_value),
                    _ => None,
                };
                kept.insert_map_write(id, field, key, now);
            }
            other => {
                if let Some(id) = other.object() {
                    kept.insert_object(id.clone());
                }
            }
        }
    }

    /// Takes back the top step of `scope`'s undo (or redo) stack as one new change: its parts'
    /// inverses, last first, carried over the changes made since ([`through`]), each fitted to
    /// the state ([`Store::fit`]); a register, a map key or a character's mark someone else wrote
    /// since keeps that value ([`KdmState::where_it_stands`]). A step that changes nothing that way
    /// (its objects gone, its marks all set over, or its own changes cancelling out) is passed over, and the one below it is
    /// taken back in the same call; what the passed steps replayed joins that change. Answers the
    /// steps passed over and the one taken back.
    fn undo_or_redo(&mut self, scope: UndoScope, undo: bool) -> Result<UndoOutcome> {
        self.end_undo_group();
        let schema = Arc::clone(&self.schema);
        let mut applied: Vec<Op> = Vec::new();
        let mut touches: Vec<UndoTouch> = Vec::new();
        let mut taken: Option<Ops> = None;
        let mut kept_changes = Changes::default();
        let mut steps = 0;
        let mut done = false;
        // The changes taken back so far in this call: the parts of the steps passed over and the
        // step's own later parts.
        let mut cancelled: Vec<u64> = Vec::new();
        let mut outcome = UndoOutcome::default();
        while let Some(step) = self.undo.of(scope).pop(undo) {
            steps += 1;
            let before = self.digest(&step.touches);
            let mut kept = false;
            let mut exact = self.live.is_none() && step.parts.len() == 1;
            let start = applied.len();
            for part in step.parts.iter().rev() {
                let backward = part.ops.backward_naming_marks();
                let later = self.carried_over(part.seq, &backward, &cancelled);
                let (ops, moved) = if self.live.is_some() {
                    crate::store::transform::through_with(backward, &later, crate::store::transform::Tie::Live)
                } else {
                    through(backward, &later)
                };
                exact &= !moved;
                let replied = self.store.threads_others_wrote_in(&ops);
                for op in ops {
                    // A thread somebody else wrote in since stays, with what they wrote (M23).
                    if op.deletes_one_of(&replied) {
                        exact = false;
                        continue;
                    }
                    // An operation with nothing left to act on (its object gone) is skipped.
                    let Some(fitted) = self.store.fit(op.clone()) else {
                        exact = false;
                        continue;
                    };
                    // While others edit, an undo is one more change of the document: a time the
                    // kit stamped stays (`KitModel` M4d, data model L5).
                    if self.live.is_some() && crate::stamp::goes_back(&self.store, &schema, &fitted) {
                        continue;
                    }
                    exact &= fitted == op;
                    // A mark counts by the characters it still writes; one set over on all of them does nothing.
                    let marks = matches!(fitted, Op::TextMark { .. });
                    let writes = if self.live.is_some() {
                        vec![fitted]
                    } else {
                        let (writes, whole) = self.where_it_stands(fitted, &mut kept_changes);
                        kept |= !whole && !marks;
                        exact &= whole;
                        writes
                    };
                    for op in writes {
                        match self.store.apply(op, &schema) {
                            Ok(done) => applied.push(done),
                            Err(_) => exact = false,
                        }
                    }
                }
                cancelled.push(part.seq);
            }
            merge_undo_touches(&mut touches, &step.touches);
            let changed = kept
                || self.digest(&step.touches) != before
                || applied.get(start..).is_some_and(|ops| ops.iter().any(|op| touches_outside(op, &step.touches)));
            if !changed {
                outcome.passed.push(step.touches.clone());
                if self.live.is_some() {
                    break;
                }
            }
            if changed {
                done = true;
                outcome.taken = Some(step.touches.clone());
                if steps == 1 && exact && !kept && step.parts.len() == 1 {
                    taken = step.parts.first().map(|part| part.ops.inverse());
                }
                break;
            }
        }
        if !done {
            self.store.revert(&applied, &schema);
            return Ok(outcome);
        }
        self.changed.extend(kept_changes);
        self.changed.extend(changes_of(&applied));
        let ops = match taken {
            Some(ops) => ops,
            None => Ops::plain(applied),
        };
        // One that only kept what others wrote wrote nothing: there is nothing to do again.
        if !ops.is_empty() {
            let step = self.undo.next_number();
            let origin = Origin::new(if scope == UndoScope::Agent { OriginKind::Agent } else { OriginKind::Person }, "kdm").with_label(if undo {
                "undo"
            } else {
                "redo"
            });
            let seq = self.commit(&origin, ops.clone(), self.schema.schema_version, cancelled);
            let limit = self.undo.limit;
            self.undo.of(scope).push_replayed(undo, Step { parts: vec![Part { seq, ops, step }], touches }, limit);
        }
        Ok(outcome)
    }

    /// The changes logged after `seq` that an undo of a change logged at `seq` (whose inverse is
    /// `backward`) is carried over ([`through`]): their operations on the texts, lists and trees
    /// `backward` edits, without each undo or redo and the changes it took back, and without the
    /// changes `cancelled` (taken back already by this undo). A change and the undo that took it
    /// back compose to nothing: carrying an older step's inverse over the deletion and the
    /// re-insertion would lose the positions inside the re-inserted text or items, so the pair
    /// is taken out ([`exclude`]) and the changes between them become what they do without it.
    /// The most recent step of a scope with nothing but cancelled pairs after it is so undone
    /// exactly, by its own inverse.
    fn carried_over(&self, seq: u64, backward: &[Op], cancelled: &[u64]) -> Vec<Op> {
        let fields = sequences_of(backward);
        if fields.is_empty() {
            return Vec::new();
        }
        // The changes since `seq` by their own `seq`, each as its operations on `fields`.
        let mut segments: Vec<(u64, Vec<Op>)> = Vec::new();
        for entry in self.log.after(seq) {
            let pairs = !entry.cancels.is_empty() && entry.cancels.iter().all(|cancel| segments.iter().any(|(at, _)| at == cancel));
            if pairs {
                Self::take_out(&mut segments, &entry.cancels);
            } else {
                // A change, or an undo of changes not all among these: carried over as it is.
                segments.push((entry.seq, entry.ops.forward_in(&fields)));
            }
        }
        Self::take_out(&mut segments, cancelled);
        segments.into_iter().flat_map(|(_, ops)| ops).collect()
    }

    /// Takes the changes `cancels` (by `seq`, those among `segments`) out of `segments`, newest
    /// first, each with [`exclude`]: the segments after it become what they do without it.
    fn take_out(segments: &mut Vec<(u64, Vec<Op>)>, cancels: &[u64]) {
        let mut cancels: Vec<u64> = cancels.to_vec();
        cancels.sort_unstable();
        for seq in cancels.into_iter().rev() {
            let Some(at) = segments.iter().position(|(held, _)| *held == seq) else { continue };
            let (_, undone) = segments.remove(at);
            if undone.is_empty() {
                continue;
            }
            let (_, later) = segments.split_at_mut(at);
            let mut ops: Vec<Vec<Op>> = later.iter_mut().map(|(_, ops)| mem::take(ops)).collect();
            exclude(&mut ops, &undone);
            for ((_, held), moved) in later.iter_mut().zip(ops) {
                *held = moved;
            }
        }
    }

    /// Whether a register or map key an undo is about to write back still holds the value the
    /// step wrote (M12, M12a): else someone wrote it since, and it keeps their value.
    fn holds_what_it_replaces(&self, op: &Op) -> bool {
        match op {
            Op::Set { id, field, was, .. } => match self.store.field(id, field) {
                None => was.is_null(),
                Some(Field::Value(value)) => value.is(was),
                Some(_) => false,
            },
            Op::MapSet { id, field, key, was, .. } => {
                let now = match self.store.field(id, field) {
                    Some(Field::Map(entries)) => entries.get_text(key),
                    _ => None,
                };
                match (now, was) {
                    (None, None) => true,
                    (Some(now), Some(was)) => now.is(was),
                    _ => false,
                }
            }
            _ => true,
        }
    }

    /// A digest of what `touches` holds now: whether each object exists, and its fields named
    /// there (all of them for `fields: None`), read as [`KdmState::state_json`] reads them.
    fn digest(&self, touches: &[UndoTouch]) -> Vec<u8> {
        let mut digest = Sha256::new();
        for touch in touches {
            let id = ObjectId::from_string(touch.id.clone());
            let state = match (&touch.fields, read::object_type(&self.store, &id)) {
                (_, Err(_)) => None,
                (None, Ok(_)) => read::object_json(&self.store, &self.schema, &id).ok(),
                (Some(fields), Ok(ty)) => Some(Value::Array(
                    fields
                        .iter()
                        .map(|name| {
                            let field = self.schema.field(&ty, name).ok();
                            field.and_then(|field| read::field_json(&self.store, &self.schema, &id, name, field).ok()).unwrap_or(Value::Null)
                        })
                        .collect(),
                )),
            };
            digest.update(touch.id.as_bytes());
            digest.update(serde_json::to_vec(&state).unwrap_or_default());
            digest.update([0]);
        }
        digest.finalize().to_vec()
    }

    /// Whether [`KdmState::undo`] has a transaction of the person to undo.
    pub fn can_undo(&self) -> bool {
        self.can_undo_in(UndoScope::Person)
    }

    /// Whether [`KdmState::redo`] has an undone transaction of the person to redo.
    pub fn can_redo(&self) -> bool {
        self.can_redo_in(UndoScope::Person)
    }

    /// Whether [`KdmState::undo_in`] has a transaction of `scope` to undo.
    pub fn can_undo_in(&self, scope: UndoScope) -> bool {
        !self.undo.get(scope).undo.is_empty()
    }

    /// How many undo steps `scope` holds: one per transaction of the scope, or per undo group
    /// ([`KdmState::begin_undo_group`]) however many transactions joined it. A kit that keeps an
    /// undo label of its own per step keeps as many labels as this answers (a `model/batch` is one
    /// group: its commands and raw writes make one step, so one label), dropping or adding labels
    /// after each command, batch, merge, undo and redo.
    pub fn undo_depth(&self, scope: UndoScope) -> usize {
        self.undo.get(scope).undo.len()
    }

    /// Keeps `steps` undo steps in each scope (at least one) from now on, in place of 100; the
    /// oldest beyond go. For a kit whose own list is longer or shorter: set it when the document
    /// opens. A step goes earlier when the change log no longer reaches it.
    pub fn set_undo_limit(&mut self, steps: usize) {
        self.undo.limit = steps.max(1);
        for history in [&mut self.undo.person, &mut self.undo.agent] {
            history.keep_newest(self.undo.limit);
        }
    }

    /// How many redo steps `scope` holds, like [`KdmState::undo_depth`].
    pub fn redo_depth(&self, scope: UndoScope) -> usize {
        self.undo.get(scope).redo.len()
    }

    /// Whether an undo group is open ([`KdmState::begin_undo_group`], a `model/batch` while it runs):
    /// a transaction of a scope that already has a step in the group joins it instead of adding one.
    pub fn in_undo_group(&self) -> bool {
        self.grouping
    }

    /// Whether [`KdmState::redo_in`] has an undone transaction of `scope` to redo.
    pub fn can_redo_in(&self, scope: UndoScope) -> bool {
        !self.undo.get(scope).redo.is_empty()
    }

    /// The next undo step's original write footprint, including all transactions of a group.
    /// Reading it changes neither the document nor either history. Empty when no step exists.
    pub fn undo_touches_in(&self, scope: UndoScope) -> Vec<UndoTouch> {
        self.undo.get(scope).undo.last().map(|step| step.touches.clone()).unwrap_or_default()
    }

    /// The next redo step's original write footprint, with the same contract as `undo_touches_in`.
    pub fn redo_touches_in(&self, scope: UndoScope) -> Vec<UndoTouch> {
        self.undo.get(scope).redo.last().map(|step| step.touches.clone()).unwrap_or_default()
    }

    /// Starts an undo group: the transactions until [`KdmState::end_undo_group`] undo and redo as
    /// one step. Groups do not nest ([`KdmError::InvalidValue`]). An undo or a redo ends the open
    /// group first, so undo while grouping reverts the group as one step. It stays one undo step
    /// when imported changes arrive while it is open, also when they touch what the group changed
    /// (rule M12b). A group spans both undo scopes (M12a): the person's transactions in it are one
    /// person step, and an agent's are one agent step.
    ///
    /// While the group is open the change log drops nothing, so that
    /// [`KdmState::cancel_undo_group`] can always take the group back and give back what could be
    /// undone and redone before it. The log holds at most 10,000 changes or 64 MiB otherwise: an
    /// open group can take that much and everything it writes on top of it, until the first change
    /// after it ends. Nothing here limits how long a group stays open or what it writes; whoever
    /// opens one for a gesture does.
    pub fn begin_undo_group(&mut self) -> Result<()> {
        if self.grouping {
            return Err(KdmError::InvalidValue { ty: "$undo".into(), field: "group".into(), reason: "is already open".into() });
        }
        self.grouping = true;
        self.group_start = Some(self.seq);
        self.log.held = true;
        Ok(())
    }

    /// Ends the open undo group; does nothing when none is open.
    pub fn end_undo_group(&mut self) {
        self.grouping = false;
        self.group_start = None;
        // What the log holds beyond its limit goes with the next change, not here: an undo of the
        // group that has just ended still finds all of it.
        self.log.held = false;
        for history in [&mut self.undo.person, &mut self.undo.agent] {
            history.grouped = false;
            history.before = None;
        }
    }

    /// Takes the open undo group back and ends it, as if it had never been opened: for several
    /// transactions that are one edit, one of which was refused. The state, the version and the log
    /// are what they were, and so are both scopes' histories: nothing of the group can be redone,
    /// and what could be redone before it still can. An undo of the ended group would leave it on
    /// the redo stack, in place of what was there. Answers the objects whose state changed; they are
    /// reported by [`KdmState::take_changed`] as well.
    ///
    /// Refused, with nothing changed and the group still open, when no group is open
    /// ([`KdmError::InvalidValue`]), and when changes came in from elsewhere since it was opened or
    /// the server has agreed to a part of it since ([`KdmState::accept_live`]), which the others
    /// have by then ([`KdmError::HistoryMissing`]): end the group and undo it then, which keeps the
    /// others' changes and tells them.
    pub fn cancel_undo_group(&mut self) -> Result<BTreeSet<ObjectId>> {
        if !self.grouping {
            return Err(KdmError::InvalidValue { ty: "$undo".into(), field: "group".into(), reason: "is not open".into() });
        }
        let start =
            self.group_start.ok_or_else(|| KdmError::HistoryMissing("changes from elsewhere came in while the undo group was open".into()))?;
        if self.live.is_some_and(|live| start < live.agreed) {
            return Err(KdmError::HistoryMissing("the server has agreed to changes of the undo group".into()));
        }
        if !self.log.covers(start) {
            return Err(KdmError::HistoryMissing(BEFORE_LOG.into()));
        }
        let objects = self.take_back(start)?;
        for history in [&mut self.undo.person, &mut self.undo.agent] {
            history.restore();
        }
        self.end_undo_group();
        Ok(objects)
    }

    /// A draft of this document (standard 2.0 A12): a new writable KDM state of `actor` with the
    /// same state and version, no undo history and an empty log. Edits made on it stay there until
    /// [`KdmState::merge_changes`] takes them into this KDM state.
    pub fn fork(&self, actor: ActorId) -> Result<KdmState> {
        let mut draft = Self::attach(self.store.clone(), Arc::clone(&self.schema), actor, self.lineage, self.seq);
        draft.author_schema = self.author_schema;
        Ok(draft)
    }

    /// A draft of this document as it was at `version` (see [`KdmState::fork`]): the current state
    /// with the changes since `version` taken back. `version` must be one this KDM state has
    /// ([`KdmError::InvalidValue`] otherwise) and its log still holds ([`KdmError::HistoryMissing`]
    /// for an earlier one).
    pub fn fork_at(&self, version: &Version, actor: ActorId) -> Result<KdmState> {
        if !self.holds_version(version) {
            return Err(KdmError::InvalidValue {
                ty: "$draft".into(),
                field: "version".into(),
                reason: "names changes this KDM state does not have".into(),
            });
        }
        let Some((_, seq)) = version.0 else { return Err(KdmError::HistoryMissing(BEFORE_LOG.into())) };
        if seq == self.seq {
            return self.fork(actor);
        }
        if !self.log.covers(seq) {
            return Err(KdmError::HistoryMissing(BEFORE_LOG.into()));
        }
        let store = self.store_at(seq)?;
        let mut draft = Self::attach(store, Arc::clone(&self.schema), actor, self.lineage, seq);
        draft.author_schema = self.author_schema;
        Ok(draft)
    }

    /// The state at `seq`, which the log covers: the current state with the changes since taken
    /// back.
    fn store_at(&self, seq: u64) -> Result<Store> {
        let mut store = self.store.clone();
        let entries: Vec<&Entry> = self.log.after(seq).collect();
        for entry in entries.into_iter().rev() {
            for op in entry.ops.backward() {
                store.apply(op, &self.schema).map_err(applying_failed)?;
            }
        }
        Ok(store)
    }

    /// The objects `touched` (every object the logged changes after `seq` wrote, and the trees
    /// they placed nodes in: [`KdmState::touched_since`]) as they were at `seq`, in a store of
    /// their own: the changes since taken back there, without a copy of the document's index.
    fn subset_at(&self, seq: u64, touched: &BTreeSet<ObjectId>) -> Result<Store> {
        let mut store = self.store.subset(touched);
        let entries: Vec<&Entry> = self.log.after(seq).collect();
        for entry in entries.into_iter().rev() {
            for op in entry.ops.backward() {
                store.apply(op, &self.schema).map_err(applying_failed)?;
            }
        }
        Ok(store)
    }

    /// A copy of this document as a **new document** (data model, "A copy is a new document"): the
    /// same objects, ids and content under the new permanent `doc_id`, on a new line of changes,
    /// as a writable KDM state of `actor` with no history. Refuses ([`KdmError::InvalidValue`])
    /// `doc_id` equal to this document's.
    pub fn copy_as_new_document(&self, doc_id: DocId, actor: ActorId) -> Result<KdmState> {
        if doc_id == self.store.doc_id {
            return Err(KdmError::InvalidValue {
                ty: "$copy".into(),
                field: "docId".into(),
                reason: "is this document's; a copy needs a new one".into(),
            });
        }
        let mut store = self.store.clone();
        store.doc_id = doc_id;
        let mut copy = Self::attach(store, Arc::clone(&self.schema), actor, new_lineage(), 0);
        copy.author_schema = Some(self.schema.schema_version);
        Ok(copy)
    }

    /// The canonical state this KDM state would have after merging `changes` (a draft's) with
    /// [`KdmState::merge_changes`], without changing it: the "after" of a draft's comparison
    /// ([`crate::diff::diff_states`]). Refuses what the merge refuses.
    pub fn merged_state(&self, changes: &[u8]) -> Result<Value> {
        self.merged_state_repaired(changes, |_, _| Ok(()))
    }

    /// [`KdmState::merged_state`] with the kit's repair, as [`KdmState::merge_changes_repaired`]
    /// runs it: the state accepting the draft will give, the repair's writes included (a value
    /// the repair recomputes, an object it removes). The merge and the repair run on a copy of
    /// this KDM state (its objects shared until written), so nothing here changes.
    pub fn merged_state_repaired(&self, changes: &[u8], repair: impl FnOnce(&mut Tx<'_>, &BTreeSet<ObjectId>) -> Result<()>) -> Result<Value> {
        let mut merged = self.scratch()?;
        merged.merge_changes_repaired(changes, &Origin::system("merged-state"), repair)?;
        merged.state_json()
    }

    /// What merging `changes` (a draft's) would change in this KDM state now, without changing it:
    /// [`crate::diff::diff_states`] of the state now and [`KdmState::merged_state`], read only at
    /// the objects the merge writes instead of building both whole states (a draft's comparison,
    /// `compareChanges`). Refuses what the merge refuses.
    pub fn compare_changes(&self, changes: &[u8]) -> Result<crate::diff::StateDiff> {
        self.compare_changes_repaired(changes, |_, _| Ok(()))
    }

    /// [`KdmState::compare_changes`] with the kit's repair on the copy, as
    /// [`KdmState::merge_changes_repaired`] runs it, so the comparison is what accepting the draft
    /// will change: read at the objects the merge and the repair write. Its cost is the merge's
    /// and the repair's: a repair that reads only the objects it is given stays proportional to
    /// them; a repair that walks the whole document walks it for every comparison.
    pub fn compare_changes_repaired(
        &self,
        changes: &[u8],
        repair: impl FnOnce(&mut Tx<'_>, &BTreeSet<ObjectId>) -> Result<()>,
    ) -> Result<crate::diff::StateDiff> {
        let mut merged = self.scratch()?;
        let touched = merged.merge_changes_repaired(changes, &Origin::system("merged-state"), repair)?.objects;
        diff_of_objects(&self.store, &|id: &ObjectId| self.store.contains(id), &merged.store, &self.schema, &touched)
    }

    fn holds_version(&self, version: &Version) -> bool {
        self.version().includes(version) || self.live.is_some_and(|live| Version::at(live.lineage, live.agreed).includes(version))
    }

    /// A copy of this KDM state with its log, to merge a draft into for a comparison.
    fn scratch(&self) -> Result<KdmState> {
        let mut merged = self.fork(self.actor)?;
        merged.log = self.log.clone();
        merged.live = self.live;
        Ok(merged)
    }

    /// [`crate::diff::diff_states`] of the state at `since` (a version this KDM state reached and its
    /// log holds, else [`KdmError::HistoryMissing`]) and the state now, read only at the objects
    /// the changes since then wrote: what a merge and the kit's repair after it changed, for the
    /// summary a merge answers.
    pub fn diff_since(&self, since: &Version) -> Result<crate::diff::StateDiff> {
        if !self.holds_version(since) {
            return Err(KdmError::HistoryMissing(VERSION_NOT_HELD.into()));
        }
        let seq = since.0.map_or(0, |(_, seq)| seq);
        if !self.log.covers(seq) {
            return Err(KdmError::HistoryMissing(BEFORE_LOG.into()));
        }
        let touched = self.touched_since(seq);
        let before = self.subset_at(seq, &touched)?;
        let live = |id: &ObjectId| if touched.contains(id) { before.contains(id) } else { self.store.contains(id) };
        diff_of_objects(&before, &live, &self.store, &self.schema, &touched)
    }

    /// The objects the logged changes after `seq` wrote: each operation's object, and the owners
    /// of the trees a creation or deletion placed or took a node in.
    fn touched_since(&self, seq: u64) -> BTreeSet<ObjectId> {
        let mut touched: BTreeSet<ObjectId> = BTreeSet::new();
        for entry in self.log.after(seq) {
            for op in entry.ops.forward_placed() {
                if let Some(id) = op.object() {
                    touched.insert(id.clone());
                }
                if let Op::Delete { trees, .. } | Op::Create { trees, .. } = &op {
                    touched.extend(trees.iter().map(|place| place.owner.clone()));
                }
            }
        }
        touched
    }

    /// Whether this KDM state and `other` hold the same objects, field by field (and one document,
    /// kit and minimum schema version), compared in the store without building either state: when
    /// true, their [`KdmState::state_json`] are equal. (When false they may still be, when one
    /// holds list entries or tree nodes naming no object that the other's content left out.)
    pub fn same_state(&self, other: &KdmState) -> bool {
        self.store.same_objects(&other.store)
    }

    /// [`KdmState::same_state`], whatever the bookkeeping fields hold (`KitModel` M4d: the time of an
    /// object's last change is a stamp, not content): whether a file that holds `other` holds this
    /// document. An undo while others edit takes the content back and leaves the time (L5).
    pub fn same_content(&self, other: &KdmState) -> bool {
        self.store.same_content(&other.store, &self.schema)
    }

    /// The collisions that refuse merging `changes` (a draft's) into this KDM state now
    /// ([`KdmState::merge_changes`], data model 6.6, rules D2 to D8), each naming the object, the
    /// field and the map key, list item or tree node; empty when the merge would apply. Refuses
    /// (as the merge does) changes of another document or of another line, and changes the log
    /// cannot place.
    pub fn merge_conflicts(&self, changes: &[u8]) -> Result<Vec<MergeConflict>> {
        let (base, ops) = self.draft_ops(changes)?;
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self.merge_plan(base, ops)?.err().unwrap_or_default())
    }

    /// The version a draft's `changes` follow and their operations after it, checked to be of
    /// this document and line and not ahead of this KDM state, without what an undo in the draft
    /// took back ([`settled`]): the log, a later undo and the merge know only what the draft did.
    fn draft_ops(&self, changes: &[u8]) -> Result<(u64, Vec<Op>)> {
        let value = content::parse(changes, "KDM changes")?;
        let doc_id =
            DocId::parse(value.get("docId").and_then(Value::as_str).ok_or_else(|| KdmError::Encoding("not KDM changes: no `docId`".into()))?)?;
        if doc_id != self.store.doc_id {
            return Err(KdmError::WrongDocument { expected: self.store.doc_id.to_string(), found: doc_id.to_string() });
        }
        let lineage = value.get("lineage").and_then(Value::as_str).and_then(|text| Uuid::parse_str(text).ok());
        let Some(list) = value.get("changes").and_then(Value::as_array) else {
            return Err(KdmError::Stale("a draft's changes are changes, not a snapshot".into()));
        };
        let base = value
            .get("after")
            .and_then(|after| after.get("seq"))
            .and_then(Value::as_u64)
            .ok_or_else(|| KdmError::Encoding("not KDM changes: no `after`".into()))?;
        if !lineage.is_some_and(|line| {
            *line.as_bytes() == self.lineage || self.live.is_some_and(|live| live.lineage == *line.as_bytes() && base <= live.agreed)
        }) {
            return Err(KdmError::Stale(OTHER_LINE.into()));
        }
        if base > self.seq {
            return Err(KdmError::Stale(format!("the draft follows version {base}; this KDM state is at {}", self.seq)));
        }
        let drafted = list.iter().map(|change| Change::from_json(change, &self.schema)).collect::<Result<Vec<_>>>()?;
        Ok((base, settled(drafted.into_iter().filter(|change| change.seq > base).flat_map(|change| change.ops).collect())))
    }

    /// A draft's operations `ops` (made at `base`) as they apply to this KDM state now (data model
    /// 6.6, rules D1 to D8), or the collisions that refuse them.
    fn merge_plan(&self, base: u64, ops: Vec<Op>) -> Result<std::result::Result<Vec<Op>, Vec<MergeConflict>>> {
        let planned = self.compared_with_changes_since(base, ops)?;
        // Accepting a draft is a write like another: while others edit it takes no time back (L5).
        if self.live.is_none() {
            return Ok(planned);
        }
        Ok(planned.map(|ops| crate::merge::without_earlier_stamps(ops, &self.store, &self.schema)))
    }

    fn compared_with_changes_since(&self, base: u64, ops: Vec<Op>) -> Result<std::result::Result<Vec<Op>, Vec<MergeConflict>>> {
        if base == self.seq {
            return Ok(Ok(ops));
        }
        if !self.log.covers(base) {
            return Err(KdmError::Stale(BEFORE_LOG.into()));
        }
        let ours = settled(self.log.after(base).flat_map(|entry| entry.ops.forward_placed()).collect());
        let before = self.store_at(base)?;
        Ok(crate::merge::plan(ops, &ours, &before, &self.store, &self.schema))
    }

    /// Takes a draft's changes (made on a [`KdmState::fork`] of this KDM state) into this one as one
    /// transaction of its own, with `origin`: one undo step of the person (unless `origin` is
    /// `system` or `import`), even when an agent made the draft and `origin` is the agent's (M12a,
    /// KitAgent A14): the person approved it. Answers the objects that changed and the scope the
    /// step was recorded in ([`DraftMerge`]): a kit with an undo history of its own records the
    /// step there, not in the scope of `origin`'s kind.
    ///
    /// When this KDM state has not changed since the draft was forked, the draft's operations apply
    /// as they are. When it has, they merge by the rules of data model 6.6 (D2 to D8): by what
    /// each side changed in the end, a register or map key per value, a text strictly, lists and
    /// trees by item, the draft's list and tree positions carried over the document's changes.
    /// A collision refuses the merge ([`KdmError::Stale`], naming each one as
    /// [`KdmState::merge_conflicts`] answers it). Also refused: another document's changes
    /// ([`KdmError::WrongDocument`]), changes that do not follow a version of this KDM state
    /// ([`KdmError::Stale`]), changes that raise the minimum schema version beyond this KDM state's
    /// ([`KdmError::NewerSchema`]), and operations the schema refuses, checked as
    /// [`KdmState::import_changes`] checks them. A refused merge changes nothing.
    pub fn merge_changes(&mut self, changes: &[u8], origin: &Origin) -> Result<DraftMerge> {
        self.merge_changes_repaired(changes, origin, |_, _| Ok(()))
    }

    /// [`KdmState::merge_changes`] with the kit's repair of the merged state in the same change:
    /// `repair` runs in a transaction on the merged state with the objects the merge changed, and
    /// its writes join the merge's one change and one undo step (data model 6.6, D9), so one undo
    /// gives back the exact state before the merge and one redo the exact repaired state. A
    /// repair that fails refuses the merge, which then changes nothing. A merge that the repair
    /// takes back entirely changes nothing either ([`DraftMerge`]): no change, no undo step. Writes
    /// the kit computes from its view after the merge join its step with
    /// [`KdmState::transact_in_step`].
    pub fn merge_changes_repaired(
        &mut self,
        changes: &[u8],
        origin: &Origin,
        repair: impl FnOnce(&mut Tx<'_>, &BTreeSet<ObjectId>) -> Result<()>,
    ) -> Result<DraftMerge> {
        let (base, ops) = self.draft_ops(changes)?;
        if ops.is_empty() {
            return Ok(DraftMerge::default());
        }
        let ops = match self.merge_plan(base, ops)? {
            Ok(ops) => ops,
            Err(conflicts) => {
                let named: Vec<String> = conflicts.iter().map(ToString::to_string).collect();
                return Err(KdmError::Stale(format!("the draft collides with the document's changes since it was made: {}", named.join("; "))));
            }
        };
        if ops.is_empty() {
            return Ok(DraftMerge::default());
        }
        let schema = Arc::clone(&self.schema);
        let applied = self.store.apply_all_checked(ops, &schema)?;
        if self.store.schema_version > u64::from(schema.schema_version) {
            let found = self.store.schema_version;
            self.store.revert(&applied, &schema);
            return Err(KdmError::NewerSchema { found, reads: schema.schema_version });
        }
        if let Err(error) = read::check_projected_storage(&self.store, &schema) {
            self.store.revert(&applied, &schema);
            return Err(error);
        }
        let merged = changes_of(&applied).objects().clone();
        let repaired = {
            let mut tx = Tx::new(&self.store, &schema).live(self.live.is_some());
            repair(&mut tx, &merged).map(|()| tx.finish())
        };
        let mut applied = applied;
        match repaired {
            Ok(ops) if ops.iter().any(|op| matches!(op, Op::SchemaVersion { .. })) => {
                self.store.revert(&applied, &schema);
                return Err(raise_refused(origin));
            }
            Ok(ops) if !ops.is_empty() => match self.store.apply_all(ops, &schema) {
                Ok(more) => applied.extend(more),
                Err(error) => {
                    self.store.revert(&applied, &schema);
                    return Err(applying_failed(error));
                }
            },
            Ok(_) => {}
            Err(error) => {
                self.store.revert(&applied, &schema);
                return Err(error);
            }
        }
        // A merge whose repair takes back all it did (a draft that only parents a shape to one the
        // document deleted since, the repair clearing the parent) leaves the document as it was:
        // no change, no undo step, the version stays.
        if self.changes_nothing(&applied) {
            self.store.revert(&applied, &schema);
            return Ok(DraftMerge::default());
        }
        let changes = changes_of(&applied);
        let objects = changes.objects().clone();
        self.changed.extend(changes);
        let scope = UndoScope::of(origin.kind).map(|_| UndoScope::Person);
        let touches = objects.iter().map(|id| UndoTouch { id: id.to_string(), fields: None }).collect();
        let ops = Ops::plain(applied);
        let seq = self.commit(origin, ops.clone(), schema.schema_version, Vec::new());
        if let Some(scope) = scope {
            self.undo.record(scope, seq, ops, touches, self.grouping);
        }
        Ok(DraftMerge { objects, scope })
    }

    /// Whether `applied`, the operations applied to the store last (in order, not yet logged),
    /// leave every object they wrote as it was before them, read as [`KdmState::state_json`] reads
    /// it (whether it exists, and its fields): the state before is read by taking them back, and
    /// they are applied again, so the store is as after them either way. A raise of the minimum
    /// schema version always changes something. Costs what the objects written cost to read,
    /// twice, and the operations once more each way: for writes that may cancel out (a merge with
    /// its repair, a restore), not for every edit.
    fn changes_nothing(&mut self, applied: &[Op]) -> bool {
        if applied.is_empty() {
            return true;
        }
        if applied.iter().any(|op| matches!(op, Op::SchemaVersion { .. })) {
            return false;
        }
        let touches: Vec<UndoTouch> = changes_of(applied).objects().iter().map(|id| UndoTouch { id: id.to_string(), fields: None }).collect();
        let after = self.digest(&touches);
        let schema = Arc::clone(&self.schema);
        self.store.revert(applied, &schema);
        let unchanged = self.digest(&touches) == after;
        for op in applied {
            // Operations applied just now, taken back, always apply again.
            let _ = self.store.apply(op.clone(), &schema);
        }
        unchanged
    }

    /// [`KdmState::transact`], except that a transaction whose operations together leave the state
    /// as it was (a restore whose repair takes back everything it wrote) applies none of them: no
    /// change, no undo step, the version stays. Answers `f`'s result and whether the state
    /// changed. It reads the objects the transaction wrote before and after it, so it is for writes that may cancel out, not for every edit:
    /// a plain transaction whose operations cancel out is an undo step, which undo passes over
    /// (data model 6.5).
    pub fn transact_unless_unchanged<R>(&mut self, origin: &Origin, f: impl FnOnce(&mut Tx<'_>) -> Result<R>) -> Result<(R, bool)> {
        let schema = Arc::clone(&self.schema);
        let (value, ops) = {
            let mut tx = Tx::new(&self.store, &schema).live(self.live.is_some());
            let value = f(&mut tx)?;
            (value, tx.finish())
        };
        if ops.is_empty() {
            return Ok((value, false));
        }
        if ops.iter().any(|op| matches!(op, Op::SchemaVersion { .. })) && origin.kind != OriginKind::System {
            return Err(raise_refused(origin));
        }
        let applied = self.store.apply_all(ops, &schema).map_err(applying_failed)?;
        if self.changes_nothing(&applied) {
            self.store.revert(&applied, &schema);
            return Ok((value, false));
        }
        let touches = UndoScope::of(origin.kind).map(|_| touches_of(&applied));
        self.changed.extend(changes_of(&applied));
        let ops = Ops::plain(applied);
        let seq = self.commit(origin, ops.clone(), schema.schema_version, Vec::new());
        if let (Some(scope), Some(touches)) = (UndoScope::of(origin.kind), touches) {
            self.undo.record(scope, seq, ops, touches, self.grouping);
        }
        Ok((value, true))
    }

    /// Runs `f` as one transaction (one change of the KDM state, with `origin`) that joins the top
    /// undo step of `scope` instead of being a step of its own: for the writes a kit computes
    /// from its own view after a draft's merge or a restore (a field renamed by the engine's
    /// repair, a projection the reloaded view settles, text reflowed), which
    /// [`KdmState::merge_changes_repaired`]'s repair cannot compute because it sees only the
    /// transaction. Then one undo of the scope takes back the merge and these writes together, to
    /// the exact state before the merge, and one redo brings back both. Any origin joins, a
    /// `system` one too (it is still no step of its own).
    ///
    /// The step must hold the KDM state's newest change: call it right after the merge (or the
    /// write) that recorded the step in `scope` (`DraftMerge::scope`), before anything else is
    /// written or imported; else it is refused ([`KdmError::InvalidValue`] on `$undo.step`) and
    /// nothing changes. So it can never join an older step, nor one when the merge recorded none
    /// (it changed nothing, or its origin was `system` or `import`): then write with
    /// [`KdmState::transact`]. Several such transactions may follow one another, each joining.
    ///
    /// Answers `f`'s result and the scope the step is in: `Some(scope)`, or `None` when the step,
    /// with these writes, now changes nothing (the kit's repair took back all the merge did) and
    /// was dropped: [`KdmState::undo_depth`] is then what it was before the merge, and a kit that
    /// keeps an undo label per step keeps none for it. The changes stay in the log either way.
    pub fn transact_in_step<R>(
        &mut self,
        scope: UndoScope,
        origin: &Origin,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R>,
    ) -> Result<(R, Option<UndoScope>)> {
        let newest = self.seq;
        let joinable = self.log.get(newest).is_some()
            && self.undo.get(scope).undo.last().is_some_and(|step| step.parts.last().is_some_and(|part| part.seq == newest));
        if !joinable {
            return Err(KdmError::InvalidValue {
                ty: "$undo".into(),
                field: "step".into(),
                reason: format!("the KDM state's newest change is no step of the {} scope's to join", scope.as_str()),
            });
        }
        let schema = Arc::clone(&self.schema);
        let (value, ops) = {
            let mut tx = Tx::new(&self.store, &schema).live(self.live.is_some());
            let value = f(&mut tx)?;
            (value, tx.finish())
        };
        if ops.is_empty() {
            return Ok((value, Some(scope)));
        }
        if ops.iter().any(|op| matches!(op, Op::SchemaVersion { .. })) && origin.kind != OriginKind::System {
            return Err(raise_refused(origin));
        }
        let applied = self.store.apply_all(ops, &schema).map_err(applying_failed)?;
        let touches = touches_of(&applied);
        self.changed.extend(changes_of(&applied));
        let ops = Ops::plain(applied);
        let seq = self.commit(origin, ops.clone(), schema.schema_version, Vec::new());
        // The log dropping its oldest change may have dropped the step with it.
        let Some(step) = self.undo.of(scope).undo.last_mut().filter(|step| step.parts.last().is_some_and(|part| part.seq == newest)) else {
            return Ok((value, None));
        };
        let number = step.number();
        step.parts.push(Part { seq, ops, step: number });
        merge_undo_touches(&mut step.touches, &touches);
        if self.top_step_changes_nothing(scope) {
            let history = self.undo.of(scope);
            history.undo.pop();
            history.grouped = false;
            return Ok((value, None));
        }
        Ok((value, Some(scope)))
    }

    /// Whether the top undo step of `scope` changes nothing, when its changes are the newest of
    /// the log, in order, with nothing logged between or after them (so taking them back is
    /// exact): [`KdmState::changes_nothing`] of their operations. Else `false`.
    fn top_step_changes_nothing(&mut self, scope: UndoScope) -> bool {
        let Some(step) = self.undo.get(scope).undo.last() else { return false };
        let parts: Vec<u64> = step.parts.iter().map(|part| part.seq).collect();
        let tail: Vec<u64> = self.log.entries.iter().rev().take(parts.len()).map(|entry| entry.seq).collect();
        if !tail.iter().rev().eq(parts.iter()) {
            return false;
        }
        let ops: Vec<Op> = step.parts.iter().flat_map(|part| part.ops.forward()).collect();
        self.changes_nothing(&ops)
    }

    pub fn state_json(&self) -> Result<Value> {
        read::state_json(&self.store, &self.schema)
    }

    /// What changed since `since` (a version this KDM state reached and its log holds), as a
    /// write's receipt: a [`crate::diff::StateDiff`] without `texts`, its values cut to excerpts,
    /// objects named by their tool ids where the schema declares them (OM9). Only the objects the
    /// changes since then touched are read, now and as they were at `since` (taken back in a
    /// store of their own, [`KdmState::subset_at`]), and the tool ids only of the objects the
    /// answer names when that is exact ([`ToolIds::of_objects`]); the answer equals
    /// [`crate::diff::diff_states`] of the two whole states. A version this KDM state's log does not
    /// hold (another document's, one from before a reload, one older than the log) is
    /// [`KdmError::HistoryMissing`].
    pub fn changes_since(&self, since: &Version) -> Result<crate::diff::StateDiff> {
        if !self.holds_version(since) {
            return Err(KdmError::HistoryMissing(VERSION_NOT_HELD.into()));
        }
        let schema = &self.schema;
        if *since == self.version() {
            return Ok(crate::diff::diff_objects(&[], &Map::new(), &Map::new(), &|_| None, false));
        }
        let seq = since.0.map_or(0, |(_, seq)| seq);
        if !self.log.covers(seq) {
            return Err(KdmError::HistoryMissing(BEFORE_LOG.into()));
        }
        let touched = self.touched_since(seq);
        // The touched objects as they were, taken back in a store of their own; every other
        // object is as it is now.
        let before = self.subset_at(seq, &touched)?;
        let at_since = |id: &ObjectId| if touched.contains(id) { &before } else { &self.store };
        let live = |id: &ObjectId| at_since(id).contains(id);
        let mut old = Map::new();
        let mut new = Map::new();
        for id in &touched {
            if before.contains(id) {
                old.insert(id.to_string(), read::object_json_in(&before, schema, id, &live)?);
            }
            if self.store.contains(id) {
                new.insert(id.to_string(), read::object_json(&self.store, schema, id)?);
            }
        }
        let ids: Vec<String> = touched.iter().map(ToString::to_string).collect();
        let type_of_id = |id: &str| {
            let id = ObjectId::from_string(id);
            read::object_type(&self.store, &id).or_else(|_| read::object_type(&before, &id)).ok()
        };
        let diff = crate::diff::diff_objects(&ids, &old, &new, &type_of_id, false).without_bookkeeping(schema).with_leaf_edits(schema);
        if !schema.has_tool_ids() {
            return Ok(diff);
        }
        // Tool ids of the objects the change set names, read at them, before and now; the whole
        // document's only when one of them needs more of it ([`ToolIds::of_objects`]).
        let named = crate::tool_ids::named_ids(&diff.to_json(), &|id| live(id) || self.store.contains(id));
        let type_at = |store: &Store, id: &ObjectId| store.object(id).map(|object| object.ty().to_string());
        let register_at = |store: &Store, id: &ObjectId, field: &str| read::register(store, schema, id, field).unwrap_or(Value::Null);
        let was = ToolIds::of_objects(schema, &named, &|id| type_at(at_since(id), id), &|id, field| register_at(at_since(id), id, field));
        let now = ToolIds::of_objects(schema, &named, &|id| type_at(&self.store, id), &|id, field| register_at(&self.store, id, field));
        Ok(match (was, now) {
            (Some(was), Some(now)) => diff.with_tool_ids(schema, &was, &now),
            _ => diff.with_tool_ids(schema, &ToolIds::of_kdm_state(&self.fork_at(since, self.actor)?), &self.tool_ids()),
        })
    }

    /// SHA-256 of the canonical state, as lowercase hex.
    pub fn state_hash(&self) -> Result<String> {
        let digest = Sha256::digest(self.state_json()?.to_string().as_bytes());
        Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

/// The objects of `schema`'s root type in `store`.
fn roots_of(store: &Store, schema: &Schema) -> BTreeSet<ObjectId> {
    store.objects().filter(|(_, object)| **object.ty() == *schema.root).map(|(id, _)| id.clone()).collect()
}

/// [`crate::diff::diff_states`] of two states of one document, `before` and `after`, read only at
/// `touched` (the objects every change between them wrote), nodes naming no object left out as
/// `diff_states` leaves them. `before` may hold only `touched`; `before_live` says which objects
/// its state holds.
fn diff_of_objects(
    before: &Store,
    before_live: &dyn Fn(&ObjectId) -> bool,
    after: &Store,
    schema: &Schema,
    touched: &BTreeSet<ObjectId>,
) -> Result<crate::diff::StateDiff> {
    let read = |store: &Store, live: &dyn Fn(&ObjectId) -> bool| -> Result<Map<String, Value>> {
        let mut objects = Map::new();
        for id in touched {
            if store.contains(id) {
                let mut object = read::object_json_in(store, schema, id, live)?;
                crate::diff::with_live_nodes(&mut object, &|node: &str| live(&ObjectId::from_string(node)));
                objects.insert(id.to_string(), object);
            }
        }
        Ok(objects)
    };
    let (old, new) = (read(before, before_live)?, read(after, &|id: &ObjectId| after.contains(id))?);
    let mut ids: Vec<String> = touched.iter().map(ToString::to_string).collect();
    ids.sort();
    let type_of_id = |id: &str| {
        let id = ObjectId::from_string(id);
        read::object_type(after, &id).or_else(|_| read::object_type(before, &id)).ok()
    };
    Ok(crate::diff::diff_objects(&ids, &old, &new, &type_of_id, true).without_bookkeeping(schema))
}

/// The objects and fields applied operations wrote, one touch per object sorted by id (see
/// [`UndoTouch`]): a created or deleted object whole, a field written by name, and an item a list
/// or tree took or let go by its existence and placement.
fn touches_of(ops: &[Op]) -> Vec<UndoTouch> {
    let mut touches: BTreeMap<String, Option<BTreeSet<String>>> = BTreeMap::new();
    for op in ops {
        match op {
            Op::Create { id, .. } | Op::Delete { id, .. } => {
                touches.insert(id.to_string(), None);
            }
            Op::SchemaVersion { .. } => {}
            op => {
                if let (Some(id), Some(field)) = (op.object(), op.field())
                    && let Some(fields) = touches.entry(id.to_string()).or_insert_with(|| Some(BTreeSet::new()))
                {
                    fields.insert(field.to_string());
                }
                if let Some((_, _, item)) = op.placement() {
                    touches.entry(item.to_string()).or_insert_with(|| Some(BTreeSet::new()));
                }
            }
        }
    }
    touches.into_iter().map(|(id, fields)| UndoTouch { id, fields }).collect()
}

/// Whether an operation an undo applied changed an object `touches` does not hold.
fn touches_outside(op: &Op, touches: &[UndoTouch]) -> bool {
    op.object().is_some_and(|id| touches.binary_search_by(|touch| touch.id.as_str().cmp(id.as_str())).is_err())
}

/// The objects applied operations changed ([`Changes`]: with the keys written in map fields).
fn changes_of(ops: &[Op]) -> Changes {
    let mut changes = Changes::default();
    for op in ops {
        match op {
            Op::MapSet { id, field, key, value, .. } => changes.insert_map_write(id, field, key, value.clone()),
            op => {
                if let Some(id) = op.object() {
                    changes.insert_object(id.clone());
                }
                if let Op::Delete { trees, .. } | Op::Create { trees, .. } = op {
                    for place in trees {
                        changes.insert_object(place.owner.clone());
                    }
                }
            }
        }
    }
    changes
}

/// What [`KdmState::transact`] answers for a schema raise outside a `system` transaction.
fn raise_refused(origin: &Origin) -> KdmError {
    KdmError::InvalidValue {
        ty: "$meta".into(),
        field: "schemaVersion".into(),
        reason: format!("is raised only in a `system` transaction, not `{}`", origin.kind.as_str()),
    }
}

/// What an import answers for changes of another line.
const OTHER_LINE: &str = "the changes continue another line of changes (another KDM state's history)";

/// What an import answers for changes that went another way from the same version.
const DIVERGED: &str = "the changes went another way from this KDM state's version";

/// What a KDM state answers for a version its log no longer holds.
const BEFORE_LOG: &str = "the version is older than this KDM state's change log";

/// What [`KdmState::changes_since`] answers for a version its history does not hold.
const VERSION_NOT_HELD: &str = "the version is not in this KDM state's history (another document's, or the document was replaced since)";

/// A failure while applying operations that validation accepted.
fn applying_failed(error: KdmError) -> KdmError {
    KdmError::Engine(format!("applying a validated transaction failed: {error}"))
}

/// A KDM state's undo histories, one per undo scope (M12a). Each treats the other's transactions
/// as it treats imported changes: they are not its steps, and its undo keeps them.
#[derive(Clone)]
struct Histories {
    person: History,
    agent: History,
    /// How many steps were ever made: the number of the last one ([`KdmState::undo_step`]).
    made: u64,
    /// The undo steps each scope keeps ([`KdmState::set_undo_limit`]).
    limit: usize,
}

impl Default for Histories {
    fn default() -> Self {
        Self { person: History::default(), agent: History::default(), made: 0, limit: UNDO_LIMIT }
    }
}

/// The undo and redo steps of one scope, last on top.
#[derive(Clone, Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Whether the top undo step is the open undo group's (M12b): the group's next transaction of
    /// this scope joins it.
    grouped: bool,
    /// What the open undo group's step took off the stacks; `None` while it has no step here.
    before: Option<Before>,
}

/// What an open undo group's step took off its scope's stacks, for
/// [`KdmState::cancel_undo_group`].
#[derive(Clone)]
struct Before {
    /// The redo steps the group's step cleared.
    redo: Vec<Step>,
    /// The oldest undo step, dropped to make room.
    oldest: Option<Step>,
}

/// One undo (or redo) step: one change, or the changes of one undo group, with its original
/// write footprint.
#[derive(Clone)]
struct Step {
    parts: Vec<Part>,
    touches: Vec<UndoTouch>,
}

impl Step {
    /// The number it was made with ([`KdmState::undo_step`]): its last part's, since steps that
    /// became one in live editing keep each their own.
    fn number(&self) -> u64 {
        self.parts.last().map_or(0, |part| part.step)
    }

    /// The numbers of the steps that became this one, in their order.
    fn numbers(&self) -> Vec<u64> {
        let mut numbers: Vec<u64> = self.parts.iter().map(|part| part.step).collect();
        numbers.dedup();
        numbers
    }
}

/// One change of a step: its number in the log and its operations.
#[derive(Clone)]
struct Part {
    seq: u64,
    ops: Ops,
    /// The number of the step it was made in ([`KdmState::undo_step`]).
    step: u64,
}

/// The write footprint of `parts` together.
fn footprint(parts: &[Part]) -> Vec<UndoTouch> {
    let mut touches = Vec::new();
    for part in parts {
        merge_undo_touches(&mut touches, &touches_of(&part.ops.ops));
    }
    touches
}

impl Histories {
    /// Forgets every step of both scopes; the numbers go on, so none is given twice.
    fn clear(&mut self) {
        *self = Self { made: self.made, limit: self.limit, ..Self::default() };
    }

    /// The number of the step being made.
    fn next_number(&mut self) -> u64 {
        self.made += 1;
        self.made
    }

    fn get(&self, scope: UndoScope) -> &History {
        match scope {
            UndoScope::Person => &self.person,
            UndoScope::Agent => &self.agent,
        }
    }

    fn of(&mut self, scope: UndoScope) -> &mut History {
        match scope {
            UndoScope::Person => &mut self.person,
            UndoScope::Agent => &mut self.agent,
        }
    }

    /// Drops the undo and redo steps with a part older than `base`, the log's first change: an
    /// undo carries a part's inverse over every change logged after it ([`through`]), and the log
    /// no longer holds all of those, so the transform would be silently wrong.
    fn drop_before(&mut self, base: u64) {
        for history in [&mut self.person, &mut self.agent] {
            let held = |step: &Step| step.parts.iter().all(|part| part.seq >= base);
            let had = history.undo.len();
            history.undo.retain(held);
            history.redo.retain(held);
            if history.undo.len() < had && history.undo.is_empty() {
                history.grouped = false;
            }
            if let Some(before) = &mut history.before {
                before.redo.retain(held);
                before.oldest = before.oldest.take().filter(held);
            }
        }
    }

    /// Drops the undo and redo steps with a part newer than `seq`: changes taken back
    /// ([`KdmState::take_back_to`]).
    fn drop_after(&mut self, seq: u64) {
        for history in [&mut self.person, &mut self.agent] {
            let held = |step: &Step| step.parts.iter().all(|part| part.seq <= seq);
            history.undo.retain(held);
            history.redo.retain(held);
        }
    }

    /// Notes a new transaction of `scope` with its footprint: a new undo step, or the open group's
    /// step of the scope when `grouping`. Clears the scope's redo steps.
    fn record(&mut self, scope: UndoScope, seq: u64, ops: Ops, touches: Vec<UndoTouch>, grouping: bool) {
        let made = self.next_number();
        let limit = self.limit;
        let history = self.of(scope);
        let redo = mem::take(&mut history.redo);
        if grouping && history.before.is_none() {
            history.before = Some(Before { redo, oldest: None });
        }
        if grouping
            && history.grouped
            && let Some(step) = history.undo.last_mut()
        {
            let number = step.number();
            step.parts.push(Part { seq, ops, step: number });
            merge_undo_touches(&mut step.touches, &touches);
            return;
        }
        history.grouped = grouping;
        history.push(Step { parts: vec![Part { seq, ops, step: made }], touches }, limit);
    }
}

impl History {
    /// Pushes an undo step, dropping the oldest beyond `limit`.
    fn push(&mut self, step: Step, limit: usize) {
        self.undo.push(step);
        self.keep_newest(limit);
    }

    /// Drops the oldest undo steps beyond `limit`; the last of them comes back when the open undo
    /// group is cancelled ([`History::restore`]).
    fn keep_newest(&mut self, limit: usize) {
        let over = self.undo.len().saturating_sub(limit);
        let oldest = self.undo.drain(..over).next_back();
        if let Some(before) = &mut self.before {
            // A repair can take the group's step back. Cancelling it then frees no place.
            if !self.grouped && self.undo.len() == limit {
                before.oldest = None;
            } else if let Some(oldest) = oldest {
                before.oldest = Some(oldest);
            }
        }
    }

    /// Puts back what the open undo group's step took off the stacks, the step itself being gone.
    fn restore(&mut self) {
        let Some(before) = self.before.take() else { return };
        self.redo = before.redo;
        if let Some(oldest) = before.oldest {
            self.undo.insert(0, oldest);
        }
    }

    /// Makes the step `number` at the end of the top undo step one of its own again, when a batch
    /// the server agreed to made it one with those before it ([`History::group_submission`]).
    fn part_off(&mut self, number: u64) {
        let Some(step) = self.undo.last_mut() else { return };
        let Some(before) = step.parts.iter().rposition(|part| part.step != number) else { return };
        let own = step.parts.split_off(before + 1);
        step.touches = footprint(&step.parts);
        let touches = footprint(&own);
        self.undo.push(Step { parts: own, touches });
    }

    /// The top undo step (`undo`) or redo step.
    fn pop(&mut self, undo: bool) -> Option<Step> {
        if undo { self.undo.pop() } else { self.redo.pop() }
    }

    /// Pushes the step an undo (`undo`) or a redo made onto the other stack.
    fn push_replayed(&mut self, undo: bool, step: Step, limit: usize) {
        if undo {
            self.redo.push(step);
        } else {
            self.push(step, limit);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn kdm_state() -> KdmState {
        let schema = Arc::new(Schema::parse(include_str!("../tests/fixtures/test-schema.json")).unwrap());
        KdmState::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap()
    }

    /// A bulk create (a table's records) is one change in the log, whose undo step refers to it,
    /// and an exact undo shares its operations instead of copying them.
    #[test]
    fn an_exact_undo_and_redo_share_the_operations_of_the_change_they_take_back() {
        let mut kdm_state = kdm_state();
        let person = Origin::person("user:test");
        let sheet = kdm_state
            .transact(&person, |tx| {
                let sheet = tx.create("Sheet", serde_json::Map::new())?;
                for cell in 0..100 {
                    tx.map_set(&sheet, "cells", &format!("c{cell}"), json!(cell))?;
                }
                Ok(sheet)
            })
            .unwrap();
        kdm_state.transact(&person, |tx| tx.map_set(&sheet, "cells", "c1", json!("person"))).unwrap();
        assert!(kdm_state.undo().unwrap().is_done());
        let last = kdm_state.log.entries.back().unwrap();
        assert!(last.ops.inverted && last.size < 200);
        assert!(kdm_state.redo().unwrap().is_done());
        assert_eq!(kdm_state.map_get(&sheet, "cells", "c1").unwrap(), json!("person"));
        assert!(!kdm_state.log.entries.back().unwrap().ops.inverted);
    }

    /// A bulk create (a table's records) keeps no note of the cells it writes: its undo step
    /// refers to the one change the log holds. A later write is a step too, and an agent's later
    /// write survives the person's undo of it, as before.
    #[test]
    fn a_transaction_keeps_no_notes_of_the_objects_it_creates() {
        let mut kdm_state = kdm_state();
        let person = Origin::person("user:test");
        let sheet = kdm_state
            .transact(&person, |tx| {
                let sheet = tx.create("Sheet", serde_json::Map::new())?;
                for cell in 0..100 {
                    tx.map_set(&sheet, "cells", &format!("c{cell}"), json!(cell))?;
                }
                Ok(sheet)
            })
            .unwrap();
        let step = kdm_state.undo.person.undo.last().unwrap();
        let logged = kdm_state.log.entries.back().unwrap();
        assert_eq!(step.parts.len(), 1);
        assert!(Arc::ptr_eq(&step.parts.first().unwrap().ops.ops, &logged.ops.ops), "the step shares the logged change");
        kdm_state.transact(&person, |tx| tx.map_set(&sheet, "cells", "c1", json!("person"))).unwrap();
        assert_eq!(kdm_state.undo.person.undo.len(), 2);
        kdm_state.transact(&Origin::agent("agent:test"), |tx| tx.map_set(&sheet, "cells", "c1", json!("agent"))).unwrap();
        assert!(kdm_state.undo().unwrap().is_done());
        assert_eq!(kdm_state.map_get(&sheet, "cells", "c1").unwrap(), json!("agent"));
        assert!(kdm_state.undo().unwrap().is_done());
        assert!(!kdm_state.exists(&sheet));
    }

    /// Loading a table replays its stored changes as imports: an import is no undo step and
    /// keeps no notes. After a step of the KDM state's own, the person's undo keeps another
    /// KDM state's later write, as before.
    #[test]
    fn an_import_before_any_undo_step_keeps_no_notes() {
        let person = Origin::person("user:test");
        let mut theirs = kdm_state();
        let sheet = theirs.transact(&Origin::system("fixture"), |tx| tx.create("Sheet", serde_json::Map::new())).unwrap();
        let mut mine = KdmState::load(Arc::clone(&theirs.schema), &theirs.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
        theirs
            .transact(&person, |tx| {
                for cell in 0..100 {
                    tx.map_set(&sheet, "cells", &format!("c{cell}"), json!(cell))?;
                }
                Ok(())
            })
            .unwrap();
        mine.import_changes(&theirs.export_changes(&mine.version()).unwrap()).unwrap();
        assert!(!mine.can_undo() && !mine.can_redo());
        assert!(mine.undo.person.undo.is_empty() && mine.undo.agent.undo.is_empty());
        mine.transact(&person, |tx| tx.map_set(&sheet, "cells", "c1", json!("mine"))).unwrap();
        theirs.import_changes(&mine.export_changes(&theirs.version()).unwrap()).unwrap();
        theirs.transact(&person, |tx| tx.map_set(&sheet, "cells", "c1", json!("theirs"))).unwrap();
        mine.import_changes(&theirs.export_changes(&mine.version()).unwrap()).unwrap();
        assert!(mine.undo().unwrap().is_done());
        assert_eq!(mine.map_get(&sheet, "cells", "c1").unwrap(), json!("theirs"));
    }

    /// The log keeps the step a pending taking back names. Were it gone all the same, the step stays and
    /// what others wrote over it too, and the author's changes after it are where they belong.
    #[test]
    fn a_taking_back_without_its_step_in_the_log_applies_nothing() {
        let person = Origin::person("user:test");
        let mut line = kdm_state();
        let (page, shape) = line
            .transact(&person, |tx| {
                let page = tx.create("Page", json!({ "title": "before" }).as_object().unwrap().clone())?;
                let shape = tx.create("Shape", json!({ "kind": "rect", "x": 0, "y": 0 }).as_object().unwrap().clone())?;
                tx.text_insert(&shape, "label", 0, "abc")?;
                Ok((page, shape))
            })
            .unwrap();
        let editor = |id: u64| {
            let mut state = line.fork(ActorId::from_u64(id).unwrap()).unwrap();
            state.start_live(0).unwrap();
            state
        };
        let agree = |author: &mut KdmState, other: &mut KdmState, seq: u64| {
            let batch = author.export_live().unwrap();
            author.accept_live(seq, &batch).unwrap();
            other.receive_live(seq, &batch).unwrap();
        };
        for lost in [false, true] {
            let (mut mine, mut peer) = (editor(2), editor(3));
            mine.transact(&person, |tx| {
                tx.set(&page, "title", json!("mine"))?;
                tx.text_delete(&shape, "label", 0, 1)
            })
            .unwrap();
            agree(&mut mine, &mut peer, 1);
            assert!(mine.take_back_step(UndoScope::Person, mine.undo_step(UndoScope::Person)).unwrap());
            assert_eq!((mine.get(&page, "title").unwrap(), mine.text(&shape, "label").unwrap()), (json!("before"), "abc".to_owned()));
            assert_eq!(mine.log.named, mine.log.entries.front().map(|step| step.seq));
            mine.transact(&person, |tx| tx.text_delete(&shape, "label", 1, 1)).unwrap();
            if lost {
                mine.log.named = None;
                mine.log.base = mine.log.entries.pop_front().unwrap().seq;
            }
            peer.transact(&person, |tx| tx.set(&page, "title", json!("theirs"))).unwrap();
            agree(&mut peer, &mut mine, 2);
            assert_eq!(mine.get(&page, "title").unwrap(), json!("theirs"));
            assert_eq!(mine.text(&shape, "label").unwrap(), if lost { "c" } else { "ac" });
            agree(&mut mine, &mut peer, 3);
            assert_eq!(mine.snapshot().unwrap(), peer.snapshot().unwrap());
            assert_eq!(mine.log.named, None);
        }
    }

    /// The log keeps at most its number of changes: older versions answer a snapshot and
    /// `HistoryMissing`.
    #[test]
    fn the_log_drops_its_oldest_changes_beyond_its_limit() {
        let mut kdm_state = kdm_state();
        let start = kdm_state.version();
        let person = Origin::system("bulk");
        let sheet = kdm_state.transact(&person, |tx| tx.create("Sheet", serde_json::Map::new())).unwrap();
        let first = kdm_state.version();
        for n in 0..LOG_CHANGES + 5 {
            kdm_state.transact(&person, |tx| tx.map_set(&sheet, "cells", "n", json!(n))).unwrap();
        }
        assert_eq!(kdm_state.log.entries.len(), LOG_CHANGES);
        assert!(matches!(kdm_state.fork_at(&first, ActorId::random()), Err(KdmError::HistoryMissing(_))));
        assert!(matches!(kdm_state.changes_since(&start), Err(KdmError::HistoryMissing(_))));
        let bytes = kdm_state.export_changes(&first).unwrap();
        assert!(serde_json::from_slice::<Value>(&bytes).unwrap().get("objects").is_some(), "an old version gets a snapshot");
        let recent = Version::at(kdm_state.lineage, kdm_state.seq - 3);
        let bytes = kdm_state.export_changes(&recent).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap().get("changes").and_then(Value::as_array).map(Vec::len), Some(3));
        assert!(kdm_state.fork_at(&recent, ActorId::random()).is_ok());
    }
}
