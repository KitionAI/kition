// Copied from kition-sdk crates/kition-kdm/tests/tool_id_keys.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::expect_used, clippy::result_large_err)]
//! regressions: a type whose tool id is its own object id (`toolId {field: "$id", prefix}`) in a
//! model whose object ids already carry that prefix (`shape:a`, as kition-board keys its objects)
//! was named `shape:shape:a` in the tool ids of a state, so another writer's change outside was
//! reported under an id the guard never matched, and the agent's write went over it with no
//! conflict. A key that already starts with the prefix is not prefixed again.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use kition_kdm::diff::diff_states;
use kition_kdm::tool_ids::ToolIds;
use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin, Schema};
use serde_json::{Map, Value, json};

const SCHEMA: &str = r#"{ "kdm": 1, "kit": "kit.ids", "schemaVersion": 1, "root": "Board",
  "types": {
    "Board": { "fields": { "shapes": { "kind": "list", "of": "Shape" } } },
    "Shape": { "fields": { "label": { "kind": "string" } }, "toolId": { "field": "$id", "prefix": "shape:" } }
  } }"#;

fn fields(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[test]
fn an_outside_change_on_a_model_keyed_by_tool_ids_names_the_one_tool_id() {
    let schema = Arc::new(Schema::parse(SCHEMA).unwrap());
    let shape = ObjectId::from_string("shape:a");
    let (mut kdm_state, ()) = KdmState::create_with(Arc::clone(&schema), DocId::new(), ActorId::random(), &Origin::system("open"), |tx| {
        let board = tx.create("Board", Map::new())?;
        tx.create_with_id("Shape", &shape, fields(json!({ "label": "Mine" })))?;
        tx.list_insert(&board, "shapes", 0, &shape)?;
        Ok(())
    })
    .unwrap();
    let ids = ToolIds::of_kdm_state(&kdm_state);
    assert_eq!(ids.tool_id(&shape), Some("shape:a"));
    let before = kdm_state.state_json().unwrap();
    let before_ids = ToolIds::of_state(&schema, &before);
    assert_eq!(before_ids.tool_id(&shape), Some("shape:a"), "not shape:shape:a");

    // Another writer changes the shape's label outside the agent's calls.
    kdm_state.transact(&Origin::person("person:other"), |tx| tx.set(&shape, "label", json!("Theirs"))).unwrap();
    let after = kdm_state.state_json().unwrap();
    let changes = diff_states(&before, &after).with_tool_ids(&schema, &before_ids, &ToolIds::of_state(&schema, &after)).to_recorded_json(&schema);
    let text = changes.to_string();
    assert!(text.contains("\"shape:a\"") && !text.contains("shape:shape:"), "{changes}");
}
