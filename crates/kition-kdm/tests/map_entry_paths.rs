// Copied from kition-sdk crates/kition-kdm/tests/map_entry_paths.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A map that holds no objects (`attrs`, `links`) is told by key in a change set, down to the
//! changed members of an entry (`attrs.style.fill`), and every path a change set names there is
//! one a batch's `set` writes: a member, `null` taking it out, or the whole entry (`null` taking
//! it out, a new key adding it), an object it names given by its tool id as the change set
//! names it. The values before, written at those paths, give back the
//! document as it was; the values after give the edit again.

use std::sync::Arc;

use kition_kdm::batch::{self, KdmStateTarget};
use kition_kdm::reread::diff_paired;
use kition_kdm::{ActorId, DocId, KdmState, Schema};
use serde_json::{Value, json};

fn deck() -> KdmState {
    let schema = json!({
        "kdm": 1, "kit": "kit.map-entries", "schemaVersion": 1, "root": "Doc",
        "types": {
            "Doc": { "fields": {
                "frames": { "kind": "list", "of": "Frame" },
                "attrs": { "kind": "map" },
                "links": { "kind": "map" }
            } },
            "Frame": {
                "fields": { "number": { "kind": "integer", "optional": true, "readOnly": true } },
                "toolId": { "field": "number", "prefix": "frame:" }
            }
        }
    });
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    let mut kdm_state = KdmState::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let setup = json!({ "ops": [
        { "op": "create", "type": "Doc", "id": "doc" },
        { "op": "create", "type": "Frame", "id": "f1", "in": "doc.frames" },
        { "op": "create", "type": "Frame", "id": "f2", "in": "doc.frames" },
        { "op": "map.set", "target": "doc", "field": "attrs", "key": "stretch", "value": 100 },
        { "op": "map.set", "target": "doc", "field": "attrs", "key": "style", "value": { "fill": "red", "kind": { "start": 1, "end": 2 }, "dash": "solid" } },
        { "op": "map.set", "target": "doc", "field": "attrs", "key": "old", "value": { "a": 1 } },
        { "op": "map.set", "target": "doc", "field": "links", "key": "main", "value": "f1" }
    ] });
    batch::run(&mut KdmStateTarget(&mut kdm_state), &setup).unwrap();
    kition_kdm::testing::number_tool_ids(&mut kdm_state).unwrap();
    kdm_state
}

fn run(kdm_state: &mut KdmState, request: &Value) -> Result<Value, batch::BatchError> {
    batch::run(&mut KdmStateTarget(kdm_state), request)
}

#[test]
fn every_path_a_change_set_names_in_a_map_of_values_is_written_by_set() {
    let mut kdm_state = deck();
    let (version, before) = (kdm_state.version(), kdm_state.state_json().unwrap());
    run(
        &mut kdm_state,
        &json!({ "ops": [
            { "op": "map.set", "target": "doc", "field": "attrs", "key": "stretch", "value": 200 },
            { "op": "map.set", "target": "doc", "field": "attrs", "key": "style", "value": { "fill": "blue", "kind": { "start": 1, "end": 2 } } },
            { "op": "map.delete", "target": "doc", "field": "attrs", "key": "old" },
            { "op": "map.set", "target": "doc", "field": "attrs", "key": "new", "value": { "b": [1, 2] } },
            { "op": "map.set", "target": "doc", "field": "links", "key": "main", "value": "f2" }
        ] }),
    )
    .unwrap();
    let after = kdm_state.state_json().unwrap();
    let receipt = kdm_state.changes_since(&version).unwrap().to_json();
    assert_eq!(
        receipt["changed"],
        json!([{
            "id": "doc", "type": "Doc",
            "fields": ["attrs.new", "attrs.old", "attrs.stretch", "attrs.style.dash", "attrs.style.fill", "links.main"],
            "edits": [
                { "field": "attrs.new", "before": null, "after": { "b": [1, 2] } },
                { "field": "attrs.old", "before": { "a": 1 }, "after": null },
                { "field": "attrs.stretch", "before": 100, "after": 200 },
                { "field": "attrs.style.dash", "before": "solid", "after": null },
                { "field": "attrs.style.fill", "before": "red", "after": "blue" },
                { "field": "links.main", "before": "frame:1", "after": "frame:2" }
            ]
        }]),
        "{receipt}"
    );
    let writes = |side: &str| -> Value {
        let ops: Vec<Value> = receipt["changed"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|object| {
                object["edits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(move |edit| json!({ "op": "set", "target": object["id"], "field": edit["field"], "value": edit[side] }))
            })
            .collect();
        json!({ "ops": ops })
    };
    for (side, expected) in [("before", &before), ("after", &after)] {
        let ops = writes(side);
        run(&mut kdm_state, &ops).unwrap_or_else(|error| panic!("{side} written at the receipt's paths: {error:?}\n{ops}"));
        assert_eq!(&kdm_state.state_json().unwrap(), expected, "the {side} values at {ops}");
        let difference = diff_paired(kdm_state.schema(), expected, &kdm_state.state_json().unwrap()).to_json();
        for list in ["created", "changed", "moved", "deleted"] {
            assert_eq!(difference[list], json!([]), "the {side} values at {ops} leave {difference}");
        }
    }
}

#[test]
fn set_refuses_a_member_of_an_entry_that_is_not_there() {
    let mut kdm_state = deck();
    let state = kdm_state.state_json().unwrap();
    let error = run(&mut kdm_state, &json!({ "ops": [{ "op": "set", "target": "doc", "field": "attrs.nope.x", "value": 1 }] })).unwrap_err();
    assert_eq!(error.code.as_str(), "invalid-op");
    assert_eq!(
        error.message,
        "`field` `attrs.nope.x`: `Doc.attrs` has no entry `nope` (it has the entries `old`, `stretch` and `style`): `set` changes an entry that is there; give the whole entry to add one"
    );
    let error = run(&mut kdm_state, &json!({ "ops": [{ "op": "set", "target": "doc", "field": "links.main.x", "value": 1 }] })).unwrap_err();
    assert_eq!(error.message, "`field` `links.main.x`: `x` is in no object", "{error:?}");
    assert_eq!(kdm_state.state_json().unwrap(), state, "a refused batch changes nothing");
}
