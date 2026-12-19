// Copied from kition-sdk crates/kition-kdm/tests/kdm_state.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
use kition_kdm::{ActorId, DocId, KdmError, KdmState, NodeRef, ObjectId, Origin};
use serde_json::json;

mod common;
use common::{QUARTER, REVIEW, fields, from_code_points, page_with_shape, person, schema};

fn kdm_state() -> KdmState {
    KdmState::create(schema(), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap()
}

/// `count` new shapes, for tree nodes: a tree holds an object once.
fn shapes(kdm_state: &mut KdmState, count: usize) -> Vec<ObjectId> {
    kdm_state
        .transact(&Origin::system("fixture"), |tx| {
            (0..count).map(|_| tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))).collect()
        })
        .unwrap()
}

#[test]
fn lists_the_objects_of_a_type_in_code_point_order_without_deleted_ones_or_other_types() {
    let mut kdm_state = kdm_state();
    let id = |text: &str| ObjectId::from_string(text.to_owned());
    kdm_state
        .transact(&person(), |tx| {
            for name in ["b", "B", "a", "gone"] {
                tx.create_with_id("Shape", &id(name), fields(json!({ "kind": "rect", "x": 1, "y": 2 })))?;
            }
            tx.create_with_id("Page", &id("A"), fields(json!({ "title": "One" })))?;
            Ok(())
        })
        .unwrap();
    kdm_state.transact(&person(), |tx| tx.delete(&id("gone"))).unwrap();
    assert_eq!(kdm_state.objects_of_type("Shape"), vec![id("B"), id("a"), id("b")]);
    assert_eq!(kdm_state.objects_of_type("Page"), vec![id("A")]);
    assert!(kdm_state.objects_of_type("Nope").is_empty());
}

#[test]
fn creates_reads_and_updates_objects() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    assert_eq!(kdm_state.object_type(&shape).unwrap(), "Shape");
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(10));
    assert_eq!(kdm_state.list(&page, "shapes").unwrap(), vec![shape.clone()]);
    kdm_state.transact(&person(), |tx| tx.set(&shape, "fill", json!("#5645d4"))).unwrap();
    assert_eq!(kdm_state.get(&shape, "fill").unwrap(), json!("#5645d4"));
    assert_eq!(kdm_state.objects_of_type("Shape"), vec![shape]);
}

#[test]
fn rejects_invalid_values_and_missing_required_fields() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let error = kdm_state.transact(&person(), |tx| tx.set(&shape, "kind", json!("star"))).unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { .. }));
    let error = kdm_state.transact(&person(), |tx| tx.create("Shape", fields(json!({ "kind": "rect", "x": 1 })))).unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { field, .. } if field == "y"));
}

#[test]
fn a_failed_transaction_leaves_no_trace_and_cannot_be_undone_into_existence() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let before = kdm_state.state_hash().unwrap();
    let error = kdm_state
        .transact(&person(), |tx| {
            tx.set(&shape, "x", json!(99))?;
            tx.text_insert(&shape, "label", 0, "partial")?;
            tx.set(&shape, "kind", json!("star"))
        })
        .unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { .. }));
    assert_eq!(kdm_state.state_hash().unwrap(), before);
    assert!(kdm_state.undo().unwrap().is_done());
    assert!(!kdm_state.exists(&shape), "undo reverts the creation, not the rolled-back transaction");
}

#[test]
fn edits_text_by_unicode_scalar_values() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state
        .transact(&person(), |tx| tx.text_insert(&shape, "label", 0, &format!("{}😀{}", from_code_points(&QUARTER), from_code_points(&REVIEW))))
        .unwrap();
    kdm_state.transact(&person(), |tx| tx.text_insert(&shape, "label", 3, "!")).unwrap();
    assert_eq!(kdm_state.text(&shape, "label").unwrap(), format!("{}😀!{}", from_code_points(&QUARTER), from_code_points(&REVIEW)));
    kdm_state.transact(&person(), |tx| tx.text_delete(&shape, "label", 2, 2)).unwrap();
    assert_eq!(kdm_state.text(&shape, "label").unwrap(), format!("{}{}", from_code_points(&QUARTER), from_code_points(&REVIEW)));
    let error = kdm_state.transact(&person(), |tx| tx.text_insert(&shape, "label", 10, "x")).unwrap_err();
    assert_eq!(error, KdmError::OutOfRange { index: 10, len: 4 });
}

#[test]
fn moves_and_removes_list_items() {
    let mut kdm_state = kdm_state();
    let (page, a) = page_with_shape(&mut kdm_state);
    let b = kdm_state
        .transact(&person(), |tx| {
            let b = tx.create("Shape", fields(json!({ "kind": "ellipse", "x": 0, "y": 0 })))?;
            tx.list_insert(&page, "shapes", 1, &b)?;
            tx.list_move(&page, "shapes", 1, 0)?;
            Ok(b)
        })
        .unwrap();
    assert_eq!(kdm_state.list(&page, "shapes").unwrap(), vec![b.clone(), a.clone()]);
    kdm_state.transact(&person(), |tx| tx.list_remove(&page, "shapes", 0)).unwrap();
    assert_eq!(kdm_state.list(&page, "shapes").unwrap(), vec![a]);
}

#[test]
fn builds_trees_and_refuses_cycles() {
    let mut kdm_state = kdm_state();
    let (page, _) = page_with_shape(&mut kdm_state);
    let nodes = shapes(&mut kdm_state, 2);
    let (parent, child) = kdm_state
        .transact(&person(), |tx| {
            let parent = tx.tree_create(&page, "outline", None, &nodes[0])?;
            let child = tx.tree_create(&page, "outline", Some(&parent), &nodes[1])?;
            Ok((parent, child))
        })
        .unwrap();
    let error = kdm_state.transact(&person(), |tx| tx.tree_move(&page, "outline", &parent, Some(&child))).unwrap_err();
    assert_eq!(error, KdmError::Cycle);
    let nodes = kdm_state.tree(&page, "outline").unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[1].parent, Some(parent));
}

#[test]
fn snapshots_reload_to_the_same_state() {
    let mut kdm_state = kdm_state();
    page_with_shape(&mut kdm_state);
    let snapshot = kdm_state.snapshot().unwrap();
    let reloaded = KdmState::load(schema(), &snapshot, ActorId::from_u64(2).unwrap()).unwrap();
    assert_eq!(reloaded.state_hash().unwrap(), kdm_state.state_hash().unwrap());
    assert_eq!(reloaded.doc_id(), kdm_state.doc_id());
}

