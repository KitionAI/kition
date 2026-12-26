// Copied from kition-sdk crates/kition-kdm/src/settled.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What a side's operations come to in the end where one takes another back (data model 6.6, rule
//! D2): a merge compares the draft and the document by that, so an undone deletion is no deletion,
//! and a draft that holds one can be handed in a second time.
//!
//! Which making or deletion of an object an operation takes back is not guessed from the objects:
//! the operation says so (`undo`, [`crate::store::op::inverse`]).

use std::collections::{HashMap, HashSet};

use crate::ObjectId;
use crate::store::op::{Op, TreePlace};
use crate::store::transform::sequences;

/// A making or a deletion of an object that nothing took back so far.
struct Open {
    at: usize,
    making: bool,
    /// For a making: the operations on the object since, and whether it is a node of a tree.
    writes: Vec<usize>,
    placed: bool,
}

/// `ops`, applied in order, without what they take back themselves; on the state they were made
/// on, both give the same state.
///
/// - An object deleted and given back stays. Where it was a node, the node alone is taken out and
///   put back, as the positions of the operations between count without it.
/// - An object made and taken back is not made, nor written between. (One that was a node is left
///   as it is, for the same reason.)
/// - An item taken out of a list, or a node taken out of a tree, and put back where it was stays
///   there, and one put in and taken out is not put in, where nothing else was done to that list
///   or tree between.
pub(crate) fn settled(ops: Vec<Op>) -> Vec<Op> {
    let undone = ops.iter().any(|op| matches!(op, Op::Create { undo: true, .. } | Op::Delete { undo: true, .. }));
    without_round_trips(if undone { without_undone(ops) } else { ops })
}

/// The first two rules of [`settled`].
fn without_undone(ops: Vec<Op>) -> Vec<Op> {
    // What stands in place of an operation: for one left out, nothing.
    let mut instead: HashMap<usize, Vec<Op>> = HashMap::new();
    let mut open: HashMap<&ObjectId, Vec<Open>> = HashMap::new();
    for (at, op) in ops.iter().enumerate() {
        match op {
            Op::Create { id, trees, undo: false, .. } => {
                open.entry(id).or_default().push(Open { at, making: true, writes: Vec::new(), placed: !trees.is_empty() });
            }
            Op::Delete { id, undo: false, .. } => {
                open.entry(id).or_default().push(Open { at, making: false, writes: Vec::new(), placed: false });
            }
            // An undo runs backwards, so it takes back the last one. Where several people's undos
            // mix, the object says that it is another one, and both stay.
            Op::Create { id, object, trees, undo: true } => {
                let Some(all) = open.get_mut(id) else { continue };
                let Some(from) = all.last().filter(|last| !last.making).map(|last| last.at) else { continue };
                if let Some(Op::Delete { was: Some(was), trees: places, .. }) = ops.get(from)
                    && was == object
                {
                    all.pop();
                    instead.insert(from, places.iter().map(|place| taken_out(id, place)).collect());
                    instead.insert(at, trees.iter().map(|place| put_in(id, place)).collect());
                }
            }
            Op::Delete { id, undo: true, .. } => {
                let Some(making) = open.get_mut(id).and_then(|all| all.pop_if(|last| last.making)) else { continue };
                if !making.placed {
                    instead.extend([making.at, at].into_iter().chain(making.writes).map(|at| (at, Vec::new())));
                }
            }
            op => {
                if let Op::TreeCreate { node, .. } = op
                    && let Some(last) = open.get_mut(node).and_then(|all| all.last_mut())
                {
                    last.placed = true;
                }
                if let Some(last) = op.object().and_then(|id| open.get_mut(id)).and_then(|all| all.last_mut())
                    && last.making
                {
                    last.writes.push(at);
                }
            }
        }
    }
    if instead.is_empty() {
        return ops;
    }
    let mut out = Vec::with_capacity(ops.len());
    for (at, op) in ops.into_iter().enumerate() {
        match instead.remove(&at) {
            Some(others) => out.extend(others),
            None => out.push(op),
        }
    }
    out
}

fn taken_out(node: &ObjectId, place: &TreePlace) -> Op {
    let was = Some((place.parent.clone(), place.index));
    Op::TreeDelete { id: place.owner.clone(), field: place.field.clone(), node: node.clone(), was }
}

fn put_in(node: &ObjectId, place: &TreePlace) -> Op {
    let TreePlace { owner, field, parent, index } = place.clone();
    Op::TreeCreate { id: owner, field, node: node.clone(), parent, index: Some(index) }
}

