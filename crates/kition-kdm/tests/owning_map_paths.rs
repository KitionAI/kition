// Copied from kition-sdk crates/kition-kdm/tests/owning_map_paths.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A map that owns its objects (a table's cells, each entry holding the cell's text body) is told
//! by key in a change set, down to the changed members of an entry (`table.cells.0:1.fill`), and
//! every path a change set names there is one a batch's `set` writes: the value read is written
//! back unchanged. The objects an entry holds are not values to overwrite: `set` refuses a write
//! that would replace one, naming the path to its fields.

use std::sync::Arc;

use kition_kdm::batch::{self, KdmStateTarget};
use kition_kdm::reread::diff_paired;
use kition_kdm::{ActorId, DocId, KdmState, Schema};
use serde_json::{Value, json};

fn schema() -> Arc<Schema> {
    let schema = json!({
        "kdm": 1, "kit": "kit.owning-map", "schemaVersion": 1, "root": "Doc",
        "types": {
            "Doc": { "fields": { "slides": { "kind": "list", "of": "Slide" } } },
            "Slide": {
                "fields": { "number": { "kind": "integer", "optional": true, "readOnly": true }, "shapes": { "kind": "list", "of": "Shape" } },
                "toolId": { "field": "number", "prefix": "slide:" }
            },
            "Shape": {
                "fields": {
                    "number": { "kind": "integer", "optional": true, "readOnly": true },
                    "table": { "kind": "ref", "of": "Table", "optional": true, "owns": true }
                },
                "toolId": { "field": "number", "prefix": "shape:" }
            },
            "Table": { "fields": {
                "rows": { "kind": "list", "of": "Row" },
                "cols": { "kind": "list", "of": "Col" },
                "cells": { "kind": "map", "owns": true }
            } },
            "Row": { "fields": { "height": { "kind": "number", "optional": true } } },
            "Col": { "fields": { "width": { "kind": "number", "optional": true } } },
            "TextBody": { "fields": { "paragraphs": { "kind": "list", "of": "Paragraph" } } },
            "Paragraph": { "fields": { "text": { "kind": "text" } } }
        }
    });
    Arc::new(Schema::parse(&schema.to_string()).unwrap())
}