#[test]
fn refuses_a_document_of_another_kit() {
    let other = std::sync::Arc::new(
        kition_kdm::Schema::parse(r#"{"kdm":1,"kit":"kit.other","schemaVersion":1,"root":"A","types":{"A":{"fields":{}}}}"#).unwrap(),
    );
    let snapshot = kdm_state().snapshot().unwrap();
    assert!(matches!(KdmState::load(other, &snapshot, ActorId::random()), Err(KdmError::Schema(_))));
}

#[test]
fn deleting_removes_the_object() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.transact(&Origin::agent("user:test"), |tx| tx.delete(&shape)).unwrap();
    assert!(!kdm_state.exists(&shape));
    assert!(matches!(kdm_state.get(&shape, "x"), Err(KdmError::NotFound(_))));
}

#[test]
fn origins_round_trip_through_their_encoding() {
    let origin = Origin::agent("user:42").with_label("slide.duplicate");
    assert_eq!(Origin::decode(&origin.encode()), Some(origin));
    assert_eq!(Origin::decode("not json"), None);
}

#[test]
fn transactions_report_the_objects_they_changed_and_failures_report_none() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    assert_eq!(kdm_state.take_changed().into_iter().collect::<Vec<_>>(), {
        let mut both = vec![page, shape.clone()];
        both.sort();
        both
    });
    let _ = kdm_state.transact(&person(), |tx| tx.set(&shape, "kind", json!("star")));
    assert!(kdm_state.take_changed().is_empty());
}

#[test]
fn bulk_content_written_at_creation_is_not_undoable() {
    let origin = Origin::new(kition_kdm::OriginKind::Import, "user:test");
    let (mut kdm_state, page) = KdmState::create_with(schema(), DocId::new(), ActorId::from_u64(1).unwrap(), &origin, |tx| {
        tx.create("Page", fields(json!({ "title": "Imported" })))
    })
    .unwrap();
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("Imported"));
    assert!(!kdm_state.undo().unwrap().is_done());
    assert!(kdm_state.exists(&page));
}

/// A failing transaction that tried a register, a text, a list, and an object deletion.
fn failing_edit(kdm_state: &mut KdmState, page: &kition_kdm::ObjectId, shape: &kition_kdm::ObjectId) -> KdmError {
    kdm_state
        .transact(&person(), |tx| {
            tx.set(shape, "x", json!(99))?;
            tx.text_insert(shape, "label", 0, "partial")?;
            tx.list_remove(page, "shapes", 0)?;
            tx.delete(shape)?;
            tx.set(page, "title", json!(1))
        })
        .unwrap_err()
}

#[test]
fn a_failed_transaction_changes_neither_the_version_nor_the_exports() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    let snapshot = kdm_state.snapshot().unwrap();
    let before = kdm_state.version();
    assert!(matches!(failing_edit(&mut kdm_state, &page, &shape), KdmError::InvalidValue { .. }));
    assert_eq!(kdm_state.version(), before);
    let bytes = kdm_state.export_changes(&before).unwrap();
    let mut fresh = KdmState::load(schema(), &snapshot, ActorId::from_u64(2).unwrap()).unwrap();
    let fresh_hash = fresh.state_hash().unwrap();
    assert!(fresh.import_changes(&bytes).unwrap().is_empty());
    assert_eq!(fresh.version(), before, "the export holds no changes");
    assert_eq!(fresh.state_hash().unwrap(), fresh_hash);
}

#[test]
fn reads_inside_a_transaction_see_its_pending_effects() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    kdm_state
        .transact(&person(), |tx| {
            let created = tx.create("Shape", fields(json!({ "kind": "ellipse", "x": 1, "y": 2 })))?;
            assert!(tx.exists(&created));
            assert_eq!(tx.get(&created, "x")?, json!(1));
            assert_eq!(tx.get(&created, "fill")?, json!(null));
            assert_eq!(tx.text_len(&created, "label")?, 0);
            tx.list_insert(&page, "shapes", 0, &created)?;
            assert_eq!(tx.list_items(&page, "shapes")?, vec![created.clone(), shape.clone()]);
            tx.list_move(&page, "shapes", 0, 1)?;
            assert_eq!(tx.list_items(&page, "shapes")?, vec![shape.clone(), created.clone()]);
            tx.list_remove(&page, "shapes", 0)?;
            assert_eq!(tx.list_items(&page, "shapes")?, vec![created.clone()]);
            tx.text_insert(&shape, "label", 0, &format!("{}😀", from_code_points(&QUARTER)))?;
            assert_eq!(tx.text_len(&shape, "label")?, 3);
            tx.text_delete(&shape, "label", 0, 1)?;
            assert_eq!(tx.text_len(&shape, "label")?, 2);
            tx.set(&shape, "x", json!(42))?;
            assert_eq!(tx.get(&shape, "x")?, json!(42));
            tx.delete(&shape)?;
            assert!(!tx.exists(&shape));
            assert!(matches!(tx.get(&shape, "x"), Err(KdmError::NotFound(_))));
            Ok(())
        })
        .unwrap();
    assert!(!kdm_state.exists(&shape));
    assert_eq!(kdm_state.list(&page, "shapes").unwrap().len(), 1);
}

#[test]
fn a_cycle_formed_only_by_moves_inside_one_transaction_is_rejected_and_leaves_nothing() {
    let mut kdm_state = kdm_state();
    let (page, _) = page_with_shape(&mut kdm_state);
    let nodes = shapes(&mut kdm_state, 4);
    let (a, b) = kdm_state
        .transact(&person(), |tx| Ok((tx.tree_create(&page, "outline", None, &nodes[0])?, tx.tree_create(&page, "outline", None, &nodes[1])?)))
        .unwrap();
    let before = kdm_state.version();
    let error = kdm_state
        .transact(&person(), |tx| {
            tx.tree_move(&page, "outline", &a, Some(&b))?;
            tx.tree_move(&page, "outline", &b, Some(&a))
        })
        .unwrap_err();
    assert_eq!(error, KdmError::Cycle);
    assert_eq!(kdm_state.version(), before);
    let error = kdm_state
        .transact(&person(), |tx| {
            let c = tx.tree_create(&page, "outline", None, &nodes[2])?;
            let d = tx.tree_create(&page, "outline", Some(&c), &nodes[3])?;
            tx.tree_move(&page, "outline", &c, Some(&d))
        })
        .unwrap_err();
    assert_eq!(error, KdmError::Cycle);
    assert_eq!(kdm_state.version(), before);
    assert_eq!(kdm_state.tree(&page, "outline").unwrap().len(), 2);
}

