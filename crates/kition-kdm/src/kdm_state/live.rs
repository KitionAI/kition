// Copied from kition-sdk crates/kition-kdm/src/kdm_state/live.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Ordered batches and the local suffix that follows the last agreed version.

use super::*;
use crate::store::transform::live_pair;

#[derive(Clone, Copy)]
pub(super) struct Live {
    pub(super) lineage: [u8; 16],
    pub(super) agreed: u64,
    server_seq: u64,
    agreed_schema: Option<u32>,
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
        self.undo = Histories::default();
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
        }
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
        let mut rewritten = BTreeMap::new();
        for entry in pending {
            let authored = personal.get(&entry.seq).copied();
            let (ops, shifted) = live_pair(authored.unwrap_or(&entry.ops).forward_placed(), remote);
            remote = shifted;
            let mut applied = Vec::new();
            let mut personal_writes = Vec::new();
            for op in ops {
                next.promote_live_children(&op, &mut applied)?;
                if let Op::ListInsert { item, .. } = &op
                    && !next.store.contains(item)
                {
                    continue;
                }
                if let Some(op) = next.store.fit(op) {
                    let property = authored.is_some() && matches!(op, Op::Set { .. } | Op::MapSet { .. } | Op::TextMark { .. });
                    let personal_write = property.then(|| op.clone());
                    let logged = next.store.apply_checked(op, &next.schema)?;
                    if let Some(write) = personal_write
                        && write != logged
                    {
                        personal_writes.push((applied.len(), write));
                    }
                    applied.push(logged);
                }
            }
            if applied.is_empty() {
                continue;
            }
            let touched = changes_of(&applied).into_objects();
            let mut tx = Tx::new(&next.store, &next.schema);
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
            }
            for (index, write) in personal_writes {
                if let Some(slot) = Arc::make_mut(&mut ops.ops).get_mut(index) {
                    *slot = write;
                }
            }
            rewritten.insert(entry.seq, Part { seq: at, ops });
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
                            *part = new.clone();
                            merge_undo_touches(&mut step.touches, &touches_of(&new.ops.ops));
                            true
                        } else {
                            false
                        }
                    });
                }
                stack.retain(|s| !s.parts.is_empty());
            }
        }
        next.undo.drop_before(next.log.base);
        next.grouping = self.grouping;
        let objects = next.changed.objects().clone();
        *self = next;
        Ok(objects)
    }

    /// A concurrent placement can give a formerly empty node children. Keep those children
    /// as roots and record their moves before taking their parent out.
    fn promote_live_children(&mut self, op: &Op, applied: &mut Vec<Op>) -> Result<()> {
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

fn new_seq(seq: u64, agreed: u64, rewritten: &BTreeMap<u64, Part>) -> Option<u64> {
    if seq <= agreed { Some(seq) } else { rewritten.get(&seq).map(|part| part.seq) }
}

impl History {
    fn group_submission(&mut self, after: u64, end: u64) {
        // Input can join an open typing group while the prefix is in flight. The accepted
        // boundary becomes an undo boundary, even in the middle of that group.
        for (i, step) in self.undo.iter_mut().enumerate() {
            let boundary = step.parts.partition_point(|p| p.seq <= end);
            if boundary > 0 && boundary < step.parts.len() {
                let later = step.parts.split_off(boundary);
                let footprint = |parts: &[Part]| {
                    let mut touches = Vec::new();
                    for part in parts {
                        merge_undo_touches(&mut touches, &touches_of(&part.ops.ops));
                    }
                    touches
                };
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
