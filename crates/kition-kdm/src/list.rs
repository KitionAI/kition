// Copied from kition-sdk crates/kition-kdm/src/list.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Writing a view's lists into a KDM state: [`sync_list`] and [`sync_set`] make a list field hold
//! what a view holds with as few operations as possible, so that what someone else changes in the
//! same list at the same time stays; [`align`] pairs the elements of two versions of a list whose
//! elements have no ids of their own, so that an edited element keeps its object.

use std::collections::{HashMap, HashSet};

use crate::{ObjectId, Result, Tx};

/// Makes `owner.field` list exactly `target` (distinct objects), in its order: entries not in
/// `target`, and repeated entries, are removed (their objects are not deleted: the caller decides
/// that); of the entries already there, the longest run in `target`'s order stays put and the
/// others are moved; new entries are inserted. So moving one element is one
/// [`list_move`](Tx::list_move). Answers how many list operations it wrote.
pub fn sync_list(tx: &mut Tx<'_>, owner: &ObjectId, field: &str, target: &[ObjectId]) -> Result<usize> {
    let current = tx.list_items(owner, field)?;
    if current == target {
        return Ok(0);
    }
    let (mut current, mut ops) = keep_wanted(tx, owner, field, current, target)?;
    // What is left begins the target (a new list, appended entries): the rest goes at the end,
    // without looking anything up.
    if target.starts_with(&current) {
        for (index, object) in target.iter().enumerate().skip(current.len()) {
            tx.list_insert(owner, field, index, object)?;
            ops += 1;
        }
        return Ok(ops);
    }
    let position: HashMap<&ObjectId, usize> = target.iter().enumerate().map(|(index, object)| (object, index)).collect();
    let order: Vec<usize> = current.iter().filter_map(|object| position.get(object).copied()).collect();
    let stays: HashSet<usize> = longest_increasing(&order).into_iter().filter_map(|at| order.get(at).copied()).collect();
    let mut previous: Option<&ObjectId> = None;
    for (index, object) in target.iter().enumerate() {
        let before = previous.replace(object);
        if stays.contains(&index) {
            continue;
        }
        let after = before.and_then(|before| current.iter().position(|item| item == before)).map_or(0, |at| at + 1);
        match current.iter().position(|item| item == object) {
            Some(from) => {
                let to = if from < after { after - 1 } else { after };
                if from != to {
                    tx.list_move(owner, field, from, to)?;
                    let moved = current.remove(from);
                    current.insert(to, moved);
                    ops += 1;
                }
            }
            None => {
                tx.list_insert(owner, field, after, object)?;
                current.insert(after, object.clone());
                ops += 1;
            }
        }
    }
    Ok(ops)
}

/// Makes `owner.field` hold exactly the objects of `target`, for a list whose order means nothing
/// (parts, media, assets): entries not in `target`, and repeated entries, are removed, new ones are
/// appended in `target`'s order, and the others stay where they are. A view keeps such a list by
/// ids of its own, which differ between KDM states: following its order would have each of them
/// move what another listed. Answers how many list operations it wrote.
pub fn sync_set(tx: &mut Tx<'_>, owner: &ObjectId, field: &str, target: &[ObjectId]) -> Result<usize> {
    let current = tx.list_items(owner, field)?;
    let (current, mut ops) = keep_wanted(tx, owner, field, current, target)?;
    let mut len = current.len();
    let mut present: HashSet<&ObjectId> = current.iter().collect();
    for object in target {
        if present.insert(object) {
            tx.list_insert(owner, field, len, object)?;
            len += 1;
            ops += 1;
        }
    }
    Ok(ops)
}

/// Removes the entries of `current` that `target` lacks, and repeated ones. Answers what is left
/// and how many it removed.
fn keep_wanted(tx: &mut Tx<'_>, owner: &ObjectId, field: &str, current: Vec<ObjectId>, target: &[ObjectId]) -> Result<(Vec<ObjectId>, usize)> {
    let wanted: HashSet<&ObjectId> = target.iter().collect();
    let mut seen = HashSet::new();
    let keep: Vec<bool> = current.iter().map(|object| wanted.contains(object) && seen.insert(object)).collect();
    let mut removed = 0;
    // From the back, so the indexes before it hold.
    for (index, _) in keep.iter().enumerate().rev().filter(|(_, keep)| !**keep) {
        tx.list_remove(owner, field, index)?;
        removed += 1;
    }
    let left = current.into_iter().zip(keep).filter_map(|(object, keep)| keep.then_some(object)).collect();
    Ok((left, removed))
}

