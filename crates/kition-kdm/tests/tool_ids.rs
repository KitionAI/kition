// Copied from kition-sdk crates/kition-kdm/tests/tool_ids.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Tool ids (KitObjectModel OM9; KHP A44, A46, A47, A48): the shared fixtures
//! `fixtures/tool-ids.json`, which `@kition/kdm` runs too, messages included. Before, the object
//! model answered and took only KDM object ids, so an agent met a kit's numbers (`item:10`) in
//! inspect, commands and diagnostics and UUIDs in query and batch, and edits landed on the wrong
//! object.

use std::sync::Arc;

use kition_kdm::batch::{self, BatchError, BatchTarget};
use kition_kdm::diff::diff_states;
use kition_kdm::testing::number_tool_ids;
use kition_kdm::tool_ids::ToolIds;
use kition_kdm::{ActorId, DocId, KdmState, Origin, Schema, Tx};
use serde_json::{Map, Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/tool-ids.json")).unwrap()
}

/// A KDM state standing in for a kit that numbers what it holds: after each transaction, every
/// object of a type with a `toolId` and no number gets one more than the highest of its type under
/// the same holder, in type then id order. Its one command, `echo`, answers its parameters.
struct Numbering<'a>(&'a mut KdmState);

impl BatchTarget for Numbering<'_> {
    fn kdm_state(&mut self) -> Result<&KdmState, BatchError> {
        Ok(self.0)
    }

    fn transact(&mut self, origin: &Origin, write: &mut dyn FnMut(&mut Tx<'_>) -> Result<(), BatchError>) -> Result<(), BatchError> {
        batch::transact_kdm_state(self.0, origin, write)?;
        number_tool_ids(self.0).map_err(|error| BatchError::new(batch::BatchErrorCode::InvalidValue, None, error.to_string()))
    }

    fn command(&mut self, id: &str, params: Value, _origin: &Origin) -> Result<Value, String> {
        if id == "echo" { Ok(params) } else { Err(format!("unknown command `{id}`")) }
    }
}

fn kdm_state_of(schema: &Value) -> KdmState {
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    KdmState::create(schema, DocId::parse("01920000-0000-7000-8000-0000000000cc").unwrap(), ActorId::from_u64(1).unwrap()).unwrap()
}

#[test]
fn the_object_model_answers_and_takes_tool_ids() {
    let fixture = fixture();
    let mut kdm_state = kdm_state_of(&fixture["schema"]);
    for (index, step) in fixture["steps"].as_array().unwrap().iter().enumerate() {
        let before = kdm_state.state_json().unwrap();
        let answer = batch::run(&mut Numbering(&mut kdm_state), &step["request"]);
        match (answer, &step["error"]) {
            (Err(error), expected) if !expected.is_null() => {
                assert_eq!(json!({ "code": error.code.as_str(), "index": error.index, "message": error.message }), *expected, "step {index}");
                assert_eq!(kdm_state.state_json().unwrap(), before, "step {index} failed but changed the document");
            }
            (Ok(answer), Value::Null) => assert_eq!(answer, step["result"], "step {index}"),
            (answer, _) => panic!("step {index} answered {answer:?}"),
        }
        if !step["diff"].is_null() {
            let after = kdm_state.state_json().unwrap();
            let schema = kdm_state.schema();
            let diff = diff_states(&before, &after).with_tool_ids(schema, &ToolIds::of_state(schema, &before), &ToolIds::of_state(schema, &after));
            assert_eq!(diff.to_json(), step["diff"], "step {index}: the comparison");
        }
    }
    let described = batch::describe(&kdm_state);
    assert_eq!(described["rootId"], fixture["describe"]["rootId"]);
    for (ty, tool) in fixture["describe"]["toolIds"].as_object().unwrap() {
        assert_eq!(described["types"][ty]["toolId"], *tool, "{ty}");
    }
    assert!(described["types"]["Tag"].get("toolId").is_none(), "a type without one says nothing");
}

#[test]
fn a_schema_checks_its_tool_ids() {
    let fixture = fixture();
    for case in fixture["schemaErrors"].as_array().unwrap() {
        let mut schema = fixture["schema"].clone();
        let ty = case["type"].as_str().unwrap();
        schema["types"][ty]["toolId"] = case["toolId"].clone();
        let error = Schema::parse(&schema.to_string()).expect_err(&case.to_string());
        assert_eq!(error.to_string(), case["message"], "{case}");
    }
}

/// A schema without `toolId` answers object ids as before (no kit that re-pins changes).
#[test]
fn a_schema_without_tool_ids_answers_object_ids() {
    let mut schema = fixture()["schema"].clone();
    for ty in ["Frame", "Cell", "Pin", "Flag"] {
        schema["types"][ty].as_object_mut().unwrap().remove("toolId");
    }
    let mut kdm_state = kdm_state_of(&schema);
    let request = json!({ "ops": [
        { "op": "create", "type": "Doc", "id": "doc" },
        { "op": "create", "type": "Frame", "id": "f1", "in": "doc.frames", "ref": "$f1" }
    ], "load": [{ "target": "root" }] });
    let answer = batch::run(&mut Numbering(&mut kdm_state), &request).unwrap();
    assert_eq!(answer["results"], json!(["doc", "f1"]));
    assert_eq!(answer["refs"], json!({ "$f1": "f1" }));
    assert_eq!(answer["loaded"][0]["fields"]["frames"], json!(["f1"]));
    let gone = batch::run(&mut Numbering(&mut kdm_state), &json!({ "ops": [{ "op": "delete", "target": "frame:9" }] })).unwrap_err();
    assert_eq!(gone.message, "object `frame:9` not found", "the KDM's own message, as before");
    assert!(!ToolIds::of_kdm_state(&kdm_state).is_active());
}

