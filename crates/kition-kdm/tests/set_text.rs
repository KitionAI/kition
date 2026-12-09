// Copied from kition-sdk crates/kition-kdm/tests/set_text.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `set` writes a text field: it takes the whole text as a string and replaces the characters the
//! field holds. A receipt reports a text field's value before and after an edit as that string,
//! at a path `set` takes (`body.paragraphs.0.text`), so each value a receipt names goes back
//! through `set` and gives back the document it was read from.

use std::sync::Arc;

use kition_kdm::batch::{self, ReplicaTarget};
use kition_kdm::diff::diff_states;
use kition_kdm::{ActorId, DocId, ObjectId, Origin, Replica, Schema, TextRun};
use serde_json::{Value, json};

fn attribution() -> (Value, Arc<Schema>) {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/attribution.json")).unwrap();
    let schema = Arc::new(Schema::parse(&fixture["schema"].to_string()).unwrap());
    (fixture, schema)
}

/// For text edits inside shapes (a paragraph's text changed, emptied, and one of a caption), the
/// receipt's paths and values written with `set`: the values before give the document before the
/// edit, the values after give it after.
#[test]
fn the_text_paths_a_receipt_names_are_written_by_set() {
    let (fixture, schema) = attribution();
    for edit in [
        json!({ "ops": [{ "op": "text.set", "target": "p1", "field": "text", "text": "Hello there" }] }),
        json!({ "ops": [{ "op": "text.set", "target": "p2", "field": "text", "text": "" }] }),
        json!({ "ops": [{ "op": "text.set", "target": "p4", "field": "text", "text": "Caption" }, { "op": "text.insert", "target": "p1", "field": "text", "index": 0, "text": "Oh, " }] }),
    ] {
        let mut replica =
            Replica::create(Arc::clone(&schema), DocId::parse(fixture["docId"].as_str().unwrap()).unwrap(), ActorId::from_u64(1).unwrap()).unwrap();
        batch::run(&mut ReplicaTarget(&mut replica), &fixture["setup"]).unwrap();
        kition_kdm::testing::number_tool_ids(&mut replica).unwrap();
        let (version, before) = (replica.version(), replica.state_json().unwrap());
        batch::run(&mut ReplicaTarget(&mut replica), &edit).unwrap();
        let after = replica.state_json().unwrap();
        let receipt = replica.changes_since(&version).unwrap().to_json();
        let edits: Vec<(Value, Value)> = receipt["changed"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|object| object["edits"].as_array().cloned().unwrap_or_default().into_iter().map(move |edit| (object["id"].clone(), edit)))
            .collect();
        assert!(edits.iter().any(|(_, edit)| edit["field"].as_str().is_some_and(|field| field.ends_with(".text"))), "{receipt}");
        for (side, expected) in [("before", &before), ("after", &after)] {
            let ops: Vec<Value> =
                edits.iter().map(|(id, edit)| json!({ "op": "set", "target": id, "field": edit["field"], "value": edit[side] })).collect();
            let ops = json!({ "ops": ops });
            batch::run(&mut ReplicaTarget(&mut replica), &ops)
                .unwrap_or_else(|error| panic!("{side} written at the receipt's paths: {error}\n{ops}"));
            let left = diff_states(expected, &replica.state_json().unwrap());
            assert!(left.is_empty(), "the {side} values at {ops} leave {}", left.to_json());
        }
    }
}

fn marked() -> Replica {
    let schema = Arc::new(Schema::parse(include_str!("fixtures/marks-schema.json")).unwrap());
    let mut replica = Replica::create(schema, DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    replica
        .transact(&Origin::person("user:test"), |tx| {
            let para = tx.create_with_id("Para", &ObjectId::from_string("p1"), serde_json::Map::new())?;
            tx.text_insert(&para, "text", 0, "Hello world")?;
            tx.text_mark(&para, "text", 0, 5, "bold", json!(true))
        })
        .unwrap();
    replica
}

fn set(replica: &mut Replica, value: Value) -> Result<Value, batch::BatchError> {
    batch::run(&mut ReplicaTarget(replica), &json!({ "ops": [{ "op": "set", "target": "p1", "field": "text", "value": value }] }))
}

fn runs(replica: &Replica) -> Vec<TextRun> {
    replica.text_delta(&ObjectId::from_string("p1"), "text").unwrap()
}

/// `set` replaces only what differs: the characters a text keeps at its start and its end keep
/// their marks (the same text changes nothing), and those put in take their marks from their
/// neighbours by the field's expand rules (`bold` expands after).
#[test]
fn set_keeps_the_marks_of_the_characters_it_keeps() {
    let mut replica = marked();
    let hello = vec![TextRun::new("Hello").with("bold", json!(true)), TextRun::new(" world")];
    set(&mut replica, json!("Hello world")).unwrap();
    assert_eq!(runs(&replica), hello, "the same text changes nothing");
    set(&mut replica, json!("Hello there")).unwrap();
    assert_eq!(runs(&replica), vec![TextRun::new("Hello").with("bold", json!(true)), TextRun::new(" there")]);
    set(&mut replica, json!("Hey")).unwrap();
    assert_eq!(runs(&replica), vec![TextRun::new("Hey").with("bold", json!(true))], "`y` follows bold `He`");
    set(&mut replica, Value::Null).unwrap();
    assert_eq!(replica.text(&ObjectId::from_string("p1"), "text").unwrap(), "", "`null` empties the text");
    set(&mut replica, json!("A🙂é")).unwrap();
    assert_eq!(replica.text(&ObjectId::from_string("p1"), "text").unwrap(), "A🙂é");
}

/// A text takes a string only, and the refusal says how to write it; an excerpt of a long text,
/// as a receipt shows one, is not the text.
#[test]
fn set_refuses_a_text_anything_but_a_string() {
    let mut replica = marked();
    let before = replica.state_hash().unwrap();
    let number = set(&mut replica, json!(3)).unwrap_err();
    assert_eq!((number.code.as_str(), number.index), ("invalid-value", Some(0)), "{number}");
    assert_eq!(
        number.message,
        "field `text` of `Para` is a text: `set` takes its whole text as a string (got a number); change part of it or its marks with text.insert, text.delete, text.mark, text.unmark"
    );
    let excerpt = set(&mut replica, json!({ "excerpt": "Hello…", "length": 200 })).unwrap_err();
    assert!(excerpt.message.contains("is an excerpt of a long text, not the text"), "{excerpt}");
    let runs = set(&mut replica, json!([{ "insert": "Hi" }])).unwrap_err();
    assert!(runs.message.contains("(got an array)"), "{runs}");
    assert_eq!(replica.state_hash().unwrap(), before);
    let schema = Schema::parse(include_str!("fixtures/marks-schema.json")).unwrap();
    assert!(schema.check_set_value("Para", "text", &json!("x")).is_ok());
    assert!(schema.check_value("Para", "text", &json!("x")).is_err(), "a text holds no register value");
}
