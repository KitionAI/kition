// Copied from kition-sdk crates/kition-kdm/src/kdm_state/touched.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Read-only, per-batch object attribution for a document's ordered history.
use super::*;
use crate::FieldDef;
use crate::store::op::Name;

impl KdmState {
    /// Sorted durable KDM ids per batch after this version. A placement includes its owner and
    /// the placed object. Each comparison reads only owners written by the batch on a private fork.
    pub fn touched_objects(&self, batches: &[Vec<u8>]) -> Result<Vec<BTreeSet<ObjectId>>> {
        if batches.is_empty() {
            return Ok(Vec::new());
        }
        let mut fork = self.fork(self.actor)?;
        // A plain fork starts with an empty log. Carry the predecessor's actor for the same
        // divergence check the ordinary importer makes on the original KDM state.
        fork.log = predecessor(self.log.get(self.seq), self.seq);
        let mut result = Vec::with_capacity(batches.len());
        for bytes in batches {
            let start = fork.seq;
            let (batch, _) = fork.ordered_batch(bytes, fork.lineage, start)?;
            // Retain even an oversized batch until the comparison has read its inverse.
            fork.log.retain_from = Some(start);
            let owners = fork.import_change_list(&batch)?;
            let before = fork.subset_at(start, &owners)?;
            let mut moved: BTreeMap<(&ObjectId, &Name), BTreeSet<&ObjectId>> = BTreeMap::new();
            let mut rewritten = BTreeSet::new();
            for op in fork.log.after(start).flat_map(|entry| entry.ops.ops.iter()) {
                if let Some((owner, field, item)) = op.placement() {
                    moved.entry((owner, field)).or_default().insert(item);
                }
                if let Op::Delete { id, trees, .. } | Op::Create { id, trees, .. } = op {
                    rewritten.insert(id);
                    for place in trees {
                        moved.entry((&place.owner, &place.field)).or_default().insert(id);
                    }
                }
            }
            let mut ids = BTreeSet::new();
            for id in &owners {
                let (old, new) = (before.object(id), fork.store.object(id));
                if old == new {
                    continue;
                }
                ids.insert(id.clone());
                let fields: BTreeSet<_> = [old, new].into_iter().flatten().flat_map(|o| o.fields().map(|(name, _)| name)).collect();
                for name in fields {
                    let (a, b) = (before.field(id, name), fork.store.field(id, name));
                    if a == b {
                        continue;
                    }
                    let placed = moved.get(&(id, name));
                    // In a list or tree only attribute an explicit placement. Inserting at the
                    // front shifts every sibling's index, but the batch placed only the new item.
                    let include = |item: &ObjectId| rewritten.contains(id) || placed.is_some_and(|items| items.contains(item));
                    let places = |object: Option<&crate::store::Object>, field, other| {
                        let owns = object.is_some_and(|o| fork.schema.field(o.ty(), name).is_ok_and(FieldDef::owning));
                        placements(field, other, owns, &include)
                    };
                    let (left, right) = (places(old, a, b), places(new, b, a));
                    ids.extend(left.symmetric_difference(&right).map(|(id, _)| id.clone()));
                }
            }
            ids.retain(|id| before.contains(id) || fork.exists(id));
            result.push(ids);
            // Only the predecessor is needed for the next batch's actor check.
            fork.log = predecessor(fork.log.get(fork.seq), fork.seq);
            fork.take_changes();
        }
        Ok(result)
    }
}

fn predecessor(last: Option<&Entry>, seq: u64) -> Log {
    let mut log = Log::starting_at(seq);
    if let Some(entry) = last {
        log.base = entry.seq - 1;
        log.push(entry.clone());
    }
    log
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Index(Option<ObjectId>, usize),
    Ref,
    Key(String, String),
}

fn placements(field: Option<&Field>, other: Option<&Field>, owning: bool, include: &impl Fn(&ObjectId) -> bool) -> BTreeSet<(ObjectId, Slot)> {
    let mut places = BTreeSet::new();
    if !owning {
        return places;
    }
    match field {
        Some(Field::List(items)) => {
            places.extend(items.iter().enumerate().filter(|(_, id)| include(id)).map(|(i, id)| (id.clone(), Slot::Index(None, i))));
        }
        Some(Field::Tree(tree)) => {
            for parent in std::iter::once(None).chain(tree.nodes().map(|(node, _)| Some(node))) {
                for (i, id) in tree.children(parent).iter().enumerate().filter(|(_, id)| include(id)) {
                    places.insert((id.clone(), Slot::Index(parent.cloned(), i)));
                }
            }
        }
        Some(Field::Value(value)) => {
            if let Some(child) = value.to_value().as_str() {
                places.insert((ObjectId::from_text(child), Slot::Ref));
            }
        }
        Some(Field::Map(entries)) => {
            for (key, value) in entries.iter() {
                if matches!(other, Some(Field::Map(unchanged)) if unchanged.get(key) == Some(value)) {
                    continue;
                }
                // Keep key and member separate, including a key that itself contains a dot.
                for (child, member) in FieldDef::map_held(&json!({"": value.to_value()}), |_| true) {
                    places.insert((ObjectId::from_string(child), Slot::Key(key.to_text(), member)));
                }
            }
        }
        _ => {}
    }
    places
}