/// A slide with one shape holding a 2 x 2 table: cells `r1:c1` and `r1:c2` are entries holding
/// their text bodies under `text`, `r2:c1` is its text body's id itself.
fn deck() -> KdmState {
    let mut kdm_state = KdmState::create(schema(), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let mut ops = vec![
        json!({ "op": "create", "type": "Doc", "id": "doc" }),
        json!({ "op": "create", "type": "Slide", "id": "s1", "in": "doc.slides" }),
        json!({ "op": "create", "type": "Shape", "id": "sh1", "in": "s1.shapes" }),
        json!({ "op": "create", "type": "Table", "id": "t1" }),
        json!({ "op": "set", "target": "sh1", "field": "table", "value": "t1" }),
        json!({ "op": "create", "type": "Row", "id": "r1", "in": "t1.rows" }),
        json!({ "op": "create", "type": "Row", "id": "r2", "in": "t1.rows" }),
        json!({ "op": "create", "type": "Col", "id": "c1", "in": "t1.cols" }),
        json!({ "op": "create", "type": "Col", "id": "c2", "in": "t1.cols" }),
    ];
    for (n, (key, text, bare)) in [("r1:c1", "A1", false), ("r1:c2", "B1", false), ("r2:c1", "A2", true)].into_iter().enumerate() {
        let (body, paragraph) = (format!("tb{n}"), format!("p{n}"));
        ops.push(json!({ "op": "create", "type": "TextBody", "id": body }));
        ops.push(json!({ "op": "create", "type": "Paragraph", "id": paragraph, "in": format!("{body}.paragraphs") }));
        ops.push(json!({ "op": "text.set", "target": paragraph, "field": "text", "text": text }));
        let value = if bare { json!(body) } else { json!({ "text": body, "span": 1 }) };
        ops.push(json!({ "op": "map.set", "target": "t1", "field": "cells", "key": key, "value": value }));
    }
    batch::run(&mut KdmStateTarget(&mut kdm_state), &json!({ "ops": ops })).unwrap();
    kition_kdm::testing::number_tool_ids(&mut kdm_state).unwrap();
    kdm_state
}

/// The edits that change a cell's entry and the texts its bodies hold.
fn edits() -> Value {
    json!({ "ops": [
        { "op": "map.set", "target": "t1", "field": "cells", "key": "r1:c2", "value": { "text": "tb1", "span": 1, "fill": { "color": "#C00000" } } },
        { "op": "map.set", "target": "t1", "field": "cells", "key": "r1:c1", "value": { "text": "tb0", "span": 2 } },
        { "op": "text.set", "target": "p0", "field": "text", "text": "Changed" },
        { "op": "text.set", "target": "p2", "field": "text", "text": "Other" }
    ] })
}

fn run(kdm_state: &mut KdmState, request: &Value) -> Result<Value, kition_kdm::batch::BatchError> {
    batch::run(&mut KdmStateTarget(kdm_state), request)
}

#[test]
fn a_map_that_owns_is_told_by_key_down_to_the_changed_members() {
    let mut kdm_state = deck();
    let (version, before) = (kdm_state.version(), kdm_state.state_json().unwrap());
    run(&mut kdm_state, &edits()).unwrap();
    let receipt = kdm_state.changes_since(&version).unwrap().to_json();
    let fields = ["table.cells.0:0.span", "table.cells.0:0.text.paragraphs.0.text", "table.cells.0:1.fill", "table.cells.1:0.paragraphs.0.text"];
    assert_eq!(
        receipt["changed"],
        json!([{
            "id": "shape:1", "type": "Shape", "fields": fields,
            "edits": [
                { "field": "table.cells.0:0.span", "before": 1, "after": 2 },
                { "field": "table.cells.0:0.text.paragraphs.0.text", "before": "A1", "after": "Changed" },
                { "field": "table.cells.0:1.fill", "before": null, "after": { "color": "#C00000" } },
                { "field": "table.cells.1:0.paragraphs.0.text", "before": "A2", "after": "Other" }
            ]
        }]),
        "{receipt}"
    );
    for list in ["created", "moved", "deleted"] {
        assert_eq!(receipt[list], json!([]), "{receipt}");
    }
    // The comparison of the two whole states tells it at the same paths.
    let compared = diff_paired(kdm_state.schema(), &before, &kdm_state.state_json().unwrap()).to_json();
    assert_eq!(compared["changed"], receipt["changed"], "{compared}");
}

#[test]
fn every_path_a_change_set_names_in_a_map_that_owns_is_written_by_set() {
    let mut kdm_state = deck();
    let (version, before) = (kdm_state.version(), kdm_state.state_json().unwrap());
    run(&mut kdm_state, &edits()).unwrap();
    let after = kdm_state.state_json().unwrap();
    let receipt = kdm_state.changes_since(&version).unwrap().to_json();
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
        let difference = diff_paired(kdm_state.schema(), expected, &kdm_state.state_json().unwrap()).to_json();
        for list in ["created", "changed", "moved", "deleted"] {
            assert_eq!(difference[list], json!([]), "the {side} values at {ops} leave {difference}");
        }
    }
    // A value read at an entry's path, written back, changes nothing: the whole entry too, its
    // text body given as the receipt reads it.
    let unchanged = kdm_state.version();
    let state = kdm_state.state_json().unwrap();
    run(
        &mut kdm_state,
        &json!({ "ops": [
            { "op": "set", "target": "shape:1", "field": "table.cells.0:1.fill", "value": { "color": "#C00000" } },
            { "op": "set", "target": "shape:1", "field": "table.cells.0:0", "value": { "text": "shape:1.table.cells.0:0.text", "span": 2 } },
            { "op": "set", "target": "shape:1", "field": "table.cells.r1:c2.span", "value": 1 }
        ] }),
    )
    .unwrap();
    assert_eq!(kdm_state.state_json().unwrap(), state);
    assert!(kdm_state.changes_since(&unchanged).unwrap().is_empty(), "{}", kdm_state.changes_since(&unchanged).unwrap().to_json());
}

#[test]
fn set_does_not_overwrite_an_object_an_entry_holds() {
    let mut kdm_state = deck();
    let state = kdm_state.state_json().unwrap();
    let refused = |kdm_state: &mut KdmState, field: &str, value: Value| -> String {
        let error = run(kdm_state, &json!({ "ops": [{ "op": "set", "target": "shape:1", "field": field, "value": value }] }))
            .expect_err(&format!("`{field}` is refused"));
        assert_eq!(error.code.as_str(), "invalid-op", "{field}: {error:?}");
        error.message
    };
    // A member holding the cell's text body, and the whole entry without it.
    for (field, value) in [("table.cells.0:0.text", json!("tb1")), ("table.cells.0:0.text", Value::Null), ("table.cells.0:0", json!({ "span": 1 }))] {
        let message = refused(&mut kdm_state, field, value);
        assert_eq!(
            message,
            format!(
                "`field` `{field}`: `table.cells.0:0.text` holds the `TextBody` the entry owns, not a value to overwrite: leave it as it is (`shape:1.table.cells.0:0.text`) and set the `TextBody`'s fields at `table.cells.0:0.text.<field>` (`paragraphs`), or replace it with the kit's command"
            )
        );
    }
    // An entry that is its text body's id.
    let message = refused(&mut kdm_state, "table.cells.1:0", Value::Null);
    assert!(message.contains("`table.cells.1:0` holds the `TextBody` the entry owns"), "{message}");
    // An entry taking another object of the document.
    let message = refused(&mut kdm_state, "table.cells.0:0.note", json!("tb2"));
    assert!(message.contains("an entry holds only the objects the kit's commands give it"), "{message}");
    // An entry that is not there.
    let message = refused(&mut kdm_state, "table.cells.1:1.span", json!(1));
    assert_eq!(
        message,
        "`field` `table.cells.1:1.span`: `Table.cells` has no entry `1:1` (it has the entries `0:0`, `0:1` and `1:0`): `set` changes an entry that is there; the kit's commands add one"
    );
    assert_eq!(kdm_state.state_json().unwrap(), state, "a refused batch changes nothing");
}
