// Copied from kition-sdk crates/kition-kdm/tests/agent_names.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::expect_used, clippy::result_large_err)]
//! A type's agent names (KitObjectModel OM10): the names an agent reads and writes for stored
//! members, checked with the schema and told by `model/describe`.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use kition_kdm::{ActorId, AgentName, DocId, KdmError, KdmState, Origin, Schema, batch};
use serde_json::{Map, Value, json};

fn schema(names: Value) -> Result<Schema, KdmError> {
    Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.names", "schemaVersion": 1, "root": "Element", "types": { "Element": {
            "fields": { "position": { "kind": "json", "optional": true }, "size": { "kind": "json", "optional": true }, "rotation": { "kind": "number", "optional": true }, "kind": { "kind": "json", "optional": true }, "name": { "kind": "string", "optional": true } },
            "agentNames": names
        } } })
        .to_string(),
    )
}

#[test]
fn a_type_names_stored_members_for_an_agent_and_describe_tells_it() {
    let names = json!({
        "frame": { "x": "position.x", "y": "position.y", "width": "size.width", "height": "size.height", "rotation": "rotation" },
        "kind.start": "kind.a",
        "at": ["kind.p.x", "kind.p.y"],
        "label": "name"
    });
    let schema = Arc::new(schema(names.clone()).unwrap());
    let frame = &schema.types["Element"].agent_names["frame"];
    assert!(matches!(frame, AgentName::Members(members) if members.len() == 5));
    assert_eq!(frame.stored().len(), 5);
    let (kdm_state, ()) =
        KdmState::create_with(schema, DocId::new(), ActorId::random(), &Origin::system("open"), |tx| tx.create("Element", Map::new()).map(|_| ()))
            .unwrap();
    assert_eq!(batch::describe(&kdm_state)["types"]["Element"]["agentNames"], names);
}

#[test]
fn an_agent_name_stands_for_stored_members_of_the_type_once() {
    for refused in [
        json!({ "frame": { "x": "nothing.x" } }),
        json!({ "frame": { "x": "rotation.x" } }),
        json!({ "frame": { "x": "position.x", "y": "position.x" } }),
        json!({ "name": "position.x" }),
        json!({ "kind.start": ["position.x"] }),
        json!({ "frame": {} }),
        json!({ "frame": [] }),
        json!({ "frame": 3 }),
    ] {
        assert!(matches!(schema(refused.clone()), Err(KdmError::Schema(_))), "{refused}");
    }
}

/// The precision a stored number keeps (`agentPrecision`): a number or json field, or a member
/// path inside a json field, `f32` or `byte`; model/describe tells it.
#[test]
fn a_type_states_the_precision_its_numbers_keep() {
    let with = |precision: Value| {
        Schema::parse(
            &json!({ "kdm": 1, "kit": "kit.names", "schemaVersion": 1, "root": "Layer", "types": { "Layer": {
                "fields": { "opacity": { "kind": "number", "optional": true }, "blur": { "kind": "json", "optional": true }, "name": { "kind": "string", "optional": true } },
                "agentPrecision": precision
            } } })
            .to_string(),
        )
    };
    let precision = json!({ "opacity": "byte", "blur": "f32", "blur.radius": "f32" });
    let schema = Arc::new(with(precision.clone()).unwrap());
    let (kdm_state, ()) =
        KdmState::create_with(schema, DocId::new(), ActorId::random(), &Origin::system("open"), |tx| tx.create("Layer", Map::new()).map(|_| ()))
            .unwrap();
    assert_eq!(batch::describe(&kdm_state)["types"]["Layer"]["agentPrecision"], precision);
    for refused in [json!({ "name": "f32" }), json!({ "opacity.x": "f32" }), json!({ "nothing": "f32" }), json!({ "opacity": "f64" })] {
        assert!(matches!(with(refused.clone()), Err(KdmError::Schema(_))), "{refused}");
    }
}

/// Names for the objects whose member holds a word (`agentNamesBy`): checked as `agentNames` are,
/// on an enum or string member; model/describe tells them.
#[test]
fn names_by_a_word_the_object_holds_are_checked_and_described() {
    let with = |by: Value| {
        Schema::parse(
            &json!({ "kdm": 1, "kit": "kit.names", "schemaVersion": 1, "root": "Entity", "types": { "Entity": {
                "fields": { "kind": { "kind": "json", "optional": true }, "name": { "kind": "string", "optional": true } },
                "agentNamesBy": by
            } } })
            .to_string(),
        )
    };
    let by = json!({ "member": "kind.kind", "names": { "line": { "kind.start": "kind.a" }, "arc": { "kind.startAngle": "kind.start" } } });
    let schema = Arc::new(with(by.clone()).unwrap());
    let (kdm_state, ()) =
        KdmState::create_with(schema, DocId::new(), ActorId::random(), &Origin::system("open"), |tx| tx.create("Entity", Map::new()).map(|_| ()))
            .unwrap();
    assert_eq!(batch::describe(&kdm_state)["types"]["Entity"]["agentNamesBy"], by);
    for refused in [
        json!({ "member": "nothing.kind", "names": { "line": { "kind.start": "kind.a" } } }),
        json!({ "member": "kind.kind", "names": {} }),
        json!({ "member": "kind.kind", "names": { "line": { "name": "kind.a" } } }),
        json!({ "member": "name.x", "names": { "line": { "kind.start": "kind.a" } } }),
    ] {
        assert!(matches!(with(refused.clone()), Err(KdmError::Schema(_))), "{refused}");
    }
}
