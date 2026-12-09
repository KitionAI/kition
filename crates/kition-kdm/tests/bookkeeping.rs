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
use kition_kdm::{ActorId, DocId, KdmError, ObjectId, Origin, Replica, Schema, batch};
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
fn table(count: usize) -> (Replica, ObjectId, Vec<ObjectId>) {
    let (replica, (table, rows)) = Replica::create_with(schema(), DocId::new(), actor(1), &Origin::system("import"), |tx| {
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
    (replica, table, rows)
}

/// Adds one to every row's `n`, and stamps each row and the table when `stamp`.
fn add_one(replica: &mut Replica, table: &ObjectId, rows: &[ObjectId], stamp: bool) {
    replica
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
    let (mut replica, table, rows) = table(200);
    let before = replica.state_json().unwrap();

    let start = replica.version();
    add_one(&mut replica, &table, &rows, false);
    let plain = replica.changes_since(&start).unwrap();
    let plain_state = replica.state_json().unwrap();
    replica.undo().expect("undo");
    assert_eq!(replica.state_json().unwrap(), before);

    let start = replica.version();
    add_one(&mut replica, &table, &rows, true);
    let stamped = replica.changes_since(&start).unwrap();
    let stamped_state = replica.state_json().unwrap();

    assert_eq!(stamped.to_json(), plain.to_json());
    assert_eq!(stamped.to_recorded_json(replica.schema()), plain.to_recorded_json(replica.schema()));
    assert_eq!(stamped.changed.len(), 200);
    assert!(stamped.changed.iter().all(|change| change.fields == ["n"]));

    // The whole-state comparison, a draft's, says the same, `texts` included.
    let schema = replica.schema();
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
    let (mut replica, table, _) = table(1);
    let start = replica.version();
    let row = replica
        .transact(&person(), |tx| {
            let row = tx.create("Row", fields(json!({ "n": 7, "createdAt": LATER, "updatedAt": LATER, "stamp": { "at": LATER } })))?;
            tx.list_insert(&table, "rows", 1, &row)?;
            tx.set(&table, "updatedAt", json!(LATER))?;
            Ok(row)
        })
        .unwrap();
    let changes = replica.changes_since(&start).unwrap().to_json();
    let created = &changes["created"][0];
    assert_eq!(created["id"], row.to_string());
    assert_eq!(created["fields"], json!(["n"]));
    assert_eq!(created["values"], json!({ "n": 7 }));
    // The table changed only in its rows (told by the created row) and its stamp.
    assert!(
        changes["changed"].as_array().unwrap().iter().all(|change| change["fields"].as_array().unwrap().iter().all(|field| field != "updatedAt"))
    );
    // The stored object holds them.
    assert_eq!(replica.get(&row, "createdAt").unwrap(), json!(LATER));
}

#[test]
fn an_object_whose_only_change_is_bookkeeping_is_not_reported() {
    let (mut replica, table, rows) = table(3);
    let start = replica.version();
    replica
        .transact(&person(), |tx| {
            tx.set(&rows[1], "updatedAt", json!(LATER))?;
            tx.set(&rows[1], "stamp", json!({ "at": LATER }))?;
            tx.set(&table, "updatedAt", json!(LATER))
        })
        .unwrap();
    assert!(replica.changes_since(&start).unwrap().is_empty());
    assert!(replica.diff_since(&start).unwrap().is_empty());

    // A draft that only stamps compares as no change, and its merge summary says none.
    let base = replica.version();
    let mut draft = replica.fork(actor(2)).unwrap();
    draft.transact(&Origin::agent("agent:test"), |tx| tx.set(&rows[0], "updatedAt", json!(LATER))).unwrap();
    let changes = draft.export_changes(&base).unwrap();
    assert!(replica.compare_changes(&changes).unwrap().is_empty());
    replica.merge_changes(&changes, &Origin::agent("agent:test")).unwrap();
    assert!(replica.diff_since(&base).unwrap().is_empty());
    assert_eq!(replica.get(&rows[0], "updatedAt").unwrap(), json!(LATER));
}

#[test]
fn bookkeeping_fields_are_undone_synced_and_saved() {
    let (mut replica, table, rows) = table(2);
    let start = replica.version();
    let mut follower = replica.fork(actor(3)).unwrap();
    add_one(&mut replica, &table, &rows, true);
    assert_eq!(replica.get(&rows[0], "updatedAt").unwrap(), json!(LATER));

    // Sync: the follower imports the stamp with the write.
    follower.import_changes(&replica.export_changes(&start).unwrap()).unwrap();
    assert_eq!(follower.get(&rows[0], "updatedAt").unwrap(), json!(LATER));
    assert_eq!(follower.get(&table, "updatedAt").unwrap(), json!(LATER));
    assert_eq!(follower.state_json().unwrap(), replica.state_json().unwrap());

    // Saved: the content holds it, and loads with it.
    let saved = Replica::load(schema(), &replica.content_snapshot().unwrap(), actor(4)).unwrap();
    assert_eq!(saved.get(&rows[1], "updatedAt").unwrap(), json!(LATER));
    assert_eq!(saved.get(&rows[1], "stamp").unwrap(), json!({ "at": LATER, "by": "user:test" }));

    // Undo takes the stamp back with the write, in one step; redo gives it again.
    replica.undo().unwrap();
    assert_eq!(replica.get(&rows[0], "updatedAt").unwrap(), json!(EARLIER));
    assert_eq!(replica.get(&rows[0], "n").unwrap().as_f64(), Some(0.0));
    assert_eq!(replica.get(&table, "updatedAt").unwrap(), json!(EARLIER));
    replica.redo().unwrap();
    assert_eq!(replica.get(&rows[0], "updatedAt").unwrap(), json!(LATER));
    assert_eq!(replica.get(&rows[0], "n").unwrap().as_f64(), Some(1.0));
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
    let (replica, _, _) = table(0);
    let described = batch::describe(&replica);
    assert_eq!(described["types"]["Row"]["fields"]["updatedAt"]["bookkeeping"], true);
    assert!(described["types"]["Row"]["fields"]["n"].get("bookkeeping").is_none());
    assert!(replica.schema().is_bookkeeping("Row", "stamp.at"));
    assert!(!replica.schema().is_bookkeeping("Row", "n"));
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
