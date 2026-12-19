// Copied from kition-sdk crates/kition-kdm/tests/touched_objects.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
mod common;

use common::{fields, page_with_shape, person, schema};
use kition_kdm::{ActorId, DocId, KdmState, ObjectId, UndoScope};
use serde_json::json;
use std::collections::BTreeSet;

fn ids(items: &[&ObjectId]) -> BTreeSet<ObjectId> {
    items.iter().map(|id| (*id).clone()).collect()
}

#[test]
fn ordered_batches_identify_objects_and_placements_on_a_private_fork() {
    let mut base = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
    let (page, a) = page_with_shape(&mut base);
    let (b, sheet) = base
        .transact(&person(), |tx| {
            let b = tx.create("Shape", fields(json!({"kind":"ellipse","x":1,"y":1})))?;
            tx.list_insert(&page, "shapes", 1, &b)?;
            Ok((b, tx.create("Sheet", fields(json!({})))?))
        })
        .unwrap();
    let snapshot = base.snapshot().unwrap();
    let undo = base.undo_depth(UndoScope::Person);
    let mut writer = base.fork(ActorId::random()).unwrap();
    let mut batches = Vec::new();
    let mut start = writer.version();
    let mut capture = |writer: &KdmState| {
        batches.push(writer.export_changes(&start).unwrap());
        start = writer.version();
    };
    writer.transact(&person(), |tx| tx.list_move(&page, "shapes", 0, 1)).unwrap();
    capture(&writer);
    let node = writer.transact(&person(), |tx| tx.tree_create(&page, "outline", None, &b)).unwrap();
    capture(&writer);
    writer.transact(&person(), |tx| tx.list_remove(&page, "shapes", 1)).unwrap();
    capture(&writer);
    writer.transact(&person(), |tx| tx.tree_delete(&page, "outline", &node)).unwrap();
    capture(&writer);
    writer.transact(&person(), |tx| tx.text_insert(&a, "label", 0, "hello")).unwrap();
    capture(&writer);
    writer
        .transact(&person(), |tx| {
            tx.set(&page, "title", json!("new"))?;
            tx.map_set(&sheet, "cells", "A1", json!(42))
        })
        .unwrap();
    capture(&writer);
    let new = writer.transact(&person(), |tx| tx.create("Sheet", fields(json!({})))).unwrap();
    capture(&writer);
    writer.transact(&person(), |tx| tx.delete(&new)).unwrap();
    capture(&writer);
    let temporary = writer.transact(&person(), |tx| tx.create("Sheet", fields(json!({})))).unwrap();
    writer.transact(&person(), |tx| tx.delete(&temporary)).unwrap();
    capture(&writer);
    capture(&writer);
    let expected = vec![
        ids(&[&page, &a]),
        ids(&[&page, &b]),
        ids(&[&page, &a]),
        ids(&[&page, &b]),
        ids(&[&a]),
        ids(&[&sheet, &page]),
        ids(&[&new]),
        ids(&[&new]),
        ids(&[]),
        ids(&[]),
    ];
    assert_eq!(base.touched_objects(&batches).unwrap(), expected);
    assert!(base.touched_objects(&batches[1..]).is_err());
    batches.push(snapshot.clone());
    assert!(base.touched_objects(&batches).is_err());
    assert_eq!(base.undo_depth(UndoScope::Person), undo);
    assert_eq!(base.snapshot().unwrap(), snapshot);
}

#[test]
fn reports_children_of_owned_refs_and_maps_but_ignores_unrelated_ids() {
    let mut def: serde_json::Value = serde_json::from_str(include_str!("fixtures/test-schema.json")).unwrap();
    let page = &mut def["types"]["Page"]["fields"];
    page["lead"] = json!({"kind":"ref","owns":true,"of":"Shape","optional":true});
    page["link"] = json!({"kind":"ref","of":"Shape","optional":true});
    page["cells"] = json!({"kind":"map","owns":true});
    let schema = kition_kdm::Schema::parse(&def.to_string()).unwrap();
    let mut base = KdmState::create(schema.into(), DocId::new(), ActorId::random()).unwrap();
    let (page, a) = page_with_shape(&mut base);
    let (b, c) = base
        .transact(&person(), |tx| {
            let b = tx.create("Shape", fields(json!({"kind":"rect","x":0,"y":0})))?;
            let c = tx.create("Shape", fields(json!({"kind":"rect","x":0,"y":0})))?;
            tx.set(&page, "lead", json!(a.as_str()))?;
            Ok((b, c))
        })
        .unwrap();
    let mut writer = base.fork(ActorId::random()).unwrap();
    writer
        .transact(&person(), |tx| {
            tx.set(&page, "link", json!(c.as_str()))?;
            tx.set(&page, "lead", json!(b.as_str()))
        })
        .unwrap();
    let first = writer.export_changes(&base.version()).unwrap();
    let next = writer.version();
    writer.transact(&person(), |tx| tx.map_set(&page, "cells", "row.1", json!({"body":c.as_str(),"style":"bold"}))).unwrap();
    assert_eq!(base.touched_objects(&[first, writer.export_changes(&next).unwrap()]).unwrap(), [ids(&[&page, &a, &b]), ids(&[&page, &c])]);
}
