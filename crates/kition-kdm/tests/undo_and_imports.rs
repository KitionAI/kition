// Copied from kition-sdk crates/kition-kdm/tests/undo_and_imports.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Undo across a trimmed log, undo of tree edits, and operations from other KDM states checked
//! against the schema (plan 2026-11-24, plain model, review fixes G1 to G4).

mod common;

use common::{fields, page_with_shape, person, schema};
use kition_kdm::{ActorId, DocId, KdmError, KdmState, NodeRef, ObjectId, Origin, UndoScope};
use serde_json::{Value, json};

fn kdm_state() -> KdmState {
    KdmState::create(schema(), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap()
}

fn agent() -> Origin {
    Origin::agent("agent:writer")
}

/// A page whose outline holds `count` new shapes as roots, made by the person; answers the page
/// and the shapes in order.
fn outline(kdm_state: &mut KdmState, count: usize) -> (ObjectId, Vec<ObjectId>) {
    kdm_state
        .transact(&person(), |tx| {
            let page = tx.create("Page", fields(json!({ "title": "P" })))?;
            let mut shapes = Vec::new();
            for _ in 0..count {
                let shape = tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
                tx.tree_create(&page, "outline", None, &shape)?;
                shapes.push(shape);
            }
            Ok((page, shapes))
        })
        .unwrap()
}

/// The outline as `(object, parent object)` in pre-order.
fn tree(kdm_state: &KdmState, page: &ObjectId) -> Vec<(ObjectId, Option<ObjectId>)> {
    kdm_state.tree(page, "outline").unwrap().into_iter().map(|entry| (entry.object, entry.parent.map(|parent| parent.object().clone()))).collect()
}

fn roots(objects: &[&ObjectId]) -> Vec<(ObjectId, Option<ObjectId>)> {
    objects.iter().map(|object| ((*object).clone(), None)).collect()
}

/// The node of `object` in the page's outline.
fn node(kdm_state: &KdmState, page: &ObjectId, object: &ObjectId) -> NodeRef {
    kdm_state.tree(page, "outline").unwrap().into_iter().find(|entry| &entry.object == object).map(|entry| entry.node).expect("a node")
}

/// One change of actor 9 with `ops`, following `kdm_state`'s version, as another KDM state of the
/// session would send it.
fn change(kdm_state: &KdmState, ops: Value) -> Vec<u8> {
    let snapshot: Value = serde_json::from_slice(&kdm_state.snapshot().unwrap()).unwrap();
    let seq = snapshot["version"]["seq"].as_u64().unwrap();
    json!({
        "kdm": 1,
        "docId": kdm_state.doc_id().to_string(),
        "lineage": snapshot["version"]["lineage"].clone(),
        "after": { "seq": seq, "actor": null },
        "changes": [{ "seq": seq + 1, "actor": "0000000000000009", "origin": ["person", "user:other", null, 1], "ops": ops }]
    })
    .to_string()
    .into_bytes()
}

// ---- G1: the undo history follows the log ----

#[test]
fn undo_steps_older_than_the_log_are_dropped_when_the_log_trims() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    kdm_state.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "abc")).unwrap();
    // The agent's insertion moves the person's text; an undo must be carried over it.
    kdm_state.transact(&agent(), |tx| tx.text_insert(&shape, "label", 0, "X")).unwrap();
    assert!(kdm_state.can_undo());
    // The log keeps 10,000 changes: these push the person's steps and the agent's insertion out.
    for n in 0..10_000 {
        kdm_state.transact(&agent(), |tx| tx.set(&page, "title", json!(n.to_string()))).unwrap();
    }
    // The steps the log can no longer carry over what came after are gone, not undone wrongly.
    assert!(!kdm_state.can_undo());
    assert!(!kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.text(&shape, "label").unwrap(), "Xabc");
}