#[test]
fn node_handles_resolve_when_their_transaction_commits() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    let other = shapes(&mut kdm_state, 1).remove(0);
    let (a, b) = kdm_state
        .transact(&person(), |tx| {
            let a = tx.tree_create(&page, "outline", None, &shape)?;
            let b = tx.tree_create(&page, "outline", None, &other)?;
            assert_eq!(a, a.clone());
            assert_ne!(a, b, "two nodes are two objects' nodes");
            // A tree holds an object once.
            assert!(matches!(tx.tree_create(&page, "outline", None, &shape), Err(KdmError::InvalidValue { .. })));
            tx.tree_move(&page, "outline", &b, Some(&a))?;
            Ok((a, b))
        })
        .unwrap();
    let nodes = kdm_state.tree(&page, "outline").unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].node, a);
    assert_eq!(nodes[1].node, b);
    assert_eq!(nodes[1].parent.as_ref(), Some(&a));
}

#[test]
fn a_node_handle_from_a_failed_transaction_is_not_found() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    let mut leaked = None;
    let _ = kdm_state.transact(&person(), |tx| {
        leaked = Some(tx.tree_create(&page, "outline", None, &shape)?);
        Err::<(), _>(KdmError::Cycle)
    });
    let leaked = leaked.unwrap();
    let error = kdm_state.transact(&person(), |tx| tx.tree_move(&page, "outline", &leaked, None)).unwrap_err();
    assert!(matches!(error, KdmError::NotFound(_)), "{error:?}");
    let error = kdm_state.transact(&person(), |tx| tx.tree_create(&page, "outline", Some(&leaked), &shape)).unwrap_err();
    assert!(matches!(error, KdmError::NotFound(_)), "{error:?}");
    assert!(kdm_state.tree(&page, "outline").unwrap().is_empty());
}

#[test]
fn a_failed_operation_changes_nothing_so_the_transaction_can_continue() {
    let mut kdm_state = kdm_state();
    let (page, shape) = page_with_shape(&mut kdm_state);
    kdm_state
        .transact(&person(), |tx| {
            assert!(tx.list_insert(&page, "shapes", 5, &shape).is_err());
            assert!(tx.text_delete(&shape, "label", 0, 1).is_err());
            tx.text_insert(&shape, "label", 0, "ok")
        })
        .unwrap();
    assert_eq!(kdm_state.list(&page, "shapes").unwrap(), vec![shape.clone()]);
    assert_eq!(kdm_state.text(&shape, "label").unwrap(), "ok");
}

#[test]
fn undo_and_redo_report_the_objects_they_change() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(55))).unwrap();
    kdm_state.take_changed();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(10));
    assert_eq!(kdm_state.take_changed().into_iter().collect::<Vec<_>>(), vec![shape.clone()]);
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(55));
    assert_eq!(kdm_state.take_changed().into_iter().collect::<Vec<_>>(), vec![shape]);
}

#[test]
fn trees_list_their_nodes_parent_first_in_sibling_order() {
    let mut kdm_state = kdm_state();
    let (page, _) = page_with_shape(&mut kdm_state);
    let objects = shapes(&mut kdm_state, 4);
    let (a, a1, b, b1) = kdm_state
        .transact(&person(), |tx| {
            let a = tx.tree_create(&page, "outline", None, &objects[0])?;
            let b = tx.tree_create(&page, "outline", None, &objects[1])?;
            let a1 = tx.tree_create(&page, "outline", Some(&a), &objects[2])?;
            let b1 = tx.tree_create(&page, "outline", Some(&b), &objects[3])?;
            Ok((a, a1, b, b1))
        })
        .unwrap();
    let entries = kdm_state.tree(&page, "outline").unwrap();
    let nodes: Vec<NodeRef> = entries.iter().map(|entry| entry.node.clone()).collect();
    assert_eq!(nodes, vec![a.clone(), a1, b.clone(), b1]);
    let parents: Vec<Option<NodeRef>> = entries.iter().map(|entry| entry.parent.clone()).collect();
    assert_eq!(parents, vec![None, Some(a), None, Some(b)]);
    let named: Vec<ObjectId> = entries.iter().map(|entry| entry.object.clone()).collect();
    assert_eq!(named, vec![objects[0].clone(), objects[2].clone(), objects[1].clone(), objects[3].clone()]);
}

/// A document whose page outline holds the node of `s`, and an import that would put a node
/// naming no object of the document (with a child, `t`) before it. No transaction makes one (a
/// deleted object leaves its trees, a missing one is refused) and content naming one is refused;
/// the import is refused too, changing nothing. Answers the document and its page.
fn page_refusing_an_objectless_node() -> (KdmState, ObjectId) {
    let mut kdm_state = kdm_state();
    let id = |text: &str| ObjectId::from_string(text.to_owned());
    kdm_state
        .transact(&person(), |tx| {
            let page = tx.create_with_id("Page", &id("p"), fields(json!({ "title": "T" })))?;
            tx.create_with_id("Shape", &id("s"), fields(json!({ "kind": "rect", "x": 1, "y": 2 })))?;
            tx.create_with_id("Shape", &id("t"), fields(json!({ "kind": "rect", "x": 3, "y": 4 })))?;
            tx.tree_create(&page, "outline", None, &id("s")).map(drop)
        })
        .unwrap();
    let snapshot: serde_json::Value = serde_json::from_slice(&kdm_state.snapshot().unwrap()).unwrap();
    let (lineage, seq) = (snapshot["version"]["lineage"].clone(), snapshot["version"]["seq"].as_u64().unwrap());
    let changes = json!({
        "kdm": 1,
        "docId": kdm_state.doc_id().to_string(),
        "lineage": lineage,
        "after": { "seq": seq, "actor": null },
        "changes": [{
            "seq": seq + 1,
            "actor": "0000000000000009",
            "origin": ["person", "user:other", null, 1],
            "ops": [
                { "op": "treeCreate", "id": "p", "field": "outline", "node": "gone", "parent": null, "index": 0 },
                { "op": "treeCreate", "id": "p", "field": "outline", "node": "t", "parent": "gone", "index": 0 }
            ]
        }]
    });
    let before = (kdm_state.version(), kdm_state.state_json().unwrap());
    let error = kdm_state.import_changes(changes.to_string().as_bytes()).unwrap_err();
    assert!(matches!(error, KdmError::Stale(ref reason) if reason.contains("`gone` does not exist")), "{error:?}");
    assert_eq!((kdm_state.version(), kdm_state.state_json().unwrap()), before, "a refused import changed the document");
    (kdm_state, id("p"))
}

