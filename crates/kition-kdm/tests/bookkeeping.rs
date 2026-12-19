// Copied from kition-sdk crates/kition-kdm/tests/bookkeeping.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Bookkeeping fields (`KitModel` M4d): a field the kit keeps for its own records, such as the
//! `updatedAt` time a kit stamps on every write, is stored, synced, undone and saved like any
//! other field, but change sets leave it out. A write that also stamps it answers the change set
//! of the write without the stamp, a created object's values omit it, and an object whose only
//! change is a stamp is not reported (case sdk.model.bookkeeping/change-sets).

mod common;

use std::sync::Arc;

use common::fields;
use kition_kdm::diff::diff_states;
use kition_kdm::{ActorId, DocId, KdmError, KdmState, ObjectId, Origin, Schema, batch};
use serde_json::{Value, json};

const EARLIER: &str = "2026-12-01T00:00:00Z";
const LATER: &str = "2026-12-06T10:00:00Z";

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::parse(
            &json!({
                "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Table",
                "types": {
                    "Table": { "fields": {
                        "rows": { "kind": "list", "of": "Row" },
                        "updatedAt": { "kind": "string", "optional": true, "bookkeeping": true }
                    } },
                    "Row": { "fields": {
                        "n": { "kind": "number" },
                        "name": { "kind": "string", "optional": true },
                        "createdAt": { "kind": "string", "optional": true, "bookkeeping": true },
                        "updatedAt": { "kind": "string", "optional": true, "bookkeeping": true },
                        "stamp": { "kind": "json", "optional": true, "bookkeeping": true }
                    } }
                }
            })
            .to_string(),
        )
        .expect("schema with bookkeeping fields parses"),
    )
}

fn actor(n: u64) -> ActorId {
    ActorId::from_u64(n).expect("actor")
}

fn person() -> Origin {
    Origin::person("user:test")
}

/// A table of `count` rows, each `n = i`, created at [`EARLIER`].
fn table(count: usize) -> (KdmState, ObjectId, Vec<ObjectId>) {
    let (kdm_state, (table, rows)) = KdmState::create_with(schema(), DocId::new(), actor(1), &Origin::system("import"), |tx| {
        let table = tx.create("Table", fields(json!({ "updatedAt": EARLIER })))?;
        let mut rows = Vec::new();
        for i in 0..count {
            let row = tx.create("Row", fields(json!({ "n": i, "name": format!("row {i}"), "createdAt": EARLIER, "updatedAt": EARLIER })))?;
            tx.list_insert(&table, "rows", i, &row)?;
            rows.push(row);
        }
        Ok((table, rows))
    })
    .expect("table");
    (kdm_state, table, rows)
}

/// Adds one to every row's `n`, and stamps each row and the table when `stamp`.
fn add_one(kdm_state: &mut KdmState, table: &ObjectId, rows: &[ObjectId], stamp: bool) {
    kdm_state
        .transact(&person(), |tx| {
            for row in rows {
                let n = tx.get(row, "n")?.as_f64().unwrap_or_default();
                tx.set(row, "n", json!(n + 1.0))?;
                if stamp {
                    tx.set(row, "updatedAt", json!(LATER))?;
                    tx.set(row, "stamp", json!({ "at": LATER, "by": "user:test" }))?;
                }
            }
            if stamp {
                tx.set(table, "updatedAt", json!(LATER))?;
            }
            Ok(())
        })
        .expect("add one");
}

#[test]
fn a_stamped_write_answers_the_change_set_of_the_write_without_the_stamp() {
    let (mut kdm_state, table, rows) = table(200);
    let before = kdm_state.state_json().unwrap();

    let start = kdm_state.version();
    add_one(&mut kdm_state, &table, &rows, false);
    let plain = kdm_state.changes_since(&start).unwrap();
    let plain_state = kdm_state.state_json().unwrap();
    kdm_state.undo().expect("undo");
    assert_eq!(kdm_state.state_json().unwrap(), before);

    let start = kdm_state.version();
    add_one(&mut kdm_state, &table, &rows, true);
    let stamped = kdm_state.changes_since(&start).unwrap();
    let stamped_state = kdm_state.state_json().unwrap();

    assert_eq!(stamped.to_json(), plain.to_json());
    assert_eq!(stamped.to_recorded_json(kdm_state.schema()), plain.to_recorded_json(kdm_state.schema()));
    assert_eq!(stamped.changed.len(), 200);
    assert!(stamped.changed.iter().all(|change| change.fields == ["n"]));

    // The whole-state comparison, a draft's, says the same, `texts` included.
    let schema = kdm_state.schema();
    let plain_diff = diff_states(&before, &plain_state).without_bookkeeping(schema);
    let stamped_diff = diff_states(&before, &stamped_state).without_bookkeeping(schema);
    assert_eq!(stamped_diff.to_recorded_json(schema), plain_diff.to_recorded_json(schema));
    assert!(stamped_diff.texts.iter().all(|text| text.field != "updatedAt"));
    // Its leaf edits, applied first or after, read a path inside a bookkeeping field as the field.
    assert_eq!(
        diff_states(&before, &stamped_state).with_leaf_edits(schema).without_bookkeeping(schema).to_json(),
        diff_states(&before, &stamped_state).without_bookkeeping(schema).with_leaf_edits(schema).to_json()
    );
    // Without the flag the stamps are there: the filter is what takes them out.
    let raw = diff_states(&before, &stamped_state).to_json();
    assert!(raw["changed"].as_array().unwrap().iter().any(|change| change["fields"].as_array().unwrap().contains(&json!("updatedAt"))));

    // The receipt still compacts to one shift of `n` by 1.
    let compact = kition_kdm::footprint::with_footprint(&stamped.to_json(), &|_, _| None);
    assert_eq!(compact, kition_kdm::footprint::with_footprint(&plain.to_json(), &|_, _| None));
}

