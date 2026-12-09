// Copied from kition-sdk crates/kition-kdm/tests/json_tool_ids.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A `json` value that names objects (a connector's ends) is told in a change set with the
//! objects' tool ids, as every reply names them; written back with `set`, whole or at a path
//! inside it, a tool id there stands for its object again, so the value read is the value written.

use std::sync::Arc;

use kition_kdm::batch::{self, ReplicaTarget};
use kition_kdm::{ActorId, DocId, Replica, Schema};
use serde_json::{Value, json};

fn board() -> Replica {
    let schema = json!({
        "kdm": 1, "kit": "kit.json-ids", "schemaVersion": 1, "root": "Doc",
        "types": {
            "Doc": { "fields": { "shapes": { "kind": "list", "of": "Shape" } } },
            "Shape": {
                "fields": {
                    "number": { "kind": "integer", "optional": true, "readOnly": true },
                    "look": { "kind": "json", "optional": true }
                },
                "toolId": { "field": "number", "prefix": "shape:" }
            }
        }
    });
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    let mut replica = Replica::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let setup = json!({ "ops": [
        { "op": "create", "type": "Doc", "id": "doc" },
        { "op": "create", "type": "Shape", "id": "a", "in": "doc.shapes" },
        { "op": "create", "type": "Shape", "id": "b", "in": "doc.shapes" },
        { "op": "create", "type": "Shape", "id": "c", "in": "doc.shapes" },
        { "op": "create", "type": "Shape", "id": "link", "in": "doc.shapes", "fields": { "look": { "kind": { "start": "a", "end": "b" }, "note": "shape:9" } } }
    ] });
    batch::run(&mut ReplicaTarget(&mut replica), &setup).unwrap();
    kition_kdm::testing::number_tool_ids(&mut replica).unwrap();
    replica
}

fn run(replica: &mut Replica, request: &Value) {
    batch::run(&mut ReplicaTarget(replica), request).unwrap_or_else(|error| panic!("{error:?}\n{request}"));
}

#[test]
fn a_json_value_read_with_tool_ids_is_written_back_by_set() {
    let mut replica = board();
    let (version, before) = (replica.version(), replica.state_json().unwrap());
    run(
        &mut replica,
        &json!({ "ops": [{ "op": "set", "target": "shape:4", "field": "look", "value": { "kind": { "start": "a", "end": "c" }, "note": "shape:9" } }] }),
    );
    let after = replica.state_json().unwrap();
    let receipt = replica.changes_since(&version).unwrap().to_json();
    assert_eq!(
        receipt["changed"],
        json!([{ "id": "shape:4", "type": "Shape", "fields": ["look.kind.end"], "edits": [{ "field": "look.kind.end", "before": "shape:2", "after": "shape:3" }] }]),
        "{receipt}"
    );
    for (side, expected) in [("before", &before), ("after", &after)] {
        let edit = &receipt["changed"][0]["edits"][0];
        run(&mut replica, &json!({ "ops": [{ "op": "set", "target": "shape:4", "field": edit["field"], "value": edit[side] }] }));
        assert_eq!(&replica.state_json().unwrap(), expected, "{side}");
    }
    // The whole value as a reply shows it, written back, changes nothing; a string that names no
    // object (`shape:9`) stays as it is.
    let shown = json!({ "kind": { "start": "shape:1", "end": "shape:3" }, "note": "shape:9" });
    run(&mut replica, &json!({ "ops": [{ "op": "set", "target": "shape:4", "field": "look", "value": shown }] }));
    assert_eq!(replica.state_json().unwrap(), after);
    assert_eq!(replica.state_json().unwrap()["objects"]["link"]["look"], json!({ "kind": { "start": "a", "end": "c" }, "note": "shape:9" }));
}

/// A member a change takes out of a json value is told with `null` after it, and one it adds with
/// `null` before it: `null` written at that path takes the member out, so the values on either
/// side, written back, give that side's value again (vocabulary 7.1-52).
#[test]
fn null_written_inside_a_json_value_takes_the_member_out() {
    let mut replica = board();
    let (version, before) = (replica.version(), replica.state_json().unwrap());
    run(
        &mut replica,
        &json!({ "ops": [{ "op": "set", "target": "shape:4", "field": "look", "value": { "kind": { "start": "a", "end": "b" }, "dash": "long" } }] }),
    );
    let after = replica.state_json().unwrap();
    let receipt = replica.changes_since(&version).unwrap().to_json();
    let edits = receipt["changed"][0]["edits"].as_array().unwrap().clone();
    assert_eq!(
        edits,
        vec![json!({ "field": "look.dash", "before": null, "after": "long" }), json!({ "field": "look.note", "before": "shape:9", "after": null })],
        "{receipt}"
    );
    for (side, expected) in [("before", &before), ("after", &after)] {
        let ops: Vec<Value> =
            edits.iter().map(|edit| json!({ "op": "set", "target": "shape:4", "field": edit["field"], "value": edit[side] })).collect();
        run(&mut replica, &json!({ "ops": ops }));
        assert_eq!(&replica.state_json().unwrap(), expected, "{side}");
    }
    assert!(replica.state_json().unwrap()["objects"]["link"]["look"].get("note").is_none(), "taken out, not set to null");
}