#[test]
fn an_import_placing_a_node_without_an_object_is_refused_and_the_tree_reads_as_before() {
    let (kdm_state, page) = page_refusing_an_objectless_node();
    let entries = kdm_state.tree(&page, "outline").unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].object.as_str(), "s");
    assert_eq!(entries[0].parent, None);
    let state = kdm_state.state_json().unwrap();
    assert_eq!(state["objects"]["p"]["outline"], json!([{ "children": [], "object": "s" }]));
    // Saved, the file holds the one node and reads back.
    let saved = String::from_utf8(kdm_state.content_snapshot().unwrap()).unwrap();
    assert!(saved.contains("\"outline\":[[0,\"s\"]]"), "{saved}");
    let read = KdmState::load(schema(), saved.as_bytes(), ActorId::from_u64(2).unwrap()).unwrap();
    assert_eq!(read.state_json().unwrap(), state);
}

#[test]
fn content_whose_tree_names_no_object_is_refused() {
    let content = format!(
        "{{\"kdm\":1,\"kit\":\"kit.test\",\"docId\":\"{}\",\"schemaVersion\":1,\"objects\":{{\n\
         \"p\":{{\"$type\":\"Page\",\"outline\":[[0,\"gone\"],[1,\"t\"],[0,\"s\"]],\"title\":\"T\"}},\n\
         \"s\":{{\"$type\":\"Shape\",\"kind\":\"rect\",\"x\":1,\"y\":2}},\n\
         \"t\":{{\"$type\":\"Shape\",\"kind\":\"rect\",\"x\":3,\"y\":4}}\n}}}}\n",
        DocId::new()
    );
    let error = KdmState::load(schema(), content.as_bytes(), ActorId::from_u64(2).unwrap()).err().unwrap();
    assert!(matches!(error, KdmError::Encoding(_)), "{error:?}");
}

#[test]
fn a_text_deletion_past_the_largest_index_is_out_of_range() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "abc")).unwrap();
    let error = kdm_state.transact(&person(), |tx| tx.text_delete(&shape, "label", 1, usize::MAX)).unwrap_err();
    assert_eq!(error, KdmError::OutOfRange { index: 1, len: 3 });
    assert_eq!(kdm_state.text(&shape, "label").unwrap(), "abc");
}

#[test]
fn documents_record_the_kdm_version_next_to_the_schema_version() {
    let state = kdm_state().state_json().unwrap();
    assert_eq!(state["meta"]["kdm"], json!(1));
    assert_eq!(state["meta"]["schemaVersion"], json!(1));
}