/// regressions/issue-undo-limit-of-the-kit: a scope keeps 100 steps, or as many as the kit says.
#[test]
fn a_kit_sets_how_many_undo_steps_are_kept() {
    let mut kdm_state = kdm_state();
    let (page, _) = page_with_shape(&mut kdm_state);
    let write = |kdm_state: &mut KdmState, origin: &Origin, count: usize| {
        for n in 0..count {
            kdm_state.transact(origin, |tx| tx.set(&page, "title", json!(n.to_string()))).unwrap();
        }
    };
    let depths = |kdm_state: &KdmState| (kdm_state.undo_depth(UndoScope::Person), kdm_state.undo_depth(UndoScope::Agent));
    write(&mut kdm_state, &person(), 120);
    assert_eq!(depths(&kdm_state), (100, 0), "100 when the kit says nothing");

    kdm_state.set_undo_limit(300);
    write(&mut kdm_state, &person(), 250);
    write(&mut kdm_state, &agent(), 310);
    assert_eq!(depths(&kdm_state), (300, 300), "both scopes keep as many as the kit says");
    for _ in 0..300 {
        assert!(kdm_state.undo_in(UndoScope::Agent).unwrap().is_done());
    }
    assert_eq!(depths(&kdm_state), (300, 0));

    kdm_state.set_undo_limit(2);
    assert_eq!(depths(&kdm_state), (2, 0), "the oldest beyond a shorter limit go");
    kdm_state.set_undo_limit(0);
    assert_eq!(depths(&kdm_state), (1, 0), "the last step can always be undone");
}

#[test]
fn a_shorter_limit_holds_when_a_group_is_cancelled() {
    for repaired in [false, true] {
        let mut state = kdm_state();
        let (page, _) = page_with_shape(&mut state);
        for title in ["one", "two", "three"] {
            state.transact(&person(), |tx| tx.set(&page, "title", json!(title))).unwrap();
        }
        state.begin_undo_group().unwrap();
        state.transact(&person(), |tx| tx.set(&page, "title", json!("four"))).unwrap();
        if repaired {
            let repair = Origin::system("repair");
            let (_, kept) = state.transact_in_step(UndoScope::Person, &repair, |tx| tx.set(&page, "title", json!("three"))).unwrap();
            assert_eq!(kept, None);
        }
        state.set_undo_limit(2);
        state.cancel_undo_group().unwrap();
        assert_eq!(state.undo_depth(UndoScope::Person), 2);
        for title in ["two", "one"] {
            assert!(state.undo().unwrap().is_done());
            assert_eq!(state.get(&page, "title").unwrap(), json!(title));
        }
        assert!(!state.can_undo());
    }
}

/// A register that someone else wrote since keeps its value: that undo wrote nothing, and leaves nothing to
/// do again.
#[test]
fn an_undo_that_wrote_nothing_leaves_no_step_to_redo() {
    let mut kdm_state = kdm_state();
    let (page, _) = page_with_shape(&mut kdm_state);
    for (origin, title) in [(person(), "mine"), (agent(), "the agent's")] {
        kdm_state.transact(&origin, |tx| tx.set(&page, "title", json!(title))).unwrap();
    }
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("the agent's"));
    assert!(!kdm_state.can_redo());
}

// ---- G2: an undone deletion finds a place in a tree that changed ----

#[test]
fn an_undone_delete_whose_parent_is_gone_comes_back_as_a_root() {
    let mut kdm_state = kdm_state();
    let (page, shapes) = outline(&mut kdm_state, 1);
    let parent = shapes[0].clone();
    let parent_node = node(&kdm_state, &page, &parent);
    let (a, d) = kdm_state
        .transact(&person(), |tx| {
            let a = tx.create("Shape", fields(json!({ "kind": "rect", "x": 1, "y": 1 })))?;
            let d = tx.create("Shape", fields(json!({ "kind": "rect", "x": 2, "y": 2 })))?;
            tx.tree_create(&page, "outline", Some(&parent_node), &a)?;
            tx.tree_create(&page, "outline", Some(&parent_node), &d)?;
            Ok((a, d))
        })
        .unwrap();
    kdm_state.transact(&person(), |tx| tx.delete(&d)).unwrap();
    // The agent deletes the rest of the subtree, `d`'s parent with it.
    kdm_state
        .transact(&agent(), |tx| {
            tx.delete(&a)?;
            tx.delete(&parent)
        })
        .unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    assert!(kdm_state.exists(&d), "the deletion of `d` is undone");
    assert_eq!(tree(&kdm_state, &page), roots(&[&d]));
    // The step before it (the creation of `a` and `d`) is not undone in its place.
    assert!(kdm_state.can_undo());
    assert!(kdm_state.exists(&page));
}