/// An agent's reply names objects by their tool ids only where it refers to them (film: the
/// project's id is the word `project`). A member name, and a value that merely equals an id the
/// kit chose, stay as the kit wrote them; a chosen id is a reference as the value of a member
/// that holds references (`id`, `object`, `selection`, ...); a minted id (a UUID) is one wherever
/// it is, also as a member name.
#[test]
fn a_reply_shows_references_by_tool_id_and_leaves_member_names_and_words_alone() {
    let schema = json!({"kdm":1,"kit":"kit.film","schemaVersion":1,"root":"Project","types":{
        "Project":{"toolId":{"field":"key","prefix":"project:"},"fields":{"key":{"kind":"string","readOnly":true,"optional":true},"clips":{"kind":"list","of":"Clip"}}},
        "Clip":{"toolId":{"field":"key","prefix":"clip:"},"fields":{"key":{"kind":"integer","readOnly":true,"optional":true}}}
    }});
    let mut kdm_state = KdmState::create(Arc::new(Schema::parse(&schema.to_string()).unwrap()), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let clip = kdm_state
        .transact(&Origin::system("open"), |tx| {
            let project =
                tx.create_with_id("Project", &kition_kdm::ObjectId::from_string("project"), json!({"key":"main"}).as_object().unwrap().clone())?;
            let clip = tx.create("Clip", json!({"key":3}).as_object().unwrap().clone())?;
            tx.list_insert(&project, "clips", 0, &clip)?;
            Ok(clip)
        })
        .unwrap()
        .to_string();
    let reply = json!({
        "project": { "id": "project" },
        "note": "project",
        "target": { "object": "project", "kind": "project" },
        "selection": ["project", clip.clone()],
        "projectId": "project",
        "clips": { clip.clone(): [clip.clone()] },
        "literal": format!("text {clip}"),
    });
    assert_eq!(
        ToolIds::show_reply(&kdm_state, &reply),
        json!({
            "project": { "id": "project:main" },
            "note": "project",
            "target": { "object": "project:main", "kind": "project" },
            "selection": ["project:main", "clip:3"],
            "projectId": "project:main",
            "clips": { "clip:3": ["clip:3"] },
            "literal": format!("text {clip}"),
        })
    );
}

/// A comment's place names its page by id, and a kit may have chosen that id: an agent reads the tool id
/// there as in the other members, and a page that is no object of the document stays as it is. It read
/// the document's own id, which no command and no other answer calls the page by.
#[test]
fn a_reply_shows_the_page_of_a_comments_place_by_its_tool_id() {
    let schema = json!({"kdm":1,"kit":"kit.slide","schemaVersion":1,"root":"Deck","types":{
        "Deck":{"fields":{"slides":{"kind":"list","of":"Slide"}}},
        "Slide":{"toolId":{"field":"key","prefix":"slide:"},"fields":{"key":{"kind":"integer","readOnly":true,"optional":true}}}
    }});
    let mut kdm_state = KdmState::create(Arc::new(Schema::parse(&schema.to_string()).unwrap()), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    kdm_state
        .transact(&Origin::system("open"), |tx| {
            let deck = tx.create("Deck", Map::new())?;
            let slide = tx.create_with_id("Slide", &kition_kdm::ObjectId::from_string("first"), json!({"key":7}).as_object().unwrap().clone())?;
            tx.list_insert(&deck, "slides", 0, &slide)?;
            Ok(())
        })
        .unwrap();
    let reply = json!({ "threads": [
        { "anchor": { "page": "first", "point": { "x": 1, "y": 2 }, "label": "first" } },
        { "anchor": { "page": "index.html", "quote": "first" } },
        { "anchor": { "page": 3 } },
    ] });
    assert_eq!(
        ToolIds::show_reply(&kdm_state, &reply),
        json!({ "threads": [
            { "anchor": { "page": "slide:7", "point": { "x": 1, "y": 2 }, "label": "first" } },
            { "anchor": { "page": "index.html", "quote": "first" } },
            { "anchor": { "page": 3 } },
        ] })
    );
}

/// A UUID in hyphenated form is an id a host chose (content C12), not one the KDM minted: in a
/// reply it is a reference only where a chosen id is one (as the value of a member that holds
/// references); as a member name, or as a value elsewhere, it stays as the kit wrote it.
#[test]
fn a_reply_names_a_hyphenated_uuid_by_tool_id_only_where_a_chosen_id_is_a_reference() {
    let schema = json!({"kdm":1,"kit":"kit.film","schemaVersion":1,"root":"Project","types":{
        "Project":{"fields":{"clips":{"kind":"list","of":"Clip"}}},
        "Clip":{"toolId":{"field":"key","prefix":"clip:"},"fields":{"key":{"kind":"integer","readOnly":true,"optional":true}}}
    }});
    let chosen = "0193a5c4-0000-7000-8000-0000000000c1";
    let mut kdm_state = KdmState::create(Arc::new(Schema::parse(&schema.to_string()).unwrap()), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    kdm_state
        .transact(&Origin::system("open"), |tx| {
            let project = tx.create("Project", Map::new())?;
            let clip = tx.create_with_id("Clip", &kition_kdm::ObjectId::from_string(chosen), json!({"key":4}).as_object().unwrap().clone())?;
            tx.list_insert(&project, "clips", 0, &clip)?;
            Ok(())
        })
        .unwrap();
    let reply = json!({ "clipId": chosen, "selection": [chosen], "clips": { chosen: [chosen] }, "note": chosen });
    assert_eq!(
        ToolIds::show_reply(&kdm_state, &reply),
        json!({ "clipId": "clip:4", "selection": ["clip:4"], "clips": { chosen: [chosen] }, "note": chosen })
    );
}