#[test]
fn load_refuses_another_kdm_version_and_a_newer_schema() {
    assert!(KdmState::load(schema(), &common::raw_snapshot(1, 1), ActorId::random()).is_ok());
    assert!(matches!(KdmState::load(schema(), &common::raw_snapshot(2, 1), ActorId::random()), Err(KdmError::Schema(_))));
    let newer = KdmState::create(common::schema_v2(), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let error = KdmState::load(schema(), &newer.snapshot().unwrap(), ActorId::random()).err().unwrap();
    assert_eq!(error, KdmError::NewerSchema { found: 2, reads: 1 });
    assert!(error.to_string().contains("schema version 2"), "{error}");
    assert!(KdmState::load(common::schema_v2(), &kdm_state().snapshot().unwrap(), ActorId::random()).is_ok());
}

#[test]
fn reads_tolerate_types_and_fields_from_other_schema_versions() {
    let mut old = kdm_state();
    let (_, shape) = page_with_shape(&mut old);
    let mut new = KdmState::load(common::schema_v2(), &old.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    // An object written before `caption` existed reads it as empty, and writing it makes it
    // (plan 2026-11-24, section 1.1: a container field exists once something is written to it).
    assert_eq!(new.text(&shape, "caption").unwrap(), "");
    assert_eq!(new.state_json().unwrap()["objects"][shape.as_str()]["caption"], json!(""));
    assert_eq!(new.transact(&person(), |tx| tx.text_len(&shape, "caption")).unwrap(), 0);
    new.transact(&person(), |tx| tx.text_insert(&shape, "caption", 0, "x")).unwrap();
    assert_eq!(new.text(&shape, "caption").unwrap(), "x");
    // A type the older schema does not declare reads as its type only.
    let note = new.transact(&person(), |tx| tx.create("Note", fields(json!({ "body": "hi" })))).unwrap();
    let bytes = new.export_changes(&old.version()).unwrap();
    old.import_changes(&bytes).unwrap();
    assert_eq!(old.state_json().unwrap()["objects"][note.as_str()], json!({ "$type": "Note" }));
    old.state_hash().unwrap();
}

#[test]
fn malformed_bytes_are_encoding_errors() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let snapshot = kdm_state.snapshot().unwrap();
    assert!(snapshot.starts_with(b"{\"kdm\":1,"));
    let truncated = snapshot[..10].to_vec();
    let text = String::from_utf8(snapshot.clone()).unwrap();
    let no_objects = text.replacen("\"objects\":{", "\"objectz\":{", 1).into_bytes();
    let bad_object = format!("{{\"kdm\":1,\"kit\":\"kit.test\",\"docId\":\"{}\",\"version\":{{\"lineage\":\"0193a5c4-0000-7000-8000-0000000000ff\",\"seq\":9}},\"schemaVersion\":1,\"objects\":{{\"x\":5}}}}", kdm_state.doc_id()).into_bytes();
    for bytes in [b"garbage".to_vec(), Vec::new(), truncated, b"[]".to_vec(), no_objects, bad_object] {
        assert!(matches!(KdmState::load(schema(), &bytes, ActorId::random()), Err(KdmError::Encoding(_))), "{}", String::from_utf8_lossy(&bytes));
        let before = kdm_state.version();
        assert!(matches!(kdm_state.import_changes(&bytes), Err(KdmError::Encoding(_))), "{}", String::from_utf8_lossy(&bytes));
        assert_eq!(kdm_state.version(), before);
    }
    assert!(kdm_state.exists(&shape));
}

#[test]
fn importing_another_documents_changes_fails_and_changes_nothing() {
    let mut first = kdm_state();
    page_with_shape(&mut first);
    let mut second = kdm_state();
    let (_, other_shape) = page_with_shape(&mut second);
    let before = (first.version(), first.state_hash().unwrap());
    let error = first.import_changes(&second.export_changes(&kition_kdm::Version::empty()).unwrap()).unwrap_err();
    assert!(matches!(error, KdmError::WrongDocument { .. }), "{error:?}");
    assert_eq!((first.version(), first.state_hash().unwrap()), before);
    assert!(!first.exists(&other_shape));
}

#[test]
fn references_lists_and_trees_refuse_an_existing_target_of_another_type() {
    let schema = std::sync::Arc::new(
        kition_kdm::Schema::parse(
            r#"{"kdm":1,"kit":"kit.of","schemaVersion":1,"root":"A","types":{
                "A":{"fields":{"r":{"kind":"ref","of":"B","optional":true},"l":{"kind":"list","of":"B"},"t":{"kind":"tree","of":"B"}}},
                "B":{"fields":{}}}}"#,
        )
        .unwrap(),
    );
    let mut kdm_state = KdmState::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let (a, b, other) = kdm_state
        .transact(&person(), |tx| {
            let b = tx.create("B", fields(json!({})))?;
            let other = tx.create("A", fields(json!({})))?;
            let a = tx.create("A", fields(json!({ "r": b.as_str() })))?;
            Ok((a, b, other))
        })
        .unwrap();
    let wrong = |error: KdmError| matches!(error, KdmError::InvalidValue { .. });
    assert!(wrong(kdm_state.transact(&person(), |tx| tx.set(&a, "r", json!(other.as_str()))).unwrap_err()));
    assert!(wrong(kdm_state.transact(&person(), |tx| tx.create("A", fields(json!({ "r": other.as_str() })))).unwrap_err()));
    assert!(wrong(kdm_state.transact(&person(), |tx| tx.list_insert(&a, "l", 0, &other)).unwrap_err()));
    assert!(wrong(kdm_state.transact(&person(), |tx| tx.tree_create(&a, "t", None, &other)).unwrap_err()));
    // An object created earlier in the same transaction is checked too.
    assert!(wrong(
        kdm_state
            .transact(&person(), |tx| {
                let fresh = tx.create("A", fields(json!({})))?;
                tx.list_insert(&a, "l", 0, &fresh)
            })
            .unwrap_err()
    ));
    // Matching and missing targets of references and lists are accepted: a dangling reference is
    // a validation state. A tree node names a live object, so a missing one is refused.
    let missing = kition_kdm::ObjectId::new();
    kdm_state
        .transact(&person(), |tx| {
            tx.set(&a, "r", json!(missing.as_str()))?;
            tx.list_insert(&a, "l", 0, &b)?;
            tx.list_insert(&a, "l", 1, &missing)?;
            tx.tree_create(&a, "t", None, &b)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(kdm_state.list(&a, "l").unwrap(), vec![b.clone(), missing.clone()]);
    let error = kdm_state.transact(&person(), |tx| tx.tree_create(&a, "t", None, &missing)).unwrap_err();
    assert!(matches!(error, KdmError::NotFound(ref found) if found == missing.as_str()), "{error:?}");
    assert_eq!(kdm_state.tree(&a, "t").unwrap().into_iter().map(|entry| entry.object).collect::<Vec<_>>(), vec![b]);
}

/// A page whose `shapes` list holds a shape id and a number: content written by hand, as no KDM
/// operation can produce it.
fn page_with_a_corrupt_list() -> Vec<u8> {
    format!(
        "{{\"kdm\":1,\"kit\":\"kit.test\",\"docId\":\"{}\",\"schemaVersion\":1,\"objects\":{{\n\
         \"p\":{{\"$type\":\"Page\",\"shapes\":[\"s\",5],\"title\":\"T\"}},\n\
         \"s\":{{\"$type\":\"Shape\",\"kind\":\"rect\",\"x\":1,\"y\":2}}\n}}}}\n",
        DocId::new()
    )
    .into_bytes()
}

/// A list item that is not an object id is refused when the content is read: no read or index
/// ever disagrees with the list.
#[test]
fn content_whose_list_holds_an_item_that_is_not_an_id_is_refused_at_load() {
    let error = KdmState::load(schema(), &page_with_a_corrupt_list(), ActorId::from_u64(2).unwrap()).err().unwrap();
    assert!(matches!(error, KdmError::Encoding(_)), "{error:?}");
}

/// Random list edits in one transaction against a plain vector model, reading the items in the
/// middle of the transaction (`observe`) or never; the KDM state must end where the model does.
fn list_edits_match_a_model(observe: bool) {
    for seed in 0..20 {
        let mut kdm_state = kdm_state();
        let (page, _) = page_with_shape(&mut kdm_state);
        let mut rng = kition_kdm::testing::Rng::new(seed);
        let model = kdm_state
            .transact(&person(), |tx| {
                let mut model = tx.list_items(&page, "shapes")?;
                for _ in 0..60 {
                    let len = model.len();
                    match rng.below(3) {
                        0 => {
                            let shape = tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
                            let at = rng.below(len + 1);
                            tx.list_insert(&page, "shapes", at, &shape)?;
                            model.insert(at, shape);
                        }
                        1 if len > 0 => {
                            let (from, to) = (rng.below(len), rng.below(len));
                            tx.list_move(&page, "shapes", from, to)?;
                            let item = model.remove(from);
                            model.insert(to, item);
                        }
                        _ if len > 0 => {
                            let at = rng.below(len);
                            tx.list_remove(&page, "shapes", at)?;
                            model.remove(at);
                        }
                        _ => {}
                    }
                    if observe && rng.below(3) == 0 {
                        assert_eq!(tx.list_items(&page, "shapes")?, model, "seed {seed}");
                    }
                    assert!(tx.list_insert(&page, "shapes", model.len() + 1, &page).is_err());
                }
                Ok(model)
            })
            .unwrap();
        assert_eq!(kdm_state.list(&page, "shapes").unwrap(), model, "seed {seed}");
    }
}

#[test]
fn list_edits_read_back_mid_transaction_match_a_vector_model() {
    list_edits_match_a_model(true);
}

#[test]
fn list_edits_never_read_back_match_a_vector_model() {
    list_edits_match_a_model(false);
}

#[test]
fn tree_cycle_checks_see_earlier_moves_of_the_same_transaction() {
    let mut kdm_state = kdm_state();
    let (page, _) = page_with_shape(&mut kdm_state);
    let nodes = shapes(&mut kdm_state, 4);
    let (a, b, c) = kdm_state
        .transact(&person(), |tx| {
            let a = tx.tree_create(&page, "outline", None, &nodes[0])?;
            let b = tx.tree_create(&page, "outline", Some(&a), &nodes[1])?;
            let c = tx.tree_create(&page, "outline", Some(&b), &nodes[2])?;
            Ok((a, b, c))
        })
        .unwrap();
    kdm_state
        .transact(&person(), |tx| {
            // In the committed tree `a` is an ancestor of `c`; after this move it no longer is.
            tx.tree_move(&page, "outline", &c, None)?;
            tx.tree_move(&page, "outline", &a, Some(&c))?;
            assert_eq!(tx.tree_move(&page, "outline", &c, Some(&b)), Err(KdmError::Cycle));
            let d = tx.tree_create(&page, "outline", Some(&b), &nodes[3])?;
            assert_eq!(tx.tree_move(&page, "outline", &c, Some(&d)), Err(KdmError::Cycle));
            tx.tree_move(&page, "outline", &d, None)
        })
        .unwrap();
    let entries = kdm_state.tree(&page, "outline").unwrap();
    let parent_of = |node: &NodeRef| entries.iter().find(|entry| entry.node == *node).unwrap().parent.clone();
    assert_eq!(parent_of(&c), None);
    assert_eq!(parent_of(&a), Some(c.clone()));
    assert_eq!(parent_of(&b), Some(a));
    assert_eq!(entries.len(), 4);
}

#[test]
fn loading_a_changes_only_export_says_it_is_not_a_snapshot() {
    let mut kdm_state = kdm_state();
    let since = kdm_state.version();
    page_with_shape(&mut kdm_state);
    let error = KdmState::load(schema(), &kdm_state.export_changes(&since).unwrap(), ActorId::random()).err().unwrap();
    assert!(matches!(&error, KdmError::Encoding(message) if message.contains("not a snapshot")), "{error:?}");
}

#[test]
fn map_values_refuse_integers_beyond_the_exact_range() {
    let schema = std::sync::Arc::new(
        kition_kdm::Schema::parse(r#"{"kdm":1,"kit":"kit.map","schemaVersion":1,"root":"S","types":{"S":{"fields":{"cells":{"kind":"map"}}}}}"#)
            .unwrap(),
    );
    let mut kdm_state = KdmState::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let sheet = kdm_state.transact(&person(), |tx| tx.create("S", fields(json!({})))).unwrap();
    let before = kdm_state.version();
    for bad in [json!(9_007_199_254_740_993_i64), json!({ "v": [u64::MAX] })] {
        let error = kdm_state.transact(&person(), |tx| tx.map_set(&sheet, "cells", "a", bad.clone())).unwrap_err();
        assert!(matches!(error, KdmError::InvalidValue { .. }), "{bad}: {error:?}");
    }
    assert_eq!(kdm_state.version(), before);
    kdm_state.transact(&person(), |tx| tx.map_set(&sheet, "cells", "a", json!({ "v": 9_007_199_254_740_992_i64, "w": 1e16 }))).unwrap();
    assert_eq!(kdm_state.map_get(&sheet, "cells", "a").unwrap(), json!({ "v": 9_007_199_254_740_992_i64, "w": 1e16 }));
}

/// The TypeScript engine loses a `__proto__` key inside a value on read, so no implementation
/// writes one. A map key named `__proto__` is read key by key, so it is kept, as in TypeScript.
#[test]
fn values_refuse_proto_keys_at_any_depth() {
    let schema = std::sync::Arc::new(
        kition_kdm::Schema::parse(r#"{"kdm":1,"kit":"kit.map","schemaVersion":1,"root":"S","types":{"S":{"fields":{"cells":{"kind":"map"}}}}}"#)
            .unwrap(),
    );
    let mut cells = KdmState::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let sheet = cells.transact(&person(), |tx| tx.create("S", fields(json!({})))).unwrap();
    let before = cells.version();
    for bad in [json!({ "__proto__": 1 }), json!([1, { "a": { "__proto__": null } }])] {
        let error = cells.transact(&person(), |tx| tx.map_set(&sheet, "cells", "a", bad.clone())).unwrap_err();
        assert!(matches!(error, KdmError::InvalidValue { .. }), "{bad}: {error:?}");
    }
    assert_eq!(cells.version(), before);
    cells.transact(&person(), |tx| tx.map_set(&sheet, "cells", "__proto__", json!({ "a": 1 }))).unwrap();
    assert_eq!(cells.map_get(&sheet, "cells", "__proto__").unwrap(), json!({ "a": 1 }));

    let mut doc = kdm_state();
    let (_, shape) = page_with_shape(&mut doc);
    let before = doc.version();
    for (field, bad) in [
        ("transform", json!({ "a": [{ "__proto__": 1 }] })),
        (
            "image",
            json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "x/y", "size": 1, "__proto__": {} }),
        ),
    ] {
        let error = doc.transact(&person(), |tx| tx.set(&shape, field, bad.clone())).unwrap_err();
        assert!(matches!(error, KdmError::InvalidValue { .. }), "{bad}: {error:?}");
        let created =
            doc.transact(&person(), |tx| tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0, field: bad.clone() })))).unwrap_err();
        assert!(matches!(created, KdmError::InvalidValue { .. }), "{bad}: {created:?}");
    }
    assert_eq!(doc.version(), before);
}

