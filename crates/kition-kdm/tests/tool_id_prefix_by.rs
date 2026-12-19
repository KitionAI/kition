// Copied from kition-sdk crates/kition-kdm/tests/tool_id_prefix_by.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::expect_used, clippy::result_large_err)]
//! One type, two id prefixes (`toolId.prefixBy`): kition-vector keeps every object of a drawing,
//! its layers too, as a `Node` numbered in one domain, while an agent reads and names a layer
//! `layer:<n>` and every other object `shape:<n>`. A word the object holds chooses the prefix
//! (`data.kind` `layer`), so reads, change sets and the tool ids the guard matches name a layer
//! `layer:7` wherever it is, never `shape:7`; `shape:7` names nothing when 7 is a layer, and a
//! layer that stops being one is named `shape:7` after.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use kition_kdm::diff::diff_states;
use kition_kdm::tool_ids::ToolIds;
use kition_kdm::{ActorId, DocId, KdmError, KdmState, ObjectId, Origin, Schema, batch};
use serde_json::{Map, Value, json};

fn schema(tool: Value) -> Result<Schema, KdmError> {
    Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.ids", "schemaVersion": 1, "root": "Drawing", "types": {
            "Drawing": { "fields": { "nodes": { "kind": "list", "of": "Node" } } },
            "Node": { "fields": {
                "id": { "kind": "integer", "readOnly": true, "optional": true },
                "name": { "kind": "string" },
                "data": { "kind": "json", "optional": true }
            }, "toolId": tool }
        } })
        .to_string(),
    )
}

fn vector() -> Value {
    json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "data.kind", "prefixes": { "layer": "layer:" } } })
}

fn node(id: u64, kind: &str) -> Map<String, Value> {
    json!({ "id": id, "name": format!("{kind} {id}"), "data": { "kind": kind } }).as_object().cloned().unwrap()
}

#[test]
fn a_word_the_object_holds_chooses_its_prefix_in_reads_and_change_sets() {
    let schema = Arc::new(schema(vector()).unwrap());
    let (layer, path) = (ObjectId::from_string("n7"), ObjectId::from_string("n8"));
    let (mut kdm_state, ()) = KdmState::create_with(Arc::clone(&schema), DocId::new(), ActorId::random(), &Origin::system("open"), |tx| {
        let drawing = tx.create("Drawing", Map::new())?;
        tx.create_with_id("Node", &layer, node(7, "layer"))?;
        tx.create_with_id("Node", &path, node(8, "path"))?;
        tx.list_insert(&drawing, "nodes", 0, &layer)?;
        tx.list_insert(&drawing, "nodes", 1, &path)?;
        Ok(())
    })
    .unwrap();
    let ids = ToolIds::of_kdm_state(&kdm_state);
    assert_eq!((ids.tool_id(&layer), ids.tool_id(&path)), (Some("layer:7"), Some("shape:8")));
    assert_eq!(ids.resolve("layer:7", |id| kdm_state.exists(id)).ok(), Some(layer.clone()));
    assert!(ids.resolve("shape:7", |id| kdm_state.exists(id)).is_err(), "a layer is named by its own prefix only");
    assert!(ids.resolve("layer:8", |id| kdm_state.exists(id)).is_err());

    // Another writer renames the layer: the change set names `layer:7`, the id the agent holds.
    let before = kdm_state.state_json().unwrap();
    let before_ids = ToolIds::of_state(&schema, &before);
    assert_eq!(before_ids.tool_id(&layer), Some("layer:7"), "the same in a state");
    kdm_state.transact(&Origin::person("person:other"), |tx| tx.set(&layer, "name", json!("Theirs"))).unwrap();
    let after = kdm_state.state_json().unwrap();
    let changes = diff_states(&before, &after).with_tool_ids(&schema, &before_ids, &ToolIds::of_state(&schema, &after)).to_recorded_json(&schema);
    assert_eq!(changes["changed"][0]["id"], "layer:7", "{changes}");

    // A layer that stops being one is a `shape:` after.
    kdm_state.transact(&Origin::person("person:other"), |tx| tx.set(&layer, "data", json!({ "kind": "group" }))).unwrap();
    assert_eq!(ToolIds::of_kdm_state(&kdm_state).tool_id(&layer), Some("shape:7"));

    // The object model's describe tells it.
    assert_eq!(
        batch::describe(&kdm_state)["types"]["Node"]["toolId"]["prefixBy"],
        json!({ "member": "data.kind", "prefixes": { "layer": "layer:" } })
    );
}

#[test]
fn a_prefix_by_names_a_word_of_the_type_and_prefixes_of_its_own() {
    assert!(schema(vector()).is_ok());
    for refused in [
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "nothing.kind", "prefixes": { "layer": "layer:" } } }),
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "name.kind", "prefixes": { "layer": "layer:" } } }),
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "data.kind", "prefixes": {} } }),
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "data.kind", "prefixes": { "layer": "shape:" } } }),
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "data.kind", "prefixes": { "layer": "" } } }),
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "data.kind", "prefixes": { "layer": "1layer:" } } }),
        json!({ "field": "id", "prefix": "shape:", "prefixBy": { "member": "data.kind", "prefixes": { "layer": "layer:" }, "more": 1 } }),
    ] {
        assert!(matches!(schema(refused.clone()), Err(KdmError::Schema(_))), "{refused}");
    }
}