#[test]
fn created_objects_omit_bookkeeping_fields() {
    let (mut kdm_state, table, _) = table(1);
    let start = kdm_state.version();
    let row = kdm_state
        .transact(&person(), |tx| {
            let row = tx.create("Row", fields(json!({ "n": 7, "createdAt": LATER, "updatedAt": LATER, "stamp": { "at": LATER } })))?;
            tx.list_insert(&table, "rows", 1, &row)?;
            tx.set(&table, "updatedAt", json!(LATER))?;
            Ok(row)
        })
        .unwrap();
    let changes = kdm_state.changes_since(&start).unwrap().to_json();
    let created = &changes["created"][0];
    assert_eq!(created["id"], row.to_string());
    assert_eq!(created["fields"], json!(["n"]));
    assert_eq!(created["values"], json!({ "n": 7 }));
    // The table changed only in its rows (told by the created row) and its stamp.
    assert!(
        changes["changed"].as_array().unwrap().iter().all(|change| change["fields"].as_array().unwrap().iter().all(|field| field != "updatedAt"))
    );
    // The stored object holds them.
    assert_eq!(kdm_state.get(&row, "createdAt").unwrap(), json!(LATER));
}

#[test]
fn an_object_whose_only_change_is_bookkeeping_is_not_reported() {
    let (mut kdm_state, table, rows) = table(3);
    let start = kdm_state.version();
    kdm_state
        .transact(&person(), |tx| {
            tx.set(&rows[1], "updatedAt", json!(LATER))?;
            tx.set(&rows[1], "stamp", json!({ "at": LATER }))?;
            tx.set(&table, "updatedAt", json!(LATER))
        })
        .unwrap();
    assert!(kdm_state.changes_since(&start).unwrap().is_empty());
    assert!(kdm_state.diff_since(&start).unwrap().is_empty());

    // A draft that only stamps compares as no change, and its merge summary says none.
    let base = kdm_state.version();
    let mut draft = kdm_state.fork(actor(2)).unwrap();
    draft.transact(&Origin::agent("agent:test"), |tx| tx.set(&rows[0], "updatedAt", json!(LATER))).unwrap();
    let changes = draft.export_changes(&base).unwrap();
    assert!(kdm_state.compare_changes(&changes).unwrap().is_empty());
    kdm_state.merge_changes(&changes, &Origin::agent("agent:test")).unwrap();
    assert!(kdm_state.diff_since(&base).unwrap().is_empty());
    assert_eq!(kdm_state.get(&rows[0], "updatedAt").unwrap(), json!(LATER));
}

#[test]
fn bookkeeping_fields_are_undone_synced_and_saved() {
    let (mut kdm_state, table, rows) = table(2);
    let start = kdm_state.version();
    let mut follower = kdm_state.fork(actor(3)).unwrap();
    add_one(&mut kdm_state, &table, &rows, true);
    assert_eq!(kdm_state.get(&rows[0], "updatedAt").unwrap(), json!(LATER));

    // Sync: the follower imports the stamp with the write.
    follower.import_changes(&kdm_state.export_changes(&start).unwrap()).unwrap();
    assert_eq!(follower.get(&rows[0], "updatedAt").unwrap(), json!(LATER));
    assert_eq!(follower.get(&table, "updatedAt").unwrap(), json!(LATER));
    assert_eq!(follower.state_json().unwrap(), kdm_state.state_json().unwrap());

    // Saved: the content holds it, and loads with it.
    let saved = KdmState::load(schema(), &kdm_state.content_snapshot().unwrap(), actor(4)).unwrap();
    assert_eq!(saved.get(&rows[1], "updatedAt").unwrap(), json!(LATER));
    assert_eq!(saved.get(&rows[1], "stamp").unwrap(), json!({ "at": LATER, "by": "user:test" }));

    // Undo takes the stamp back with the write, in one step; redo gives it again.
    kdm_state.undo().unwrap();
    assert_eq!(kdm_state.get(&rows[0], "updatedAt").unwrap(), json!(EARLIER));
    assert_eq!(kdm_state.get(&rows[0], "n").unwrap().as_f64(), Some(0.0));
    assert_eq!(kdm_state.get(&table, "updatedAt").unwrap(), json!(EARLIER));
    kdm_state.redo().unwrap();
    assert_eq!(kdm_state.get(&rows[0], "updatedAt").unwrap(), json!(LATER));
    assert_eq!(kdm_state.get(&rows[0], "n").unwrap().as_f64(), Some(1.0));
}