/// The canonical text of numbers, shared with the TypeScript `canonicalText` (its test pins the
/// same strings): `serde_json`'s shortest round-trip form, whole doubles within ±2^53 as integers.
#[test]
fn canonical_state_writes_numbers_as_every_implementation_does() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let values =
        json!([1e16, 9.1e15, -0.0, 1e-6, 0.00001, 1.5e300, 0.1 + 0.2, 12.5, 9_007_199_254_740_992_i64, 1e-7, 1.25e-5, 123e18, -1e16, 5e-324]);
    kdm_state.transact(&person(), |tx| tx.set(&shape, "transform", values)).unwrap();
    let expected =
        "[1e+16,9100000000000000.0,0,1e-6,0.00001,1.5e+300,0.30000000000000004,12.5,9007199254740992,1e-7,0.0000125,1.23e+20,-1e+16,5e-324]";
    assert!(kdm_state.state_json().unwrap().to_string().contains(&format!(r#""transform":{expected}"#)), "{}", kdm_state.state_json().unwrap());
}

#[test]
fn creates_an_object_under_a_caller_id_and_refuses_a_taken_or_malformed_one() {
    let mut kdm_state = kdm_state();
    let main = ObjectId::from_string("page:main");
    let id = kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &main, fields(json!({ "title": "A" })))).unwrap();
    assert_eq!(id, main);
    assert_eq!(kdm_state.get(&main, "title").unwrap(), json!("A"));
    let before = kdm_state.version();
    let error = kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &main, fields(json!({ "title": "B" })))).unwrap_err();
    assert_eq!(error.to_string(), "field `$id` of `Page` cannot be `page:main`: that object id is taken");
    let bad = ObjectId::from_string("bad id!");
    let error = kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &bad, fields(json!({ "title": "B" })))).unwrap_err();
    assert_eq!(error.to_string(), "field `$id` of `Page` cannot be `bad id!`: an object id matches `[A-Za-z0-9][A-Za-z0-9:_-]{0,127}`");
    assert_eq!(kdm_state.version(), before);
}

