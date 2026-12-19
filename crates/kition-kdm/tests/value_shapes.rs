// Copied from kition-sdk crates/kition-kdm/tests/value_shapes.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A batch of an agent or the system writes only values whose shape the schema declares (KitModel
//! M31; `batch::SHAPE_CHECKED_ORIGINS`): an array where an object is declared, a member a closed
//! object does not list, a value of another kind and a word not in the list are refused before
//! anything is written, naming the operation, the place, what was received and the declared form.
//! A person's, an extension's or a script's batch writes them as before; what the schema leaves
//! open is never refused.
use std::sync::Arc;

use kition_kdm::batch::{self, BatchErrorCode, KdmStateTarget};
use kition_kdm::{ActorId, DocId, KdmState, OriginKind, Schema};
use serde_json::{Value, json};

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::parse(
            &json!({"kdm":1,"kit":"kit.test","schemaVersion":1,"root":"Doc",
                "definitions":{
                    "Size":{"members":{"width":{"kind":"number","unit":"pt"},"height":{"kind":"number","unit":"pt"}}},
                    "Margins":{"members":{"top":{"kind":"number","unit":"pt"},"bottom":{"kind":"number","unit":"pt"},"inside":{"kind":"number","unit":"pt"},"outside":{"kind":"number","unit":"pt"}}},
                    "Cell":{"members":{"value":{"kind":"number"},"align":{"values":["left","center","right"],"optional":true}}}
                },
                "types":{
                    "Doc":{"fields":{
                        "pages":{"kind":"list","of":"Page"},
                        "notes":{"kind":"text","marks":{"color":{"expand":"after","type":"kdm.Color"}}}
                    }},
                    "Page":{"fields":{
                        "size":{"kind":"json","type":"Size"},
                        "margins":{"kind":"json","optional":true,"type":"Margins"},
                        "extra":{"kind":"json","optional":true},
                        "loose":{"kind":"json","optional":true,"description":"Anything the kit keeps."},
                        "fit":{"kind":"enum","values":["none","width","page"],"optional":true},
                        "cells":{"kind":"map","type":"Cell"}
                    }}
                }
            })
            .to_string(),
        )
        .unwrap(),
    )
}

fn document() -> KdmState {
    let mut kdm_state = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
    batch::run(
        &mut KdmStateTarget(&mut kdm_state),
        &json!({"ops":[
            {"op":"create","type":"Doc","id":"doc"},
            {"op":"create","type":"Page","id":"p","in":"root.pages","fields":{"size":{"width":500,"height":700}}}
        ]}),
    )
    .unwrap();
    kdm_state
}

fn origin(kind: &str) -> Value {
    json!({"kind": kind, "principal": format!("{kind}:test")})
}

/// Runs `ops` as `kind` on a fresh document: the error, and whether the document is unchanged.
fn refused(kind: &str, ops: Value) -> Option<(BatchErrorCode, Option<usize>, String)> {
    let mut kdm_state = document();
    let before = kdm_state.state_hash().unwrap();
    match batch::run(&mut KdmStateTarget(&mut kdm_state), &json!({"origin": origin(kind), "ops": ops})) {
        Ok(_) => None,
        Err(error) => {
            assert_eq!(kdm_state.state_hash().unwrap(), before, "a refused batch writes nothing");
            Some((error.code, error.index, error.message))
        }
    }
}

#[test]
fn the_switch_names_the_agent_and_the_system() {
    assert!(batch::checks_value_shapes(OriginKind::Agent));
    assert!(batch::checks_value_shapes(OriginKind::System));
    assert!(!batch::checks_value_shapes(OriginKind::Person));
    assert!(!batch::checks_value_shapes(OriginKind::Extension));
    assert!(!batch::checks_value_shapes(OriginKind::Import));
}

#[test]
fn an_array_where_an_object_is_declared_is_refused_for_an_agent() {
    let (code, index, message) = refused("agent", json!([{"op":"set","target":"p","field":"size","value":[500,700]}])).expect("the tuple is refused");
    assert_eq!(code, BatchErrorCode::InvalidValue);
    assert_eq!(index, Some(0));
    for part in ["`set`", "`Page.size`", "expects an object, not an array", "received [500,700]", "{height, width}"] {
        assert!(message.contains(part), "{part} in {message}");
    }
    let (_, _, message) =
        refused("agent", json!([{"op":"set","target":"p","field":"margins","value":[10,20,30,40]}])).expect("the margins tuple is refused");
    assert!(message.contains("`Page.margins`") && message.contains("{bottom, inside, outside, top}"), "{message}");
    let (_, index, message) = refused(
        "agent",
        json!([
            {"op":"set","target":"p","field":"fit","value":"page"},
            {"op":"create","type":"Page","in":"root.pages","fields":{"size":[100,200]}}
        ]),
    )
    .expect("a created object's tuple is refused");
    assert_eq!(index, Some(1));
    assert!(message.contains("`create`") && message.contains("`Page.size`"), "{message}");
}