/// The last rule of [`settled`].
fn without_round_trips(ops: Vec<Op>) -> Vec<Op> {
    // The operations on each list and tree that nothing took back, and the last making or deletion
    // of each object.
    let mut edits: HashMap<(&ObjectId, &str), Vec<usize>> = HashMap::new();
    let mut lives: HashMap<&ObjectId, usize> = HashMap::new();
    let mut gone: HashSet<usize> = HashSet::new();
    for (at, op) in ops.iter().enumerate() {
        if let Op::Create { id, .. } | Op::Delete { id, .. } = op {
            lives.insert(id, at);
        }
        if matches!(op, Op::TextInsert { .. } | Op::TextDelete { .. } | Op::TextMark { .. }) {
            continue;
        }
        if let Some((owner, field, item)) = op.placement()
            && let Some(held) = edits.get_mut(&(owner, &**field))
            && let Some(before) = held.last().copied()
            && ops.get(before).is_some_and(|earlier| takes_back(op, earlier))
            && [owner, item].iter().all(|id| lives.get(*id).is_none_or(|life| *life < before))
        {
            held.pop();
            gone.extend([before, at]);
            continue;
        }
        for field in sequences(op) {
            edits.entry(field).or_default().push(at);
        }
    }
    if gone.is_empty() {
        return ops;
    }
    ops.into_iter().enumerate().filter(|(at, _)| !gone.contains(at)).map(|(_, op)| op).collect()
}

/// Whether `op`, next on its list or tree after `earlier`, leaves it as it was before both.
fn takes_back(op: &Op, earlier: &Op) -> bool {
    match (earlier, op) {
        (Op::ListRemove { index, item: Some(item), .. }, Op::ListInsert { index: at, item: put, .. }) => index == at && item == put,
        (Op::ListInsert { index, item, .. }, Op::ListRemove { index: at, item: Some(taken), .. }) => index == at && item == taken,
        (Op::TreeDelete { node, was: Some((parent, index)), .. }, Op::TreeCreate { node: put, parent: under, index: Some(at), .. }) => {
            node == put && parent == under && index == at
        }
        (Op::TreeCreate { node, .. }, Op::TreeDelete { node: taken, .. }) => node == taken,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::Object;
    use crate::store::op::Name;

    fn id(id: &str) -> ObjectId {
        ObjectId::from_string(id)
    }

    /// A root of the page's outline.
    fn root(index: usize) -> TreePlace {
        TreePlace { owner: id("page"), field: Name::from("outline"), parent: None, index }
    }

    fn make(object: &str, trees: Vec<TreePlace>, undo: bool) -> Op {
        Op::Create { id: id(object), object: Box::new(Object::new(Name::from("Shape"))), trees, undo }
    }

    fn delete(object: &str, trees: Vec<TreePlace>, undo: bool) -> Op {
        Op::Delete { id: id(object), was: Some(Box::new(Object::new(Name::from("Shape")))), trees, undo }
    }

    fn set(object: &str) -> Op {
        Op::Set { id: id(object), field: Name::from("x"), value: json!(1), was: json!(null) }
    }

    fn insert(index: usize, item: &str) -> Op {
        Op::ListInsert { id: id("page"), field: Name::from("shapes"), index, item: id(item) }
    }

    fn remove(index: usize, item: &str) -> Op {
        Op::ListRemove { id: id("page"), field: Name::from("shapes"), index, item: Some(id(item)) }
    }

    #[test]
    fn what_an_undo_took_back_is_left_out() {
        for (what, ops, left) in [
            (
                "an undone deletion",
                vec![set("a"), remove(0, "a"), delete("a", vec![], false), make("a", vec![], true), insert(0, "a"), set("a")],
                vec![set("a"), set("a")],
            ),
            ("an undone deletion of a node", vec![delete("a", vec![root(1)], false), make("a", vec![root(1)], true), set("a")], vec![set("a")]),
            (
                "undone, done again and undone",
                vec![delete("a", vec![], false), make("a", vec![], true), delete("a", vec![], false), make("a", vec![], true), set("b")],
                vec![set("b")],
            ),
            (
                "an undone making, with what was written to the object",
                vec![make("a", vec![], false), insert(2, "a"), set("a"), set("b"), remove(2, "a"), delete("a", vec![], true)],
                vec![set("b")],
            ),
            (
                "an undone making inside an undone deletion",
                vec![delete("a", vec![], false), make("a", vec![], false), set("a"), delete("a", vec![], true), make("a", vec![], true)],
                vec![],
            ),
        ] {
            assert_eq!(settled(ops), left, "{what}");
        }
        // The node goes and comes, as the place of the other one counts without it.
        let between = make("b", vec![root(1)], false);
        assert_eq!(
            settled(vec![delete("a", vec![root(1)], false), between.clone(), make("a", vec![root(1)], true)]),
            vec![taken_out(&id("a"), &root(1)), between, put_in(&id("a"), &root(1))]
        );
    }

    #[test]
    fn what_no_undo_took_back_stays() {
        for (what, ops) in [
            ("an object made anew", vec![delete("a", vec![], false), make("a", vec![], false)]),
            ("a new object, deleted", vec![make("a", vec![], false), set("a"), delete("a", vec![], false)]),
            ("another item put in", vec![remove(0, "a"), insert(0, "b")]),
            ("an item put elsewhere", vec![remove(0, "a"), insert(1, "a")]),
            ("the list changed between", vec![remove(0, "a"), insert(0, "b"), insert(0, "a")]),
            ("the list's owner made anew between", vec![remove(0, "a"), delete("page", vec![], false), make("page", vec![], false), insert(0, "a")]),
            ("an undone making of a node", vec![make("a", vec![root(0)], false), delete("a", vec![], true)]),
            ("the giving back of an object deleted before", vec![make("a", vec![], true), set("a")]),
        ] {
            assert_eq!(settled(ops.clone()), ops, "{what}");
        }
    }
}