#[test]
fn refuses_the_same_caller_id_twice_in_one_transaction() {
    let mut kdm_state = kdm_state();
    let p1 = ObjectId::from_string("p1");
    let error = kdm_state
        .transact(&person(), |tx| {
            tx.create_with_id("Page", &p1, fields(json!({ "title": "A" })))?;
            tx.create_with_id("Page", &p1, fields(json!({ "title": "B" })))
        })
        .unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { .. }));
    assert!(!kdm_state.exists(&p1));
}

#[test]
fn caller_ids_follow_the_pattern_and_stay_taken_after_a_delete_in_the_transaction() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let long = "a".repeat(129);
    for bad in ["", "-a", ":a", "a b", "a/b", "é", long.as_str()] {
        let id = ObjectId::from_string(bad);
        let error = kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &id, fields(json!({ "title": "A" })))).unwrap_err();
        assert!(matches!(error, KdmError::InvalidValue { .. }), "{bad:?}");
    }
    let longest = "a".repeat(128);
    for good in ["a", "0", "A:b_c-d", longest.as_str()] {
        let id = ObjectId::from_string(good);
        assert_eq!(kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &id, fields(json!({ "title": "A" })))).unwrap(), id);
    }
    let error = kdm_state
        .transact(&person(), |tx| {
            tx.delete(&shape)?;
            tx.create_with_id("Shape", &shape, fields(json!({ "kind": "rect", "x": 1, "y": 2 })))
        })
        .unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { .. }));
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(10));
    let id = ObjectId::from_string("p2");
    let error = kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &id, fields(json!({})))).unwrap_err();
    assert!(matches!(error, KdmError::InvalidValue { field, .. } if field == "title"));
}

#[test]
fn a_caller_id_that_is_a_uuid_is_taken_only_in_lowercase_hyphenated_form() {
    let mut kdm_state = kdm_state();
    let before = kdm_state.version();
    for bad in ["0193A5C4-0000-7000-8000-0000000000B1", "0193a5c40000700080000000000000b1", "urn:uuid:0193a5c4-0000-7000-8000-0000000000b1"] {
        let id = ObjectId::from_string(bad);
        let error = kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &id, fields(json!({ "title": "A" })))).unwrap_err();
        assert!(matches!(error, KdmError::InvalidValue { ref field, .. } if field == "$id"), "{bad}: {error:?}");
    }
    assert_eq!(kdm_state.version(), before);
    let good = ObjectId::from_string("0193a5c4-0000-7000-8000-0000000000b1");
    assert_eq!(kdm_state.transact(&person(), |tx| tx.create_with_id("Page", &good, fields(json!({ "title": "A" })))).unwrap(), good);
    // What it wrote loads back.
    KdmState::load(schema(), &kdm_state.content_snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
}

/// `levels` arrays nested in each other, built without recursion.
fn nested(levels: usize) -> serde_json::Value {
    let mut value = json!([]);
    for _ in 1..levels {
        value = json!([value]);
    }
    value
}

#[test]
fn a_value_nested_deeper_than_a_change_carries_is_refused() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.transact(&person(), |tx| tx.set(&shape, "transform", nested(118))).unwrap();
    // Its change imports, and its content loads.
    let mut other = KdmState::load(schema(), &kdm_state.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    let start = other.version();
    other.transact(&person(), |tx| tx.set(&shape, "transform", nested(118))).unwrap();
    other.transact(&person(), |tx| tx.delete(&shape)).unwrap();
    kdm_state.import_changes(&other.export_changes(&start).unwrap()).unwrap();
    KdmState::load(schema(), &other.content_snapshot().unwrap(), ActorId::from_u64(3).unwrap()).unwrap();
    let before = kdm_state.version();
    let shape_with = |transform: serde_json::Value| fields(json!({ "kind": "rect", "x": 0, "y": 0, "transform": transform }));
    for (what, result) in [
        ("create", kdm_state.transact(&person(), |tx| tx.create("Shape", shape_with(nested(119))).map(drop))),
        (
            "set",
            kdm_state.transact(&person(), |tx| {
                let shape = tx.create("Shape", shape_with(json!(1)))?;
                tx.set(&shape, "transform", nested(119))
            }),
        ),
        (
            "map set",
            kdm_state.transact(&person(), |tx| {
                let sheet = tx.create("Sheet", fields(json!({})))?;
                tx.map_set(&sheet, "cells", "a", nested(119))
            }),
        ),
        ("far deeper", kdm_state.transact(&person(), |tx| tx.create("Shape", shape_with(nested(1_000))).map(drop))),
    ] {
        assert!(matches!(result, Err(KdmError::InvalidValue { .. })), "{what}: {result:?}");
    }
    assert_eq!(kdm_state.version(), before);
}

#[test]
fn reports_undo_availability() {
    let mut kdm_state = kdm_state();
    assert!(!kdm_state.can_undo());
    assert!(!kdm_state.can_redo());
    page_with_shape(&mut kdm_state);
    assert!(kdm_state.can_undo());
    kdm_state.undo().unwrap();
    assert!(!kdm_state.can_undo());
    assert!(kdm_state.can_redo());
    kdm_state.redo().unwrap();
    assert!(!kdm_state.can_redo());
}