// ---- G3: tree positions follow the changes made since ----

#[test]
fn an_undone_delete_goes_back_among_its_siblings_after_a_sibling_moved() {
    let mut kdm_state = kdm_state();
    let (page, s) = outline(&mut kdm_state, 4);
    let (a, b, c, d) = (&s[0], &s[1], &s[2], &s[3]);
    kdm_state.transact(&person(), |tx| tx.delete(b)).unwrap();
    // The agent moves `a` from before `b` to the end.
    let a_node = node(&kdm_state, &page, a);
    kdm_state.transact(&agent(), |tx| tx.tree_move(&page, "outline", &a_node, None)).unwrap();
    assert_eq!(tree(&kdm_state, &page), roots(&[c, d, a]));
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(tree(&kdm_state, &page), roots(&[b, c, d, a]));
}

#[test]
fn an_undone_move_goes_back_among_its_siblings_after_a_sibling_moved() {
    let mut kdm_state = kdm_state();
    let (page, s) = outline(&mut kdm_state, 4);
    let (a, b, c, d) = (&s[0], &s[1], &s[2], &s[3]);
    let (a_node, b_node) = (node(&kdm_state, &page, a), node(&kdm_state, &page, b));
    kdm_state.transact(&person(), |tx| tx.tree_move(&page, "outline", &b_node, None)).unwrap();
    assert_eq!(tree(&kdm_state, &page), roots(&[a, c, d, b]));
    kdm_state.transact(&agent(), |tx| tx.tree_move(&page, "outline", &a_node, None)).unwrap();
    assert_eq!(tree(&kdm_state, &page), roots(&[c, d, b, a]));
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(tree(&kdm_state, &page), roots(&[b, c, d, a]));
}

#[test]
fn a_merge_takes_a_draft_deleting_a_node_of_a_tree_the_document_changed_elsewhere_and_refuses_one_on_the_same_node() {
    // Data model 6.6, rule D7: a tree both sides changed merges by node. The draft deletes a
    // node's object; the document moves another node: both apply.
    let mut live = kdm_state();
    let (page, s) = outline(&mut live, 3);
    let base = live.version();
    let mut draft = live.fork(ActorId::from_u64(9).unwrap()).unwrap();
    draft.transact(&agent(), |tx| tx.delete(&s[1])).unwrap();
    let first = node(&live, &page, &s[0]);
    live.transact(&person(), |tx| tx.tree_move(&page, "outline", &first, None)).unwrap();
    live.merge_changes(&draft.export_changes(&base).unwrap(), &agent()).unwrap();
    assert_eq!(tree(&live, &page), roots(&[&s[2], &s[0]]));
    assert!(!live.exists(&s[1]));

    // The draft deletes the node the document moved: refused, naming the outline and the node.
    let base = live.version();
    let mut draft = live.fork(ActorId::from_u64(10).unwrap()).unwrap();
    draft.transact(&agent(), |tx| tx.delete(&s[0])).unwrap();
    let last = node(&live, &page, &s[0]);
    let other = node(&live, &page, &s[2]);
    live.transact(&person(), |tx| tx.tree_move(&page, "outline", &last, Some(&other))).unwrap();
    let before = live.version();
    let error = live.merge_changes(&draft.export_changes(&base).unwrap(), &agent()).unwrap_err();
    assert!(matches!(error, KdmError::Stale(ref reason) if reason.contains("outline")), "{error:?}");
    assert_eq!(live.version(), before);
}

// ---- G4: imported and merged operations are checked against the schema ----

