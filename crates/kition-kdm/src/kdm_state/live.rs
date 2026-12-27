// Copied from kition-sdk crates/kition-kdm/src/kdm_state/live.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Ordered batches and the local suffix that follows the last agreed version.

use super::*;
use crate::stamp::{goes_back, later_writes, made_anew};
use crate::store::Object;
use crate::store::transform::live_pair;

#[derive(Clone, Copy)]
pub(super) struct Live {
    pub(super) lineage: [u8; 16],
    pub(super) agreed: u64,
    server_seq: u64,
    agreed_schema: Option<u32>,
}

/// What the pending makings and deletions of one object did on the agreed line so far, for a pending
/// undo of one ([`Op::Create`] and [`Op::Delete`] say which is an undo). An undo runs backwards, so
/// it takes back the last one.
#[derive(Default)]
struct Life {
    /// For each making that no undo took back yet, whether it made the object: where others had
    /// made it already, theirs stayed.
    made: Vec<bool>,
    /// What each deletion took.
    taken: Vec<Taken>,
}

/// An object a pending change deleted: as its author had it, and as the deletion took it from the
/// agreed document (none where the object is gone there).
struct Taken {
    was: Box<Object>,
    now: Option<Box<Object>>,
}

/// The object a pending undo gives back: the last of its deletions that took this object. None: it was
/// deleted before the agreed version, so it is as it was taken.
fn taken_as<'a>(lives: &'a BTreeMap<ObjectId, Life>, id: &ObjectId, object: &Object) -> Option<&'a Taken> {
    lives.get(id)?.taken.iter().rev().find(|taken| *taken.was == *object)
}

impl KdmState {
    /// Treats the current document as a save point at the given server sequence.
    pub fn start_live(&mut self, server_seq: u64) -> Result<()> {
        if let Some(live) = self.live {
            return if live.server_seq == server_seq {
                Ok(())
            } else {
                Err(KdmError::Stale("live editing already started at another sequence".into()))
            };
        }
        self.end_undo_group();
        self.undo.clear();
        self.live = Some(Live { lineage: self.lineage, agreed: self.seq, server_seq, agreed_schema: self.author_schema });
        self.log.retain_from = Some(self.seq);
        Ok(())
    }

    fn live_cursor(&self) -> Result<Live> {
        self.live.ok_or_else(|| KdmError::Stale("live editing has not started".into()))
    }

    /// The unsent suffix, expressed on the agreed line. An empty suffix is an empty change list.
    pub fn export_live(&self) -> Result<Vec<u8>> {
        let live = self.live_cursor()?;
        self.change_range(live.agreed, self.seq, live.lineage)
    }

    /// Checks both clocks before accepting any operations. The outer sequence numbers batches.
    /// The change list inside numbers transactions on the agreed document.
    fn live_batch(&self, seq: u64, bytes: &[u8]) -> Result<(Live, Value, u64)> {
        let live = self.live_cursor()?;
        if live.server_seq.checked_add(1) != Some(seq) {
            return Err(KdmError::Stale(format!("batch {seq} does not follow server sequence {}", live.server_seq)));
        }
        let (batch, end) = self.ordered_batch(bytes, live.lineage, live.agreed)?;
        if end == live.agreed {
            return Err(KdmError::Stale("expected a nonempty change list".into()));
        }
        Ok((live, batch, end))
    }

    pub(super) fn ordered_batch(&self, bytes: &[u8], lineage: [u8; 16], after: u64) -> Result<(Value, u64)> {
        let batch = content::parse(bytes, "live changes")?;
        if batch.get("kdm").and_then(Value::as_u64) != Some(u64::from(KDM_VERSION)) {
            return Err(KdmError::Schema("unsupported live change format".into()));
        }
        if batch.get("docId").and_then(Value::as_str) != Some(self.store.doc_id.to_string().as_str()) {
            return Err(KdmError::WrongDocument {
                expected: self.doc_id().to_string(),
                found: batch.get("docId").and_then(Value::as_str).unwrap_or_default().into(),
            });
        }
        if batch.get("lineage").and_then(Value::as_str) != Some(Uuid::from_bytes(lineage).to_string().as_str())
            || batch.pointer("/after/seq").and_then(Value::as_u64) != Some(after)
        {
            return Err(KdmError::Stale("batch does not follow the agreed version".into()));
        }
        let mut end = after;
        let changes = batch.get("changes").and_then(Value::as_array).ok_or_else(|| KdmError::Stale("expected an ordered change list".into()))?;
        for change in changes {
            end = end.checked_add(1).ok_or_else(|| KdmError::Stale("change number overflow".into()))?;
            if change.get("seq").and_then(Value::as_u64) != Some(end) {
                return Err(KdmError::Stale("live changes are out of order".into()));
            }
        }
        Ok((batch, end))
    }