#[test]
fn system_transactions_are_not_undo_steps() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.undo().unwrap();
    assert!(!kdm_state.can_undo());
    let repaired = kdm_state
        .transact(&Origin::system("repair"), |tx| {
            let page = tx.create("Page", fields(json!({ "title": "Two" })))?;
            let made = tx.create("Shape", fields(json!({ "kind": "rect", "x": 1, "y": 2 })))?;
            tx.list_insert(&page, "shapes", 0, &made)?;
            Ok(made)
        })
        .unwrap();
    assert!(!kdm_state.can_undo());
    assert!(!kdm_state.exists(&shape));

    kdm_state.transact(&person(), |tx| tx.set(&repaired, "x", json!(5))).unwrap();
    kdm_state.transact(&Origin::system("migrate"), |tx| tx.set(&repaired, "y", json!(9))).unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&repaired, "x").unwrap(), json!(1));
    assert_eq!(kdm_state.get(&repaired, "y").unwrap(), json!(9));
    assert!(!kdm_state.can_undo());
}

#[test]
fn import_transactions_are_not_undo_steps() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let imported = Origin::new(kition_kdm::OriginKind::Import, "file");
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(5))).unwrap();
    kdm_state.transact(&imported, |tx| tx.set(&shape, "y", json!(9))).unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(10));
    assert_eq!(kdm_state.get(&shape, "y").unwrap(), json!(9));
    // The only step left is the person's creation of the shape; the import is never one.
    assert!(kdm_state.undo().unwrap().is_done());
    assert!(!kdm_state.exists(&shape));
    assert!(!kdm_state.can_undo());
}

#[test]
fn undoes_a_group_of_transactions_as_one_step() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.begin_undo_group().unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(1))).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "y", json!(2))).unwrap();
    kdm_state.end_undo_group();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(10));
    assert_eq!(kdm_state.get(&shape, "y").unwrap(), json!(20));
    kdm_state.begin_undo_group().unwrap();
    let error = kdm_state.begin_undo_group().unwrap_err();
    assert_eq!(error.to_string(), "field `group` of `$undo` is already open");
    kdm_state.end_undo_group();
    kdm_state.end_undo_group();
    kdm_state.begin_undo_group().unwrap();
    kdm_state.end_undo_group();
}

#[test]
fn undo_while_grouping_ends_the_group_and_reverts_it_as_one_step() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.begin_undo_group().unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(1))).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "y", json!(2))).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "fill", json!("#000"))).unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    let state = [kdm_state.get(&shape, "x").unwrap(), kdm_state.get(&shape, "y").unwrap(), kdm_state.get(&shape, "fill").unwrap()];
    assert_eq!(state, [json!(10), json!(20), json!(null)]);
    kdm_state.begin_undo_group().unwrap();
    kdm_state.end_undo_group();
    assert!(kdm_state.exists(&shape));
}

#[test]
fn redo_while_grouping_ends_the_group_first() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(1))).unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    kdm_state.begin_undo_group().unwrap();
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(1));
    kdm_state.transact(&person(), |tx| tx.set(&shape, "y", json!(2))).unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!([kdm_state.get(&shape, "x").unwrap(), kdm_state.get(&shape, "y").unwrap()], [json!(1), json!(20)]);
    kdm_state.begin_undo_group().unwrap();
    kdm_state.end_undo_group();
}

#[test]
fn an_import_that_changes_what_the_group_changed_keeps_the_group_one_undo_step() {
    // Rule M12b.
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let mut other = KdmState::load(schema(), &kdm_state.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    kdm_state.begin_undo_group().unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(1))).unwrap();
    other.import_changes(&kdm_state.export_changes(&other.version()).unwrap()).unwrap();
    let since = other.version();
    other.transact(&person(), |tx| tx.set(&shape, "fill", json!("#111"))).unwrap();
    kdm_state.import_changes(&other.export_changes(&since).unwrap()).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "y", json!(2))).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "kind", json!("ellipse"))).unwrap();
    kdm_state.end_undo_group();
    let state = |kdm_state: &KdmState| ["x", "y", "kind", "fill"].map(|field| kdm_state.get(&shape, field).unwrap());
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(state(&kdm_state), [json!(10), json!(20), json!("rect"), json!("#111")]);
    // Redo puts the whole group back as one step too, keeping the other KDM state's change.
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(state(&kdm_state), [json!(1), json!(2), json!("ellipse"), json!("#111")]);
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(state(&kdm_state), [json!(10), json!(20), json!("rect"), json!("#111")]);
    kdm_state.begin_undo_group().unwrap();
    kdm_state.end_undo_group();
}

#[test]
fn two_undo_groups_split_by_imports_stay_two_steps() {
    // Rule M12b: runs are per group; an import inside one never joins it to the next.
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let mut other = KdmState::load(schema(), &kdm_state.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    kdm_state.begin_undo_group().unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(1))).unwrap();
    other.import_changes(&kdm_state.export_changes(&other.version()).unwrap()).unwrap();
    let since = other.version();
    other.transact(&person(), |tx| tx.set(&shape, "fill", json!("#222"))).unwrap();
    kdm_state.import_changes(&other.export_changes(&since).unwrap()).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(2))).unwrap();
    kdm_state.end_undo_group();
    kdm_state.begin_undo_group().unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "y", json!(5))).unwrap();
    kdm_state.end_undo_group();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!([kdm_state.get(&shape, "x").unwrap(), kdm_state.get(&shape, "y").unwrap()], [json!(2), json!(20)]);
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!([kdm_state.get(&shape, "x").unwrap(), kdm_state.get(&shape, "fill").unwrap()], [json!(10), json!("#222")]);
}

#[test]
fn an_import_that_leaves_the_group_alone_keeps_the_group_one_undo_step() {
    let mut kdm_state = kdm_state();
    let (_, shape) = page_with_shape(&mut kdm_state);
    let mut other = KdmState::load(schema(), &kdm_state.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    kdm_state.begin_undo_group().unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "x", json!(1))).unwrap();
    other.import_changes(&kdm_state.export_changes(&other.version()).unwrap()).unwrap();
    let since = other.version();
    let page = other.transact(&person(), |tx| tx.create("Page", fields(json!({ "title": "Theirs" })))).unwrap();
    kdm_state.import_changes(&other.export_changes(&since).unwrap()).unwrap();
    kdm_state.transact(&person(), |tx| tx.set(&shape, "y", json!(2))).unwrap();
    kdm_state.end_undo_group();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!([kdm_state.get(&shape, "x").unwrap(), kdm_state.get(&shape, "y").unwrap()], [json!(10), json!(20)]);
    assert!(kdm_state.exists(&page));
    kdm_state.begin_undo_group().unwrap();
    kdm_state.end_undo_group();
}