#[test]
fn an_import_the_schema_refuses_is_refused_whole() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    let (page, shape) = (page.as_str(), shape.as_str());
    let refused = [
        ("a set on a list field", json!([{ "op": "set", "id": page, "field": "shapes", "value": ["x"], "was": null }])),
        ("a set of another kind", json!([{ "op": "set", "id": shape, "field": "x", "value": "far", "was": null }])),
        ("a list insert into a text field", json!([{ "op": "listInsert", "id": shape, "field": "label", "index": 0, "item": page }])),
        ("a text insert into a register", json!([{ "op": "textInsert", "id": page, "field": "title", "index": 0, "text": "x" }])),
        ("an item of another type", json!([{ "op": "listInsert", "id": page, "field": "shapes", "index": 0, "item": page }])),
        (
            "an integer beyond 2^53",
            json!([{ "op": "set", "id": shape, "field": "transform", "value": { "n": 9_007_199_254_740_993_u64 }, "was": null }]),
        ),
        (
            "a map entry beyond 2^53",
            json!([{ "op": "create", "id": "s1", "object": { "$type": "Sheet", "cells": { "a": 9_007_199_254_740_993_u64 } } }]),
        ),
        (
            "a good operation, then a refused one",
            json!([
                { "op": "set", "id": page, "field": "title", "value": "Changed", "was": "One" },
                { "op": "mapSet", "id": page, "field": "title", "key": "k", "value": 1 }
            ]),
        ),
    ];
    for (what, ops) in refused {
        let before = (kdm_state.version(), kdm_state.state_json().unwrap());
        let error = kdm_state.import_changes(&change(&kdm_state, ops)).unwrap_err();
        assert!(matches!(error, KdmError::InvalidValue { .. }), "{what}: {error:?}");
        assert_eq!((kdm_state.version(), kdm_state.state_json().unwrap()), before, "{what}: a refused import changed the document");
    }
    // Accepted values are canonical: a whole double is an integer.
    kdm_state.import_changes(&change(&kdm_state, json!([{ "op": "set", "id": shape, "field": "x", "value": 5.0, "was": 10 }]))).unwrap();
    assert!(kdm_state.get(&ObjectId::from_string(shape), "x").unwrap().is_i64());
    // A field and a type this schema does not declare (a newer schema's) pass as they are.
    kdm_state
        .import_changes(&change(
            &kdm_state,
            json!([
                { "op": "set", "id": shape, "field": "later", "value": [1], "was": null },
                { "op": "create", "id": "n1", "object": { "$type": "Note", "body": "hi" } }
            ]),
        ))
        .unwrap();
    assert!(kdm_state.exists(&ObjectId::from_string("n1")));
}

#[test]
fn a_merge_the_schema_refuses_is_refused_whole() {
    let mut live = kdm_state();
    let (page, _) = page_with_shape(&mut live);
    let before = (live.version(), live.state_json().unwrap());
    let draft = change(&live, json!([{ "op": "set", "id": page.as_str(), "field": "shapes", "value": [], "was": null }]));
    let error = live.merge_changes(&draft, &agent()).unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { .. }), "{error:?}");
    assert_eq!((live.version(), live.state_json().unwrap()), before);
}

// ---- A tree node names a live object ----

#[test]
fn a_transaction_places_no_node_for_an_object_that_does_not_exist() {
    let mut kdm_state = kdm_state();
    let (page, shapes) = outline(&mut kdm_state, 1);
    let before = (kdm_state.version(), kdm_state.state_json().unwrap());
    let never = ObjectId::from_string("never-made");
    let error = kdm_state.transact(&person(), |tx| tx.tree_create(&page, "outline", None, &never)).unwrap_err();
    assert!(matches!(error, KdmError::NotFound(ref found) if found == "never-made"), "{error:?}");
    // Deleted earlier in the same transaction: gone as well.
    let error = kdm_state
        .transact(&person(), |tx| {
            let made = tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
            tx.delete(&made)?;
            tx.tree_create(&page, "outline", None, &made)
        })
        .unwrap_err();
    assert!(matches!(error, KdmError::NotFound(_)), "{error:?}");
    assert_eq!((kdm_state.version(), kdm_state.state_json().unwrap()), before, "a refused transaction changed the document");
    assert_eq!(tree(&kdm_state, &page), roots(&[&shapes[0]]));
}