#[test]
fn only_fields_that_hold_a_value_take_bookkeeping_and_describe_tells_it() {
    let with = |field: Value| {
        Schema::parse(
            &json!({ "kdm": 1, "kit": "k", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": { "f": field, "g": { "kind": "list", "of": "A" } } } } })
                .to_string(),
        )
    };
    for kind in ["string", "number", "integer", "boolean", "json", "blob", "text", "map"] {
        assert!(with(json!({ "kind": kind, "bookkeeping": true })).is_ok(), "{kind}");
    }
    assert!(with(json!({ "kind": "ref", "of": "A", "bookkeeping": true })).is_ok());
    for refused in [
        json!({ "kind": "list", "of": "A", "bookkeeping": true }),
        json!({ "kind": "tree", "of": "A", "bookkeeping": true }),
        json!({ "kind": "ref", "of": "A", "owns": true, "bookkeeping": true }),
        json!({ "kind": "map", "owns": true, "bookkeeping": true }),
        json!({ "kind": "string", "bookkeeping": "yes" }),
    ] {
        assert!(matches!(with(refused.clone()), Err(KdmError::Schema(_))), "{refused}");
    }
    let (kdm_state, _, _) = table(0);
    let described = batch::describe(&kdm_state);
    assert_eq!(described["types"]["Row"]["fields"]["updatedAt"]["bookkeeping"], true);
    assert!(described["types"]["Row"]["fields"]["n"].get("bookkeeping").is_none());
    assert!(kdm_state.schema().is_bookkeeping("Row", "stamp.at"));
    assert!(!kdm_state.schema().is_bookkeeping("Row", "n"));
}

/// A map whose every key is one writer's own entry (`perWriter`, M4e): only a map that owns
/// nothing takes it, and `model/describe` tells it on the field.
#[test]
fn only_a_map_that_owns_nothing_is_per_writer_and_describe_tells_it() {
    let with = |field: Value| {
        Schema::parse(
            &json!({ "kdm": 1, "kit": "k", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": { "keys": field } } } }).to_string(),
        )
    };
    let schema = with(json!({ "kind": "map", "perWriter": true, "entries": { "*": { "kind": "integer" } } })).unwrap();
    assert!(schema.field("A", "keys").unwrap().per_writer);
    for refused in [
        json!({ "kind": "map", "owns": true, "perWriter": true }),
        json!({ "kind": "json", "perWriter": true }),
        json!({ "kind": "integer", "perWriter": true }),
        json!({ "kind": "map", "perWriter": "yes" }),
    ] {
        assert!(matches!(with(refused.clone()), Err(KdmError::Schema(_))), "{refused}");
    }
    let kdm_state = KdmState::create_with(Arc::new(schema), DocId::new(), ActorId::from_u64(1).unwrap(), &Origin::system("test"), |tx| {
        tx.create("A", serde_json::Map::new()).map(|_| ())
    })
    .unwrap()
    .0;
    assert_eq!(batch::describe(&kdm_state)["types"]["A"]["fields"]["keys"]["perWriter"], true);
}

/// Two reads of a document whose kit mints new object ids on every read pair their objects by
/// content, and a bookkeeping field is no content (M4d): a replay that stamped its own time is
/// the same document as the original, and only a real field tells two objects apart.
#[test]
fn reads_pair_objects_without_their_bookkeeping_fields() {
    let schema = schema();
    let state = |id: &str, n: u64, at: &str| {
        json!({ "objects": {
            "table": { "$type": "Table", "rows": [], "updatedAt": at },
            id: { "$type": "Row", "n": n, "createdAt": at, "updatedAt": at }
        } })
    };
    let replayed = kition_kdm::reread::diff_paired(&schema, &state("a", 1, EARLIER), &state("b", 1, LATER)).to_json();
    for list in ["created", "changed", "moved", "deleted"] {
        assert!(replayed[list].as_array().is_none_or(Vec::is_empty), "{replayed}");
    }
    let other = kition_kdm::reread::diff_paired(&schema, &state("a", 1, EARLIER), &state("b", 2, LATER)).to_json();
    assert!(["created", "changed", "deleted"].iter().any(|list| other[*list].as_array().is_some_and(|items| !items.is_empty())), "{other}");
}