/// The indexes of a longest strictly increasing run of `values`, in order: patience sorting, each
/// value placed on the leftmost pile whose top is not smaller, read back from the last pile.
pub fn longest_increasing<T: PartialOrd>(values: &[T]) -> Vec<usize> {
    let mut tops: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = Vec::with_capacity(values.len());
    for (at, value) in values.iter().enumerate() {
        let pile = tops.partition_point(|&top| values.get(top).is_some_and(|top| top < value));
        previous.push(pile.checked_sub(1).and_then(|pile| tops.get(pile).copied()));
        match tops.get_mut(pile) {
            Some(top) => *top = at,
            None => tops.push(at),
        }
    }
    let mut run = Vec::with_capacity(tops.len());
    let mut at = tops.last().copied();
    while let Some(index) = at {
        run.push(index);
        at = previous.get(index).copied().flatten();
    }
    run.reverse();
    run
}

/// Pairs the elements of `before` and `after`, each with a value and a key: first a longest common
/// run of equal values (elements the edit did not touch), then, between two consecutive pairs of
/// it, the remaining elements with equal keys, in order (elements the edit changed). Answers, for
/// each element of `after`, its partner in `before`.
pub fn align<V: PartialEq, K: PartialEq>(before: &[(V, K)], after: &[(V, K)]) -> Vec<Option<usize>> {
    paired(before, after, false)
}

/// [`align`] for elements whose key is a name a person can change: last, a lone element left on
/// each side between two pairs is one element, renamed and changed. So a renamed swatch keeps its
/// object, and what refers to it follows.
pub fn align_named<V: PartialEq, K: PartialEq>(before: &[(V, K)], after: &[(V, K)]) -> Vec<Option<usize>> {
    paired(before, after, true)
}

/// Most pairs of elements compared for a longest common run: the lists are a file's.
const MAX_COMPARED: usize = 1_000_000;

fn paired<V: PartialEq, K: PartialEq>(before: &[(V, K)], after: &[(V, K)], lone_pair: bool) -> Vec<Option<usize>> {
    let untouched = common_run(before, after);
    let mut partner: Vec<Option<usize>> = vec![None; after.len()];
    let mut start = (0, 0);
    for (i, j) in untouched.iter().copied().chain([(before.len(), after.len())]) {
        let mut free: Vec<usize> = (start.0..i).collect();
        let mut alone = Vec::new();
        for at in start.1..j {
            let key = after.get(at).map(|(_, key)| key);
            match free.iter().position(|&was| before.get(was).map(|(_, key)| key) == key) {
                Some(found) => set(&mut partner, at, free.remove(found)),
                None => alone.push(at),
            }
        }
        if let ([was], [at], true) = (free.as_slice(), alone.as_slice(), lone_pair) {
            set(&mut partner, *at, *was);
        }
        // Out of range for the end of both lists, which pairs nothing.
        if i < before.len() {
            set(&mut partner, j, i);
        }
        start = (i + 1, j + 1);
    }
    partner
}

fn set(partner: &mut [Option<usize>], at: usize, was: usize) {
    if let Some(slot) = partner.get_mut(at) {
        *slot = Some(was);
    }
}

/// The indexes, before and after, of a longest common run of equal values; none for lists too long
/// to compare.
fn common_run<V: PartialEq, K>(before: &[(V, K)], after: &[(V, K)]) -> Vec<(usize, usize)> {
    let (n, m) = (before.len(), after.len());
    if n.saturating_mul(m) > MAX_COMPARED {
        return Vec::new();
    }
    // lengths[i * (m + 1) + j]: the longest common run of before[i..] and after[j..].
    let width = m + 1;
    let mut lengths = vec![0u32; (n + 1) * width];
    let length = |lengths: &[u32], i: usize, j: usize| lengths.get(i * width + j).copied().unwrap_or(0);
    for (i, (was, _)) in before.iter().enumerate().rev() {
        for (j, (is, _)) in after.iter().enumerate().rev() {
            let longest = if was == is { length(&lengths, i + 1, j + 1) + 1 } else { length(&lengths, i + 1, j).max(length(&lengths, i, j + 1)) };
            if let Some(slot) = lengths.get_mut(i * width + j) {
                *slot = longest;
            }
        }
    }
    let mut run = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some((was, _)), Some((is, _))) = (before.get(i), after.get(j)) {
        if was == is {
            run.push((i, j));
            i += 1;
            j += 1;
        } else if length(&lengths, i + 1, j) >= length(&lengths, i, j + 1) {
            i += 1;
        } else {
            j += 1;
        }
    }
    run
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
mod tests;