#[test]
fn an_import_placing_a_node_for_a_missing_object_is_refused_whole() {
    let mut kdm_state = kdm_state();
    let (page, shapes) = outline(&mut kdm_state, 1);
    let page = page.as_str();
    let before = (kdm_state.version(), kdm_state.state_json().unwrap());
    let refused = [
        ("a node naming no object", json!([{ "op": "treeCreate", "id": page, "field": "outline", "node": "nowhere", "parent": null, "index": 1 }])),
        (
            "a node placed before its object is made",
            json!([
                { "op": "treeCreate", "id": page, "field": "outline", "node": "n1", "parent": null, "index": 1 },
                { "op": "create", "id": "n1", "object": { "$type": "Shape", "kind": "rect", "x": 0, "y": 0 } }
            ]),
        ),
    ];
    for (what, ops) in refused {
        let error = kdm_state.import_changes(&change(&kdm_state, ops)).unwrap_err();
        assert!(matches!(error, KdmError::Stale(ref reason) if reason.contains("does not exist")), "{what}: {error:?}");
        assert_eq!((kdm_state.version(), kdm_state.state_json().unwrap()), before, "{what}: a refused import changed the document");
    }
    // Made first in the same change, it is placed.
    kdm_state
        .import_changes(&change(
            &kdm_state,
            json!([
                { "op": "create", "id": "n1", "object": { "$type": "Shape", "kind": "rect", "x": 0, "y": 0 } },
                { "op": "treeCreate", "id": page, "field": "outline", "node": "n1", "parent": null, "index": 1 }
            ]),
        ))
        .unwrap();
    let made = ObjectId::from_string("n1");
    assert_eq!(tree(&kdm_state, &ObjectId::from_string(page)), roots(&[&shapes[0], &made]));
}

#[test]
fn a_merge_placing_a_node_for_an_object_the_document_deleted_is_refused() {
    let mut live = kdm_state();
    let (page, _) = outline(&mut live, 1);
    let loose = live.transact(&person(), |tx| tx.create("Shape", fields(json!({ "kind": "rect", "x": 5, "y": 5 })))).unwrap();
    let base = live.version();
    let mut draft = live.fork(ActorId::from_u64(9).unwrap()).unwrap();
    draft.transact(&agent(), |tx| tx.tree_create(&page, "outline", None, &loose).map(drop)).unwrap();
    live.transact(&person(), |tx| tx.delete(&loose)).unwrap();
    let before = (live.version(), live.state_json().unwrap());
    let error = live.merge_changes(&draft.export_changes(&base).unwrap(), &agent()).unwrap_err();
    assert!(matches!(error, KdmError::Stale(_)), "{error:?}");
    assert_eq!((live.version(), live.state_json().unwrap()), before, "a refused merge changed the document");
    assert!(!String::from_utf8(live.snapshot().unwrap()).unwrap().contains(loose.as_str()));
}

#[test]
fn an_undo_puts_back_no_node_for_an_object_deleted_since() {
    let mut kdm_state = kdm_state();
    let (page, shapes) = outline(&mut kdm_state, 1);
    let shape = shapes[0].clone();
    let placed = node(&kdm_state, &page, &shape);
    // The agent takes the shape out of the outline; then the person deletes the shape.
    kdm_state.transact(&agent(), |tx| tx.tree_delete(&page, "outline", &placed)).unwrap();
    kdm_state.transact(&person(), |tx| tx.delete(&shape)).unwrap();
    // Undoing the agent's step has no node to put back: the snapshot (which holds the state
    // exactly, data model C10) names the shape nowhere.
    kdm_state.undo_in(kition_kdm::UndoScope::Agent).unwrap();
    assert!(!kdm_state.exists(&shape));
    assert_eq!(tree(&kdm_state, &page), Vec::new());
    assert!(!String::from_utf8(kdm_state.snapshot().unwrap()).unwrap().contains(shape.as_str()));
}