    /// Marks exactly the submitted prefix as agreed. Later local edits stay pending.
    pub fn accept_live(&mut self, seq: u64, bytes: &[u8]) -> Result<()> {
        let (live, _, end) = self.live_batch(seq, bytes)?;
        if end > self.seq || self.change_range(live.agreed, end, live.lineage)? != bytes {
            return Err(KdmError::Stale("acknowledged bytes differ from the pending prefix".into()));
        }
        for history in [&mut self.undo.person, &mut self.undo.agent] {
            history.group_submission(live.agreed, end);
            // Parting the open group made one step more of it.
            history.keep_newest(self.undo.limit);
        }
        self.log.keep_named_after(end);
        self.set_agreed(live, seq, end);
        Ok(())
    }

    fn set_agreed(&mut self, live: Live, server_seq: u64, agreed: u64) {
        let agreed_schema = self.log.after(live.agreed).take_while(|e| e.seq <= agreed).map(|e| e.schema_version).max().max(live.agreed_schema);
        self.live = Some(Live { agreed, server_seq, agreed_schema, ..live });
        if agreed == self.seq {
            self.lineage = live.lineage;
        }
        self.log.retain_from = Some(agreed);
        if self.group_start.is_some_and(|start| start < agreed) {
            // The open group can no longer be taken back whole, so nothing is kept for that.
            self.log.held = false;
        }
        self.log.trim();
        self.undo.drop_before(self.log.base);
    }

    /// Applies the next agreed batch underneath local edits. A refused batch changes nothing.
    pub fn receive_live(&mut self, seq: u64, bytes: &[u8]) -> Result<BTreeSet<ObjectId>> {
        self.receive_live_repaired(seq, bytes, |_, _| Ok(()))
    }