#[test]
fn an_unknown_member_a_wrong_kind_and_a_word_not_listed_are_refused() {
    let (_, _, message) = refused("agent", json!([{"op":"set","target":"p","field":"size","value":{"width":500,"height":700,"colour":"red"}}]))
        .expect("an unknown member is refused");
    assert!(message.contains("`Page.size.colour` is not a member here") && message.contains("received \"red\""), "{message}");
    let (_, _, message) =
        refused("agent", json!([{"op":"set","target":"p","field":"size.width","value":"wide"}])).expect("a string for a number is refused");
    assert!(message.contains("`Page.size.width` expects a number, not a string") && message.contains("a number there"), "{message}");
    let (_, _, message) = refused("agent", json!([{"op":"map.set","target":"p","field":"cells","key":"a1","value":{"value":1,"align":"middle"}}]))
        .expect("a word not in the list is refused");
    assert!(message.contains("`map.set`") && message.contains("`Page.cells.a1.align` is `middle`, not one of"), "{message}");
    let (_, _, message) =
        refused("agent", json!([{"op":"set","target":"p","field":"cells.a1","value":[1,"left"]}])).expect("an entry given as a tuple is refused");
    assert!(message.contains("`Page.cells.a1`") && message.contains("{align?, value}"), "{message}");
    let (_, _, message) =
        refused("agent", json!([{"op":"text.insert","target":"doc","field":"notes","index":0,"text":"Hi","attributes":{"color":[1,0,0]}}]))
            .expect("a mark's value of another shape is refused");
    assert!(message.contains("`text.insert`") && message.contains("mark `color`"), "{message}");
}

#[test]
fn a_person_or_a_script_writes_as_before() {
    for kind in ["person", "extension"] {
        assert_eq!(refused(kind, json!([{"op":"set","target":"p","field":"size","value":[500,700]}])), None, "{kind}");
        assert_eq!(refused(kind, json!([{"op":"set","target":"p","field":"size","value":{"width":1,"height":2,"colour":"red"}}])), None, "{kind}");
    }
    let mut kdm_state = document();
    batch::run(&mut KdmStateTarget(&mut kdm_state), &json!({"ops":[{"op":"set","target":"p","field":"margins","value":[10,20,30,40]}]})).unwrap();
}

#[test]
fn what_the_schema_leaves_open_is_not_refused() {
    for (field, value) in [("extra", json!([1, 2, 3])), ("extra", json!({"any":"thing"})), ("loose", json!([{"x":1}]))] {
        assert_eq!(refused("agent", json!([{"op":"set","target":"p","field":field,"value":value}])), None, "{field}");
    }
    assert_eq!(refused("agent", json!([{"op":"set","target":"p","field":"size","value":{"width":612,"height":792}}])), None);
    assert_eq!(refused("agent", json!([{"op":"map.set","target":"p","field":"cells","key":"a1","value":{"value":2,"align":"center"}}])), None);
}

#[test]
fn only_the_shape_is_refused_not_a_left_out_member_or_a_null_one() {
    // A member left out reads as empty (M5) and a `null` member as not set: neither is a shape the
    // value contradicts, and the KDM's own value check keeps the limits it applies.
    for value in [json!({"width":500}), json!({"width":500,"height":null})] {
        assert_eq!(refused("agent", json!([{"op":"set","target":"p","field":"size","value":value}])), None, "{value}");
    }
}

#[test]
fn a_value_already_in_another_shape_does_not_stop_a_write_elsewhere_in_it() {
    let mut kdm_state = document();
    // A file that already holds an unknown member, as a person's edit may have written it.
    batch::run(
        &mut KdmStateTarget(&mut kdm_state),
        &json!({"ops":[{"op":"set","target":"p","field":"size","value":{"width":1,"height":2,"colour":"red"}}]}),
    )
    .unwrap();
    batch::run(
        &mut KdmStateTarget(&mut kdm_state),
        &json!({"origin":origin("agent"),"ops":[{"op":"set","target":"p","field":"size.width","value":3}]}),
    )
    .unwrap();
    let error = batch::run(
        &mut KdmStateTarget(&mut kdm_state),
        &json!({"origin":origin("agent"),"ops":[{"op":"set","target":"p","field":"size.height","value":"tall"}]}),
    )
    .unwrap_err();
    assert!(error.message.contains("`Page.size.height` expects a number"), "{}", error.message);
}