    /// Runs the kit's repair on each rebased local transaction. The submitted operations include
    /// that repair. Receiving an agreed transaction alone never runs a second repair.
    pub fn receive_live_repaired(
        &mut self,
        seq: u64,
        bytes: &[u8],
        mut repair: impl FnMut(&mut Tx<'_>, &BTreeSet<ObjectId>) -> Result<()>,
    ) -> Result<BTreeSet<ObjectId>> {
        let (live, batch, end) = self.live_batch(seq, bytes)?;
        if live.agreed == self.seq {
            // Followers take the ordinary incremental import path. Keep the old log during
            // validation so an error at the end of a large batch can roll back in full.
            let retained = self.log.retain_from.replace(self.log.base);
            let changed = self.import_change_list(&batch);
            self.log.retain_from = retained;
            let changed = changed?;
            self.set_agreed(live, seq, end);
            return Ok(changed);
        }
        // The store shares its objects. Install the new log, view and histories together only
        // after import, fitting, validation and repair have all succeeded.
        let mut next = self.scratch()?;
        next.changed = self.changed.clone();
        let pending: Vec<_> = self.log.after(live.agreed).collect();
        for entry in &pending {
            next.changed.extend(Changes::from(changes_of(&entry.ops.ops).into_objects()));
        }
        next.rewind(live.agreed)?;
        next.lineage = live.lineage;
        next.author_schema = live.agreed_schema;
        next.import_change_list(&batch)?;
        let mut remote: Vec<_> = next.log.after(live.agreed).flat_map(|e| e.ops.forward_placed()).collect();
        next.set_agreed(live, seq, end);
        // A pending step may already have crossed an agreed write. Its property values before
        // the edit live in the author's history, while the log holds the values for rewind.
        let personal: BTreeMap<_, _> = [&self.undo.person, &self.undo.agent]
            .into_iter()
            .flat_map(|history| history.undo.iter().chain(&history.redo))
            .flat_map(|step| &step.parts)
            .filter(|part| part.seq > live.agreed)
            .map(|part| (part.seq, &part.ops))
            .collect();
        let mut rewritten: BTreeMap<u64, Rebased> = BTreeMap::new();
        let mut lives: BTreeMap<ObjectId, Life> = BTreeMap::new();
        // The ids under which the agreed document has an object of another type than the author made.
        let mut theirs: HashSet<ObjectId> = HashSet::new();
        // Only a making asks what a deletion took: a large deletion alone keeps no copies.
        let makes = pending.iter().any(|entry| entry.ops.makes_objects());
        // Which of the objects the pending changes make or delete their author had, at the point the
        // replay has come to; any other object is as in the author's document now.
        let mut had: HashMap<&ObjectId, bool> = HashMap::new();
        for step in pending.iter().flat_map(|entry| entry.ops.steps()) {
            match step {
                ObjectStep::Made(id) => had.entry(id).or_insert(false),
                ObjectStep::Deleted(id) => had.entry(id).or_insert(true),
                ObjectStep::Placed(_) => continue,
            };
        }
        // The first change of a pending step whose taking back follows it at once. The two leave the
        // author's document as it was, so what comes after them is carried over what others did as
        // that was `before` the step: what the step did too (the same deletion) is theirs alone now.
        let given_up_at_once = |entry: &Entry| {
            let first = entry.cancels.first().copied().filter(|first| entry.taken_back && *first > live.agreed)?;
            entry.cancels.iter().copied().eq(first..entry.seq).then_some(first)
        };
        let given_up: HashSet<u64> = pending.iter().filter_map(|entry| given_up_at_once(entry)).collect();
        let mut before: Vec<Op> = Vec::new();
        for entry in pending {
            // The items the author put in a list while there was no such object: one made later, or
            // none at all, which a list may name (rule M4a).
            let mut unmade = HashSet::new();
            for step in entry.ops.steps() {
                match step {
                    ObjectStep::Made(id) => {
                        had.insert(id, true);
                    }
                    ObjectStep::Deleted(id) => {
                        had.insert(id, false);
                    }
                    ObjectStep::Placed(item) => {
                        if !had.get(item).copied().unwrap_or_else(|| self.store.contains(item)) {
                            unmade.insert(item);
                        }
                    }
                }
            }
            let authored = personal.get(&entry.seq).copied();
            let local = authored.unwrap_or(&entry.ops).forward_placed();
            if given_up.contains(&entry.seq) {
                before.clone_from(&remote);
            }
            let (ops, shifted) = live_pair(local, remote);
            remote = shifted;
            // An object this undo would give back, and others deleted: what it put in a list goes too.
            for op in &ops {
                if let Op::Create { id, object, undo: true, .. } = op
                    && taken_as(&lives, id, object).is_some_and(|taken| taken.now.is_none())
                {
                    unmade.remove(id);
                }
            }
            let mut applied = Vec::new();
            let mut personal_writes = Vec::new();
            // A step given up is given up again here: what lies under it may have come only now,
            // and an agreed value over it stays.
            let ops = if entry.taken_back {
                // The makings it takes back are taken back for a later undo too.
                for op in &ops {
                    if let Op::Delete { id, undo: true, .. } = op
                        && let Some(life) = lives.get_mut(id)
                    {
                        life.made.pop();
                    }
                }
                // The log keeps the step ([`Log::named`]). Without it nobody can tell what others wrote
                // over it, so the step stays rather than their values go, and the positions after it
                // are carried over its return.
                match next.logged(entry.cancels.iter().filter_map(|seq| new_seq(*seq, live.agreed, &rewritten))) {
                    Some(own) => {
                        applied = next.take_out_of_state(&own).0;
                        if given_up_at_once(entry).is_some() {
                            remote = mem::take(&mut before);
                        }
                    }
                    None => remote.extend(inverse_with_places(ops.iter())),
                }
                Vec::new()
            } else {
                ops
            };
            // An undo of a comment that waits here leaves the thread others wrote in meanwhile (M23), and so does
            // the deletion of what was the thread's last comment, which takes it off the thread's list. A
            // deletion of the thread itself does not: the reply came too late.
            let mut replied = next.store.threads_others_wrote_in(&ops);
            replied.retain(|thread| {
                ops.iter().any(|op| match op {
                    Op::Delete { id, undo, .. } => *undo && id == thread,
                    Op::ListRemove { id, field, .. } => id == thread && &**field == "comments",
                    _ => false,
                })
            });
            let mut ops = VecDeque::from(ops);
            while let Some(op) = ops.pop_front() {
                if let Op::Create { id, object, .. } = &op
                    && next.store.object(id).is_some_and(|held| held.ty() != object.ty())
                {
                    theirs.insert(id.clone());
                }
                for op in replayed(op, &next.store, &next.schema, &mut lives, makes) {
                    if op.deletes_one_of(&replied) {
                        continue;
                    }
                    // Others deleted the object; one the author did not have yet is not missing.
                    let missing = matches!(&op, Op::ListInsert { item, .. } if !next.store.contains(item) && !unmade.contains(item));
                    if missing || is_on(&op, &theirs, &next.store, &next.schema) {
                        if matches!(op, Op::ListInsert { .. }) {
                            // What the author did after it was placed with the item there: it is carried
                            // over the item's leaving, in this change and in the ones that follow.
                            let (rest, gone) = live_pair(mem::take(&mut ops).into(), inverse_with_places(std::iter::once(&op)));
                            ops = rest.into();
                            remote.extend(gone);
                        }
                        continue;
                    }
                    next.promote_live_children(&op, &mut applied)?;
                    // A stamp a slower clock gave stays out where the agreed one is later (rule L5).
                    if let Some(op) = next.store.fit(op).filter(|op| !goes_back(&next.store, &next.schema, op)) {
                        let property = authored.is_some() && matches!(op, Op::Set { .. } | Op::MapSet { .. } | Op::TextMark { .. });
                        let personal_write = property.then(|| op.clone());
                        let logged = next.store.apply_checked(op, &next.schema)?;
                        if let Op::Delete { id, was: Some(now), undo: false, .. } = &logged
                            && let Some(taken) = lives.get_mut(id).and_then(|life| life.taken.last_mut())
                        {
                            taken.now = Some(now.clone());
                        }
                        if let Some(write) = personal_write
                            && write != logged
                        {
                            personal_writes.push((applied.len(), write));
                        }
                        applied.push(logged);
                    }
                }
            }
            if applied.is_empty() {
                continue;
            }
            let touched = changes_of(&applied).into_objects();
            let mut tx = Tx::new(&next.store, &next.schema).live(true);
            repair(&mut tx, &touched)?;
            let more = next.store.apply_all(tx.finish(), &next.schema)?;
            remote.extend(more.iter().cloned());
            applied.extend(more);
            next.changed.extend(changes_of(&applied));
            let mut ops = Ops::plain(applied);
            let cancels = entry.cancels.iter().filter_map(|s| new_seq(*s, live.agreed, &rewritten)).collect();
            let at = next.commit(&entry.origin, ops.clone(), entry.schema_version, cancels);
            if let Some(rebased) = next.log.entries.back_mut() {
                rebased.actor = entry.actor;
                rebased.taken_back = entry.taken_back;
            }
            for (index, write) in personal_writes {
                if let Some(slot) = Arc::make_mut(&mut ops.ops).get_mut(index) {
                    *slot = write;
                }
            }
            rewritten.insert(entry.seq, Rebased { seq: at, ops });
        }
        read::check_projected_storage(&next.store, &next.schema)?;
        next.undo = self.undo.clone();
        for history in [&mut next.undo.person, &mut next.undo.agent] {
            for stack in [&mut history.undo, &mut history.redo] {
                for step in stack.iter_mut() {
                    step.parts.retain_mut(|part| {
                        if part.seq <= live.agreed {
                            return true;
                        }
                        if let Some(new) = rewritten.get(&part.seq) {
                            // The step is still the one it was made as.
                            *part = Part { seq: new.seq, ops: new.ops.clone(), step: part.step };
                            merge_undo_touches(&mut step.touches, &touches_of(&new.ops.ops));
                            true
                        } else {
                            false
                        }
                    });
                }
            }
            let left = |step: &Step| !step.parts.is_empty();
            // The open group's step may go with them. What the group does next is a step of its own then,
            // and not a part of the one under it.
            history.grouped &= history.undo.last().is_some_and(left);
            history.undo.retain(left);
            history.redo.retain(left);
        }
        next.log.keep_named_after(end);
        next.log.trim();
        next.undo.drop_before(next.log.base);
        next.grouping = self.grouping;
        let objects = next.changed.objects().clone();
        *self = next;
        Ok(objects)
    }

    /// A concurrent placement can give a formerly empty node children. Keep those children
    /// as roots and record their moves before taking their parent out.
    pub(super) fn promote_live_children(&mut self, op: &Op, applied: &mut Vec<Op>) -> Result<()> {
        let (node, places) = match op {
            Op::Delete { id, .. } => (id, self.store.holders(id).to_vec()),
            Op::TreeDelete { id, field, node, .. } => (node, vec![(id.clone(), field.clone())]),
            _ => return Ok(()),
        };
        for (id, field) in places {
            let Some(Field::Tree(tree)) = self.store.field(&id, &field) else { continue };
            for child in tree.children(Some(node)).to_vec() {
                let moved = Op::TreeMove { id: id.clone(), field: field.clone(), node: child, parent: None, index: None, was: None };
                applied.push(self.store.apply(moved, &self.schema)?);
            }
        }
        Ok(())
    }
}

/// Whether `op` changes, places or refers to one of `theirs`: the author's object under that id was
/// another one, and is not there. Only a field that `schema` says holds ids refers to an object: any
/// other may hold the same text.
fn is_on(op: &Op, theirs: &HashSet<ObjectId>, store: &Store, schema: &Schema) -> bool {
    let refers = |id: &ObjectId, field: &str, value: &Value| {
        value.as_str().is_some_and(|named| theirs.contains(&ObjectId::from_string(named)))
            && store.object(id).is_some_and(|object| schema.field(object.ty(), field).is_ok_and(crate::schema::FieldDef::holds_ids))
    };
    !theirs.is_empty()
        && (op.object().is_some_and(|id| theirs.contains(id))
            || op.placement().is_some_and(|(_, _, item)| theirs.contains(item))
            || matches!(op, Op::Set { id, field, value, .. } | Op::MapSet { id, field, value: Some(value), .. } if refers(id, field, value)))
}

/// What a pending operation does on the agreed document, where it makes or deletes an object that
/// others may have made, deleted or written meanwhile. (Any other operation does what it did.)
///
/// - A making that finds the object there leaves it, with the later times of both (rule L5), and
///   the undo of that making leaves it too: the object is not its author's to take away.
/// - The undo of a deletion gives back the object the deletion took there, with what others wrote
///   to it before (rule L8); where it took none, nothing (rule L6).
/// - An object made anew under the id of one its author deleted is another object, and replaces it.
fn replayed(op: Op, store: &Store, schema: &Schema, lives: &mut BTreeMap<ObjectId, Life>, makes: bool) -> Vec<Op> {
    match op {
        Op::Create { id, object, trees, undo } => {
            let held = store.object(&id);
            if !undo {
                lives.entry(id.clone()).or_default().made.push(held.is_none());
            }
            if let Some(held) = held {
                return later_writes(&id, held, &object, schema);
            }
            if undo {
                match taken_as(lives, &id, &object) {
                    Some(Taken { now: Some(now), .. }) => vec![Op::Create { id, object: now.clone(), trees, undo }],
                    Some(Taken { now: None, .. }) => Vec::new(),
                    None => vec![Op::Create { id, object, trees, undo }],
                }
            } else {
                match lives.get(&id).and_then(|life| life.taken.last()) {
                    Some(Taken { was, now: Some(now) }) => {
                        vec![Op::Create { id, object: Box::new(made_anew(*object, was, now, schema)), trees, undo }]
                    }
                    _ => vec![Op::Create { id, object, trees, undo }],
                }
            }
        }
        Op::Delete { ref id, undo: true, .. } => {
            let made = lives.get_mut(id).and_then(|life| life.made.pop());
            if made == Some(false) { Vec::new() } else { vec![op] }
        }
        Op::Delete { ref id, was: Some(ref was), undo: false, .. } if makes => {
            lives.entry(id.clone()).or_default().taken.push(Taken { was: was.clone(), now: None });
            vec![op]
        }
        op => vec![op],
    }
}

/// A pending change carried over an agreed batch: its new number in the log and its operations there.
struct Rebased {
    seq: u64,
    ops: Ops,
}

fn new_seq(seq: u64, agreed: u64, rewritten: &BTreeMap<u64, Rebased>) -> Option<u64> {
    if seq <= agreed { Some(seq) } else { rewritten.get(&seq).map(|new| new.seq) }
}

impl History {
    fn group_submission(&mut self, after: u64, end: u64) {
        // Input can join an open typing group while the prefix is in flight. The accepted
        // boundary becomes an undo boundary, even in the middle of that group.
        for (i, step) in self.undo.iter_mut().enumerate() {
            let boundary = step.parts.partition_point(|p| p.seq <= end);
            if boundary > 0 && boundary < step.parts.len() {
                let later = step.parts.split_off(boundary);
                step.touches = footprint(&step.parts);
                let touches = footprint(&later);
                self.undo.insert(i + 1, Step { parts: later, touches });
                break;
            }
        }
        if self.undo.last().and_then(|step| step.parts.last()).is_some_and(|part| part.seq <= end) {
            self.grouped = false;
        }
        let within = |step: &Step| step.parts.iter().all(|p| p.seq > after && p.seq <= end);
        let Some(start) = self.undo.iter().position(within) else { return };
        let count = self.undo.iter().skip(start).take_while(|s| within(s)).count();
        let more: Vec<_> = self.undo.drain(start + 1..start + count).collect();
        if let Some(first) = self.undo.get_mut(start) {
            for step in more {
                first.parts.extend(step.parts);
                merge_undo_touches(&mut first.touches, &step.touches);
            }
        }
    }
}
